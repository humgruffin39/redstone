//! The commands that only show or tell something, of which the success count and the result are
//! kept, and small ones that set or read one thing.

use super::args::{ArgType, Value};
use super::entities::Tracker;
use super::movement::{in_spawnable_bounds, source_entity, vec3_arg};
use super::reader::{CommandError, Parsed, Reader};
use super::selector::Selector;
use super::snbt::read_compound;
use super::tree::{Context, NodeId, Tree};
use crate::load::{Map, number};
use crate::mob::player_sleep::Respawn;
use crate::{Sim, Slot};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// `SoundSource`, by name.
const SOUND_SOURCES: &[&str] =
    &["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui"];
const GAME_MODES: &[&str] = &["survival", "creative", "adventure", "spectator"];
const SWINGS: &[&str] = &["none", "whack", "stab"];

pub(super) fn register(t: &mut Tree) {
    register_chat(t);
    register_title(t);
    register_particle(t);
    register_sounds(t);

    let swing = t.command("swing", 2);
    t.runs(swing, |sim, c| {
        let me = source_entity(c)?;
        swing_all(sim, &[me])
    });
    let targets = t.argument(swing, "targets", ArgType::Entities { single: false });
    let mut nodes = vec![targets];
    for hand in ["mainhand", "offhand"] {
        let hand = t.literal(targets, hand);
        let animation = t.argument(hand, "animation", ArgType::OneOf("argument.swing_animation.invalid", SWINGS));
        let duration = t.argument(animation, "duration", ArgType::Time { min: 1 });
        nodes.extend([hand, animation, duration]);
    }
    for node in nodes {
        t.runs(node, |sim, c| {
            let targets = sim.entities_arg(c, "targets")?;
            swing_all(sim, &targets)
        });
    }

    let list = t.command("list", 0);
    let uuids = t.literal(list, "uuids");
    for node in [list, uuids] {
        t.runs(node, |sim, _| {
            let mut count = 0;
            sim.each_level(|sim| count += (0..sim.entities.len()).filter(|&i| sim.is_player(i) && sim.entities[i].moved_to.is_none()).count());
            Ok(count as i32)
        });
    }
    let version = t.command("version", 2);
    t.runs(version, |_, _| Ok(1));
    let seed = t.command("seed", 2);
    t.runs(seed, |sim, c| {
        sim.note(c.source.noted_at, "`/seed` gives the simulator's world seed, which need not be the saved world's");
        Ok(sim.world_seed as i32)
    });

    let mode = || ArgType::OneOf("argument.gamemode.invalid", GAME_MODES);
    let gamemode = t.command("gamemode", 2);
    let own = t.argument(gamemode, "gamemode", mode());
    t.runs(own, |sim, c| {
        let me = sim.source_player(c)?;
        set_mode(sim, c, &[me])
    });
    let target = t.argument(own, "target", ArgType::Players);
    t.runs(target, |sim, c| {
        let players = sim.players_arg(c, "target")?;
        set_mode(sim, c, &players)
    });
    // The mode of players who join later; none is forced on those who are there.
    let default = t.command("defaultgamemode", 2);
    let default = t.argument(default, "gamemode", mode());
    t.runs(default, |_, _| Ok(0));

    let spawnpoint = t.command("spawnpoint", 2);
    t.runs(spawnpoint, |sim, c| {
        let me = sim.source_player(c)?;
        set_spawn(sim, c, &[me])
    });
    let targets = t.argument(spawnpoint, "targets", ArgType::Players);
    let pos = t.argument(targets, "pos", ArgType::BlockPos);
    let rotation = t.argument(pos, "rotation", ArgType::Rotation);
    for node in [targets, pos, rotation] {
        t.runs(node, |sim, c| {
            let players = sim.players_arg(c, "targets")?;
            set_spawn(sim, c, &players)
        });
    }

    let world = t.command("setworldspawn", 2);
    let pos = t.argument(world, "pos", ArgType::BlockPos);
    let rotation = t.argument(pos, "rotation", ArgType::Rotation);
    for node in [world, pos, rotation] {
        t.runs(node, |sim, c| {
            let pos = spawnable_pos(sim, c)?;
            let (yaw, pitch) = respawn_rotation(c);
            sim.set_world_spawn(pos, yaw, pitch);
            Ok(1)
        });
    }

    let dialog = t.command("dialog", 2);
    t.unsupported(dialog, "show");
    let clear = t.literal(dialog, "clear");
    let targets = t.argument(clear, "targets", ArgType::Players);
    t.runs(targets, |sim, c| count_players(sim, c, "targets"));
}

/// `/say`, `/me`, `/msg`, `/teammsg` and `/tellraw`.
fn register_chat(t: &mut Tree) {
    for (name, argument, level) in [("say", "message", 2), ("me", "action", 0)] {
        let node = t.command(name, level);
        let node = t.argument(node, argument, ArgType::Message);
        t.runs(node, move |sim, c| {
            resolve_message(sim, c, argument)?;
            Ok(1)
        });
    }

    let msg = t.command("msg", 0);
    let targets = t.argument(msg, "targets", ArgType::Players);
    let message = t.argument(targets, "message", ArgType::Message);
    t.runs(message, |sim, c| {
        let count = count_players(sim, c, "targets")?;
        resolve_message(sim, c, "message")?;
        Ok(count)
    });
    for name in ["tell", "w"] {
        let node = t.command(name, 0);
        t.continues(node, msg);
    }

    let team = t.command("teammsg", 0);
    let message = t.argument(team, "message", ArgType::Message);
    t.runs(message, |sim, c| {
        let team = sim.with_entity(source_entity(c)?, |sim, i| sim.team_of(i).map(|t| t.name.clone()));
        let Some(team) = team.ok_or_else(|| CommandError::failed("permissions.requires.entity"))? else {
            return Err(CommandError::failed("commands.teammsg.failed.noteam"));
        };
        let mut count = 0;
        sim.each_level(|sim| {
            let hears = |i: usize| {
                sim.is_player(i) && sim.entities[i].moved_to.is_none() && sim.team_of(i).is_some_and(|t| t.name == team)
            };
            count += (0..sim.entities.len()).filter(|&i| hears(i)).count() as i32;
        });
        if count > 0 {
            resolve_message(sim, c, "message")?;
        }
        Ok(count)
    });
    let tm = t.command("tm", 0);
    t.continues(tm, team);

    let tellraw = t.command("tellraw", 2);
    let targets = t.argument(tellraw, "targets", ArgType::Players);
    let message = t.argument(targets, "message", ArgType::Component);
    t.runs(message, |sim, c| show_text(sim, c, "message"));
}

fn register_title(t: &mut Tree) {
    let title = t.command("title", 2);
    let targets = t.argument(title, "targets", ArgType::Players);
    for name in ["clear", "reset"] {
        let node = t.literal(targets, name);
        t.runs(node, |sim, c| count_players(sim, c, "targets"));
    }
    for name in ["title", "subtitle", "actionbar"] {
        let node = t.literal(targets, name);
        let node = t.argument(node, "title", ArgType::Component);
        t.runs(node, |sim, c| show_text(sim, c, "title"));
    }
    let mut node = t.literal(targets, "times");
    for name in ["fadeIn", "stay", "fadeOut"] {
        node = t.argument(node, name, ArgType::Time { min: 0 });
    }
    t.runs(node, |sim, c| count_players(sim, c, "targets"));
}

fn register_particle(t: &mut Tree) {
    let particle = t.command("particle", 2);
    let name = t.argument(particle, "name", ArgType::Particle);
    let pos = t.argument(name, "pos", ArgType::Vec3);
    let delta = t.argument(pos, "delta", ArgType::Vec3);
    let speed = t.argument(delta, "speed", ArgType::Float { min: 0.0, max: f32::MAX });
    let count = t.argument(speed, "count", ArgType::Int { min: 0, max: i32::MAX });
    for node in [name, pos, count] {
        t.runs(node, |sim, c| send_particles(sim, c, 32.0));
    }
    for (name, reach) in [("force", 512.0), ("normal", 32.0)] {
        let node = t.literal(count, name);
        let viewers = t.argument(node, "viewers", ArgType::Players);
        for node in [node, viewers] {
            t.runs(node, move |sim, c| send_particles(sim, c, reach));
        }
    }
}

fn register_sounds(t: &mut Tree) {
    let play = t.command("playsound", 2);
    let sound = t.argument(play, "sound", ArgType::Id);
    t.runs(sound, play_sound);
    for source in SOUND_SOURCES {
        let source = t.literal(sound, source);
        t.runs(source, play_sound);
        let mut node = source;
        for (name, kind) in [
            ("targets", ArgType::Players),
            ("pos", ArgType::Vec3),
            ("volume", ArgType::Float { min: 0.0, max: f32::MAX }),
            ("pitch", ArgType::Float { min: 0.0, max: 2.0 }),
            ("minVolume", ArgType::Float { min: 0.0, max: 1.0 }),
        ] {
            node = t.argument(node, name, kind);
            t.runs(node, play_sound);
        }
    }

    let stop = t.command("stopsound", 2);
    let targets = t.argument(stop, "targets", ArgType::Players);
    let count = |t: &mut Tree, node: NodeId| t.runs(node, |sim, c| count_players(sim, c, "targets"));
    count(t, targets);
    for source in SOUND_SOURCES.iter().chain(&["*"]) {
        let node = t.literal(targets, source);
        if *source != "*" {
            count(t, node);
        }
        let sound = t.argument(node, "sound", ArgType::Id);
        count(t, sound);
    }
}

fn count_players(sim: &mut Sim, c: &Context, name: &str) -> Parsed<i32> {
    Ok(sim.players_arg(c, name)?.len() as i32)
}

/// Shows a text to the targets, once it is resolved.
fn show_text(sim: &mut Sim, c: &Context, name: &str) -> Parsed<i32> {
    let count = count_players(sim, c, "targets")?;
    sim.text_arg(c, name)?;
    Ok(count)
}

/// `MessageArgument.Message.parseText`: the selectors in a message.
pub(super) fn read_message(sim: &Sim, r: &mut Reader) -> Parsed<Vec<Selector>> {
    let length = r.clone().to_end().encode_utf16().count();
    if length > 256 {
        return Err(r.error(format!("argument.message.too_long: {length} 256")));
    }
    let mut found = Vec::new();
    while let Some(c) = r.peek() {
        if c != '@' {
            r.skip();
            continue;
        }
        let start = r.cursor;
        match Selector::parse(sim, r) {
            Ok(s) => found.push(s),
            // An `@` that starts no selector is only text.
            Err(e) if e.message.starts_with("argument.entity.selector.") => r.cursor = start + 1,
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// `Message.toComponent`, for what finding its entities brings about.
fn resolve_message(sim: &mut Sim, c: &Context, name: &str) -> Parsed<()> {
    let Some(Value::Message(selectors)) = c.arg(name) else { return Ok(()) };
    selectors.iter().try_for_each(|s| s.find(sim, &c.source).map(|_| ()))
}

/// `SwingCommand.swing`.
fn swing_all(sim: &mut Sim, targets: &[u64]) -> Parsed<i32> {
    let mut tracker = Tracker::default();
    for &uid in targets {
        tracker.track(sim.with_entity(uid, |sim, i| sim.is_living(i)) == Some(true));
    }
    tracker.result("commands.swing.failed.notliving")
}

/// `ParticleCommand.sendParticles`: how many players are near enough to see them.
fn send_particles(sim: &mut Sim, c: &Context, reach: f64) -> Parsed<i32> {
    let at = vec3_arg(sim, c, "pos");
    let viewers = match c.arg("viewers") {
        Some(_) => sim.players_arg(c, "viewers")?,
        None => (0..sim.entities.len()).filter(|&i| sim.is_player(i)).map(|i| sim.entities[i].uid).collect(),
    };
    let mut tracker = Tracker::default();
    for uid in viewers {
        let Some(i) = sim.find_entity(uid) else { continue };
        // `BlockPos.closerToCenterThan`.
        let d = sim.entities[i].pos.iter().zip(at).map(|(p, a)| p.floor() + 0.5 - a);
        tracker.track(d.map(|d| d * d).sum::<f64>() < reach * reach);
    }
    tracker.result("commands.particle.failed")
}

/// `PlaySoundCommand.playSound`: how many players hear the sound.
fn play_sound(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let players = match c.arg("targets") {
        Some(_) => sim.players_arg(c, "targets")?,
        None => sim.source_player(c).into_iter().collect(),
    };
    let at = vec3_arg(sim, c, "pos");
    let volume = if c.arg("volume").is_some() { c.double("volume") as f32 } else { 1.0 };
    // `SoundEvent.getRange` of a sound without a range of its own.
    let range = if volume > 1.0 { 16.0 * volume } else { 16.0 };
    // RANDOM: the seed the clients vary the sound by.
    sim.random.next_long();
    let mut tracker = Tracker::default();
    for uid in players {
        let Some(i) = sim.find_entity(uid) else { continue };
        let p = sim.entities[i].pos;
        let far = crate::entity::len_sqr([at[0] - p[0], at[1] - p[1], at[2] - p[2]]) > (range * range) as f64;
        tracker.track(!far || c.double("minVolume") > 0.0);
    }
    tracker.result("commands.playsound.failed")
}

/// `GameModeCommand.setMode`.
fn set_mode(sim: &mut Sim, c: &Context, players: &[u64]) -> Parsed<i32> {
    let mode = c.text("gamemode");
    let mut count = 0;
    for &uid in players {
        let set = sim.with_entity(uid, |sim, _| sim.set_game_mode(uid, mode));
        count += (set == Some(true)) as i32;
    }
    Ok(count)
}

/// The yaw and pitch of `RespawnData.of` for the argument `rotation`, or none.
fn respawn_rotation(c: &Context) -> (f32, f32) {
    let [pitch, yaw] = match c.arg("rotation") {
        Some(Value::Coordinates(r)) => r.rotation(&c.source),
        _ => [0.0; 2],
    };
    (crate::mob::util::wrap_degrees(yaw), pitch.clamp(-90.0, 90.0))
}

/// `BlockPosArgument.getSpawnablePos`, or the block the source is in.
fn spawnable_pos(sim: &Sim, c: &Context) -> Parsed<Pos> {
    let at = match c.arg("pos") {
        Some(Value::Coordinates(at)) => at.block_pos(sim, &c.source),
        _ => {
            let [x, y, z] = c.source.pos.map(|v| v.floor() as i32);
            return Ok(Pos::new(x, y, z));
        }
    };
    let good = in_spawnable_bounds([at.x as f64, at.y as f64, at.z as f64]);
    if good { Ok(at) } else { Err(CommandError::failed("argument.pos.outofbounds")) }
}

/// `SetSpawnCommand.setSpawn`.
fn set_spawn(sim: &mut Sim, c: &Context, players: &[u64]) -> Parsed<i32> {
    let pos = spawnable_pos(sim, c)?;
    let (y_rot, x_rot) = respawn_rotation(c);
    let spawn = Respawn { dimension: c.source.dimension, pos, y_rot, x_rot, forced: true };
    let mut tracker = Tracker::default();
    for &uid in players {
        sim.with_entity(uid, |sim, i| {
            if let Some(p) = sim.living_mut(i).player.as_mut() {
                p.respawn = Some(spawn);
            }
        });
        tracker.track(true);
    }
    tracker.result("commands.spawnpoint.failed")
}

impl Sim {
    /// `ServerPlayer.setGameMode` between survival, creative and spectator mode; false for the
    /// mode the player is in.
    fn set_game_mode(&mut self, uid: u64, mode: &str) -> bool {
        let Some(i) = self.find_entity(uid) else { return false };
        let Some(p) = self.living_mut(i).player.as_mut() else { return false };
        if p.game_mode() == mode {
            return false;
        }
        let (creative, spectator) = (mode == "creative", mode == "spectator");
        let was_spectator = p.spectator;
        // `GameType.updatePlayerAbilities`: a creative player goes on flying unless it is near
        // the ground.
        (p.creative, p.spectator, p.adventure) = (creative, spectator, mode == "adventure");
        p.flying = spectator || creative && (p.flying || was_spectator);
        let flying = p.flying;
        if spectator {
            self.player_remove_shoulder_entities(i);
            self.entity_stop_riding(i);
            self.mob_stop_using_item(i);
            for slot in Slot::ALL {
                if let Some(st) = self.living(i).equipment[slot as usize].clone() {
                    self.ench_stop_item(i, slot, &st);
                }
            }
        } else {
            self.set_camera(i, None);
            if flying && self.near_ground(i) {
                self.living_mut(i).player.as_mut().expect("a player").flying = false;
            }
            if was_spectator {
                self.ench_location_changed(i);
            }
        }
        true
    }

    /// `ServerPlayerGameMode.isInRangeOfGround`: in no block and less than one above any.
    fn near_ground(&mut self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let below = [b[0], b[1] - 1.0, b[2], b[3], b[1], b[5]];
        let around = self.coll_ctx(i);
        self.no_collision(&b, &around) && !self.no_collision(&below, &around)
    }
}

/// What a kind of particle reads of its options.
enum Options {
    Block,
    Rgb(&'static str),
    Argb(&'static str),
    Float(&'static str),
    /// `ScalableParticleOptionsBase.SCALE`.
    Scale,
    Int(&'static str),
    PositiveInt(&'static str),
    Item,
    /// `PositionSource`, except an entity's.
    Destination,
    /// `Vec3.CODEC`.
    Target,
    /// A field that may be left out.
    Optional(&'static Options),
}

const SPELL: &[Options] = &[Options::Optional(&Options::Rgb("color")), Options::Optional(&Options::Float("power"))];
const GEYSER_BASE: &[Options] = &[Options::PositiveInt("water_blocks"), Options::Float("burst_impulse_base")];

/// The particles with options, as `ParticleTypes` registers them.
const WITH_OPTIONS: &[(&str, &[Options])] = &[
    ("block", &[Options::Block]),
    ("block_marker", &[Options::Block]),
    ("falling_dust", &[Options::Block]),
    ("dust_pillar", &[Options::Block]),
    ("block_crumble", &[Options::Block]),
    ("geyser", &[Options::PositiveInt("water_blocks")]),
    ("geyser_plume", &[Options::PositiveInt("water_blocks")]),
    ("geyser_base", GEYSER_BASE),
    ("geyser_poof", GEYSER_BASE),
    ("dragon_breath", &[Options::Optional(&Options::Float("power"))]),
    ("dust", &[Options::Rgb("color"), Options::Scale]),
    ("dust_color_transition", &[Options::Rgb("from_color"), Options::Rgb("to_color"), Options::Scale]),
    ("effect", SPELL),
    ("instant_effect", SPELL),
    ("entity_effect", &[Options::Argb("color")]),
    ("tinted_leaves", &[Options::Argb("color")]),
    ("flash", &[Options::Argb("color")]),
    ("sculk_charge", &[Options::Float("roll")]),
    ("item", &[Options::Item]),
    ("vibration", &[Options::Destination, Options::Int("arrival_in_ticks")]),
    ("trail", &[Options::Target, Options::Rgb("color"), Options::PositiveInt("duration")]),
    ("shriek", &[Options::Int("delay")]),
];

/// `SimpleParticleType`s: those without options.
const SIMPLE: &[&str] = &[
    "angry_villager", "bubble", "sulfur_bubbles", "noxious_gas", "noxious_gas_cloud", "cloud", "copper_fire_flame",
    "crit", "damage_indicator", "dripping_lava", "falling_lava", "landing_lava", "dripping_water", "falling_water",
    "elder_guardian", "enchanted_hit", "enchant", "end_rod", "explosion_emitter", "explosion", "gust", "small_gust",
    "gust_emitter_large", "gust_emitter_small", "sonic_boom", "firework", "fishing", "flame", "infested",
    "cherry_leaves", "pale_oak_leaves", "red_poplar_leaves", "orange_poplar_leaves", "yellow_poplar_leaves",
    "sculk_soul", "sculk_charge_pop", "soul_fire_flame", "soul", "happy_villager", "composter", "heart",
    "pause_mob_growth", "reset_mob_growth", "item_slime", "item_cobweb", "item_snowball", "large_smoke", "lava",
    "mycelium", "note", "poof", "portal", "rain", "smoke", "white_smoke", "sneeze", "spit", "squid_ink",
    "sweep_attack", "totem_of_undying", "underwater", "splash", "witch", "bubble_pop", "current_down",
    "bubble_column_up", "nautilus", "dolphin", "campfire_cosy_smoke", "campfire_signal_smoke", "dripping_honey",
    "falling_honey", "landing_honey", "falling_nectar", "falling_spore_blossom", "ash", "crimson_spore",
    "warped_spore", "spore_blossom_air", "dripping_obsidian_tear", "falling_obsidian_tear", "landing_obsidian_tear",
    "reverse_portal", "white_ash", "small_flame", "snowflake", "dripping_dripstone_lava", "falling_dripstone_lava",
    "dripping_dripstone_water", "falling_dripstone_water", "glow_squid_ink", "glow", "wax_on", "wax_off",
    "electric_spark", "scrape", "egg_crack", "dust_plume", "trial_spawner_detection",
    "trial_spawner_detection_ominous", "vault_connection", "ominous_spawning", "raid_omen", "trial_omen", "firefly",
    "sulfur_cube_goo",
];

/// `ParticleArgument.readParticle`: the kind of particle, whose options are only checked.
pub(super) fn read_particle(sim: &Sim, r: &mut Reader) -> Parsed<String> {
    let id = super::args::read_identifier(r)?;
    let name = id.strip_prefix("minecraft:").unwrap_or(&id);
    let options = WITH_OPTIONS.iter().find(|p| p.0 == name).map(|p| p.1);
    if options.is_none() && !SIMPLE.contains(&name) {
        return Err(r.error(format!("particle.notFound: {id}")));
    }
    let data = match r.peek() {
        Some('{') => read_compound(r)?,
        _ => Nbt::Compound(Map::new()),
    };
    let Nbt::Compound(data) = data else { return Ok(id) };
    if options.unwrap_or(&[]).iter().all(|o| o.reads(sim, &data)) {
        Ok(id)
    } else {
        Err(r.error(format!("particle.invalidOptions: {id}")))
    }
}

impl Options {
    fn reads(&self, sim: &Sim, m: &Map) -> bool {
        let float = |name: &str| m.get(name).and_then(number);
        let int = |name: &str| float(name).map(|n| n as i32);
        let colour = |name: &str, parts: usize| match m.get(name) {
            Some(Nbt::List(l)) => l.len() == parts && l.iter().all(|v| number(v).is_some()),
            other => other.is_some_and(|v| number(v).is_some()),
        };
        let block = |v: &Nbt| matches!(v, Nbt::String(id) if sim.default_by_id(&full(id)).is_some());
        match self {
            Options::Block => match m.get("block_state") {
                Some(Nbt::Compound(state)) => state.get("Name").is_some_and(block),
                other => other.is_some_and(block),
            },
            Options::Rgb(name) => colour(name, 3),
            Options::Argb(name) => colour(name, 4),
            Options::Float(name) => float(name).is_some(),
            Options::Scale => float("scale").is_some_and(|n| (0.01f32..=4.0).contains(&(n as f32))),
            Options::Int(name) => int(name).is_some(),
            Options::PositiveInt(name) => int(name).is_some_and(|n| n > 0),
            Options::Item => {
                let id = match m.get("item") {
                    Some(Nbt::Compound(item)) => item.get("id"),
                    other => other,
                };
                matches!(id, Some(Nbt::String(id)) if sim.p.data.item(&full(id)).is_some_and(|_| full(id) != "minecraft:air"))
            }
            Options::Destination => {
                let Some(Nbt::Compound(to)) = m.get("destination") else { return false };
                let pos = match to.get("pos") {
                    Some(Nbt::IntArray(l)) => l.len() == 3,
                    Some(Nbt::List(l)) => l.len() == 3 && l.iter().all(|v| number(v).is_some()),
                    _ => false,
                };
                pos && matches!(to.get("type"), Some(Nbt::String(kind)) if full(kind) == "minecraft:block")
            }
            Options::Target => {
                matches!(m.get("target"), Some(Nbt::List(l)) if l.len() == 3 && l.iter().all(|v| number(v).is_some()))
            }
            // `optionalFieldOf` still refuses a value that does not read.
            Options::Optional(o) => match o {
                Options::Rgb(name) | Options::Float(name) if !m.contains_key(*name) => true,
                o => o.reads(sim, m),
            },
        }
    }
}

fn full(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") }
}
