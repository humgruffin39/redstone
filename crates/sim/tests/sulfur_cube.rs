//! Sulfur cubes with a swallowed block: what each archetype gives, lighting and exploding, hits,
//! burning, floating, and players using them. Expected values are worked out from
//! `SulfurCube.java` and `SulfurCubeArchetypes.java`.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::kinds::{CubeExt, SulfurState};
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

struct T {
    sim: Sim,
}

fn stack(item: &str) -> Stack {
    Stack { item: item.into(), count: 1, max: 64, components: None }
}

impl T {
    fn new() -> T {
        T::with(data())
    }

    /// A stone floor from -16 to 16 at y 0.
    fn with(data: Arc<GameData>) -> T {
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// A grown cube holding `block`, still with its AI, after the tick that notices the block.
    fn cube(&mut self, at: [f64; 3], block: &str) -> u64 {
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = self.sim.summon_mob("minecraft:sulfur_cube", at, &opts).unwrap();
        self.sim.cube_set_size_by_id(uid, 2);
        let i = self.sim.entity_index(uid).unwrap();
        self.sim.mob_set_item_slot(i, Slot::Body, Some(stack(block)));
        self.sim.tick();
        uid
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).unwrap()
    }

    fn state(&self, uid: u64) -> SulfurState {
        self.sim.mob_ext::<CubeExt>(self.idx(uid)).unwrap().sulfur.clone()
    }

    fn attr(&self, uid: u64, id: &str) -> f64 {
        self.sim.living_by_id(uid).unwrap().attributes.value(id)
    }

    fn vel(&self, uid: u64) -> [f64; 3] {
        self.sim.entities()[self.idx(uid)].vel
    }

    fn player(&mut self, at: [f64; 3], main: Option<Stack>) -> u64 {
        self.sim.add_player(at, &PlayerOptions { main_hand: main, ..Default::default() })
    }

    fn hand(&self, player: u64) -> Option<Stack> {
        self.sim.living_by_id(player).unwrap().item(Slot::MainHand).cloned()
    }
}

/// `SulfurCubeArchetypes`: wool is `light`, `archetype(1.0F, 1.0F, 0.3F, 1.8F)`: each `add` as
/// is, each `multiply` a factor on the attribute's 1.
#[test]
fn a_swallowed_block_gives_its_archetypes_attributes_and_takes_the_goals_away() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:white_wool");
    assert_eq!(t.attr(c, "minecraft:knockback_resistance"), -1.0);
    // This one's range starts at 0.
    assert_eq!(t.attr(c, "minecraft:explosion_knockback_resistance"), 0.0);
    assert_eq!(t.attr(c, "minecraft:bounciness"), 1.0);
    assert!((t.attr(c, "minecraft:friction_modifier") - 0.3f32 as f64).abs() < 1e-12);
    assert!((t.attr(c, "minecraft:air_drag_modifier") - 1.8f32 as f64).abs() < 1e-12);
    assert!(t.state(c).floats);
    assert_eq!(t.state(c).knockback, (0.4125, 0.18));
    let goals = |t: &T| t.sim.mob_by_id(c).unwrap().goals.goals.len();
    assert_eq!(goals(&t), 0);
    // Another block in its place, then none: the old modifiers come off and the goals return.
    let i = t.idx(c);
    t.sim.mob_set_item_slot(i, Slot::Body, Some(stack("minecraft:soul_sand")));
    t.sim.tick();
    assert!((t.attr(c, "minecraft:knockback_resistance") - 0.7f32 as f64).abs() < 1e-12);
    assert!((t.attr(c, "minecraft:bounciness") - 0.2f32 as f64).abs() < 1e-12);
    assert!(!t.state(c).floats);
    let i = t.idx(c);
    t.sim.mob_set_item_slot(i, Slot::Body, None);
    t.sim.tick();
    assert_eq!(t.attr(c, "minecraft:knockback_resistance"), 0.0);
    assert_eq!(t.attr(c, "minecraft:friction_modifier"), 1.0);
    assert_eq!(goals(&t), 5);
}

/// Every block a cube can swallow belongs to exactly one archetype.
#[test]
fn every_swallowable_block_has_one_archetype() {
    let d = data();
    let mut n = 0;
    for it in d.items.iter().filter(|i| i.has_tag("minecraft:sulfur_cube_swallowable")) {
        let of = it.tags.iter().filter(|t| t.starts_with("minecraft:sulfur_cube_archetype/")).count();
        assert_eq!(of, 1, "{}", it.id);
        n += 1;
    }
    assert!(n > 300);
}

/// Without the archetypes and their tags the block's effects are not known, which is noted.
#[test]
fn game_data_without_the_archetype_tags_is_noted() {
    let mut d = GameData::from_json(json()).unwrap();
    for it in &mut d.items {
        it.tags.retain(|t| !t.starts_with("minecraft:sulfur_cube_archetype/"));
    }
    d.sulfur_cube_archetypes.clear();
    let mut t = T::with(Arc::new(d));
    t.cube([0.5, 1.0, 0.5], "minecraft:stone");
    assert!(t.sim.notes().iter().any(|n| n.what.contains("sulfur_cube_archetype")));
    let mut t = T::new();
    t.cube([0.5, 1.0, 0.5], "minecraft:stone");
    assert!(!t.sim.notes().iter().any(|n| n.what.contains("sulfur_cube_archetype")));
}

/// `primeWhenOnPoweredPosition` lights a TNT cube, whose fuse of 120 burns one a tick from the
/// next; `tickFuse` blows it up at 0, and lit it splits into nothing.
#[test]
fn a_cube_with_tnt_on_a_powered_place_explodes_after_its_fuse() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:tnt");
    assert_eq!(t.state(c).fuse, -1);
    let below = t.idx(c);
    let at = t.sim.entities()[below].pos;
    t.put((at[0].floor() as i32, 0, at[2].floor() as i32), "redstone_block");
    t.sim.tick();
    assert_eq!(t.state(c).fuse, 120);
    assert!(t.sim.living_by_id(c).unwrap().invulnerable);
    for k in 1..120 {
        t.sim.tick();
        assert_eq!(t.state(c).fuse, 120 - k);
    }
    t.sim.tick();
    assert!(t.sim.living_by_id(c).is_none());
    let cubes = t.sim.entities().iter().filter(|e| t.sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:sulfur_cube")).count();
    assert_eq!(cubes, 0);
    let hole = Pos::new(at[0].floor() as i32, 0, at[2].floor() as i32);
    assert_eq!(t.sim.data().block_of(t.sim.get(hole)).id, "minecraft:air");
}

/// `hurtServer`: fire lights it with the whole fuse, an explosion with
/// `nextInt(120 / 4) + 120 / 8`, 15 to 44; neither hurts it.
#[test]
fn fire_and_explosions_light_a_cube_with_tnt() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:tnt");
    t.sim.damage_entity(c, "minecraft:in_fire", 1.0);
    assert_eq!(t.state(c).fuse, 120);
    let d = t.cube([6.5, 1.0, 0.5], "minecraft:tnt");
    let mut r = t.sim.entity_random(d).unwrap();
    let want = r.next_int(30) + 15;
    let health = t.sim.living_by_id(d).unwrap().health;
    t.sim.damage_entity(d, "minecraft:explosion", 5.0);
    assert_eq!(t.state(d).fuse, want);
    assert_eq!(t.sim.living_by_id(d).unwrap().health, health);
    // A block that does not explode is only knocked about.
    let e = t.cube([-6.5, 1.0, 0.5], "minecraft:stone");
    t.sim.damage_entity(e, "minecraft:explosion", 5.0);
    assert_eq!(t.state(e).fuse, -1);
    // What is not in `#sulfur_cube_with_block_immune_to` still hurts.
    let health = t.sim.living_by_id(e).unwrap().health;
    t.sim.damage_entity(e, "minecraft:magic", 1.0);
    assert_eq!(t.sim.living_by_id(e).unwrap().health, health - 1.0);
}

/// `applyContactDamage`: a magma block burns what the cube pushes, by `sulfur_cube_hot`.
#[test]
fn a_hot_cube_burns_what_it_touches() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:magma_block");
    let at = t.sim.entities()[t.idx(c)].pos;
    let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
    let pig = t.sim.summon_mob("minecraft:pig", at, &opts).unwrap();
    t.sim.tick();
    let l = t.sim.living_by_id(pig).unwrap();
    assert_eq!(l.health, 9.0);
    assert_eq!(l.last_damage.as_ref().unwrap().0, "minecraft:sulfur_cube_hot");
    assert_eq!(l.last_damage_by, None);
}

/// `knockback`: a mob level with the cube, looking at its middle, throws it straight away. The
/// two vertical turns are worked out here from the method step by step.
#[test]
fn a_hit_throws_a_cube_by_its_archetype() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:stone");
    for _ in 0..40 {
        t.sim.tick();
    }
    let i = t.idx(c);
    let target = t.sim.entities()[i].pos;
    let p = t.player([target[0], 1.0, target[2] - 2.0], None);
    // Ten ticks charge the bare hand's swing to its whole damage of 1.
    for _ in 0..10 {
        t.sim.tick();
    }
    // Facing +Z, level.
    t.sim.set_player_rotation(p, 0.0, 0.0);
    let before = t.vel(c);
    t.sim.player_attack(p, c);
    let v = t.vel(c);
    let height = 0.98f32;
    let eye = 1.0 + 1.62f32 as f64;
    let mid = target[1] + height as f64 / 2.0;
    let slope = |y: f64| (y - eye) / ((y - eye).powi(2) + 4.0).sqrt();
    let (top, bottom) = (slope(mid + height as f64 / 2.0), slope(mid - height as f64 / 2.0));
    // Looking level, over its top: the factor is at its least.
    assert!(0.0 > top && top > bottom);
    let across = 0.4125f32 * 1.5;
    let up = 0.24f32 * 0.5;
    // `applyVerticalPositionAnglePowerRotation` turns nothing on level ground, but never leaves
    // more than the archetype's powers.
    let max = (across / 0.4125).max(up / 0.24);
    let (across, up) = (across / max, up / max);
    // The root of the damage is 1; the archetype's resistance is 0.4.
    let taken = 1.0 - 0.4f32;
    let want = [0.0, (up * taken) as f64 * 1.2, (across * taken * 0.4) as f64];
    let got = [v[0] - before[0], v[1] - before[1], v[2] - before[2]];
    for k in 0..3 {
        assert!((got[k] - want[k]).abs() < 1e-6, "{got:?} {want:?}");
    }
}

/// `AbstractArrow.onHitEntity` names an arrow without an owner its own cause, so `knockback` turns
/// the hit by how the arrow faces: `shoot` sets its yaw to `atan2(x, z)`, whose look points back
/// along x. An arrow flying along x at the middle of the cube is half a turn off its aim, which
/// `applyHorizontalHitAngleScale` makes 1.6 times that, 288 degrees.
#[test]
fn an_ownerless_arrow_throws_a_cube_aside() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:stone");
    for _ in 0..40 {
        t.sim.tick();
    }
    let at = t.sim.entities()[t.idx(c)].pos;
    let tag = format!("{{id:arrow,Motion:[1.0d,0.0d,0.0d],Rotation:[90f,0f],NoGravity:1b,Pos:[{}d,{}d,{}d]}}", at[0] - 1.5, at[1] + 0.49, at[2]);
    let before = t.vel(c);
    t.sim.load_entity(&rdk_core::nbt::from_snbt(&tag).unwrap(), None).unwrap();
    t.sim.tick();
    t.sim.tick();
    let v = t.vel(c);
    let (x, z) = (v[0] - before[0], v[2] - before[2]);
    // cos 288 and sin 288, in either sense of the half turn.
    assert!((z.abs() / x - 72f64.to_radians().tan()).abs() < 0.05, "{x} {z}");
}

/// `travelInFluid`: wool floats, stone sinks; and a block keeps it from drowning.
#[test]
fn a_buoyant_block_floats() {
    let mut t = T::new();
    for x in -3..=3 {
        for z in -3..=3 {
            for y in 1..=5 {
                let edge = x == -3 || x == 3 || z == -3 || z == 3;
                t.put((x, y, z), if edge { "stone" } else { "water" });
            }
        }
    }
    let wool = t.cube([-1.0, 1.5, 0.5], "minecraft:white_wool");
    let stone = t.cube([1.5, 4.0, 0.5], "minecraft:stone");
    for _ in 0..200 {
        t.sim.tick();
    }
    let y = |t: &T, u: u64| t.sim.entities()[t.idx(u)].pos[1];
    assert!(y(&t, wool) > 4.0, "{}", y(&t, wool));
    assert!(y(&t, stone) < 1.5, "{}", y(&t, stone));
    assert_eq!(t.sim.living_by_id(stone).unwrap().air, 300);
}

/// `mobInteract`: a block goes in, another takes its place and the first drops, shears take it
/// out, and flint and steel lights TNT.
#[test]
fn a_player_feeds_shears_and_lights_a_cube() {
    let mut t = T::new();
    let opts = MobOptions { reason: None, ..Default::default() };
    let c = t.sim.summon_mob("minecraft:sulfur_cube", [0.5, 1.0, 0.5], &opts).unwrap();
    t.sim.cube_set_size_by_id(c, 2);
    let p = t.player([2.5, 1.0, 0.5], Some(stack("minecraft:stone")));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert_eq!(t.hand(p), None);
    let body = |t: &T| t.sim.living_by_id(c).unwrap().item(Slot::Body).map(|s| s.item.clone());
    assert_eq!(body(&t).as_deref(), Some("minecraft:stone"));
    t.sim.living_by_id_mut(p).unwrap().equipment[0] = Some(stack("minecraft:tnt"));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert_eq!(body(&t).as_deref(), Some("minecraft:tnt"));
    // `collectEquipmentChanges` runs at once for a block in place of another.
    assert!(t.state(c).explosion.is_some());
    t.sim.living_by_id_mut(p).unwrap().equipment[0] = Some(stack("minecraft:shears"));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert_eq!(body(&t), None);
    assert_eq!(t.state(c).pickup_timer, 100);
    assert!(t.hand(p).unwrap().components.is_some_and(|c| c.contains("minecraft:damage")));
    t.sim.living_by_id_mut(p).unwrap().equipment[0] = Some(stack("minecraft:tnt"));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    t.sim.tick();
    t.sim.living_by_id_mut(p).unwrap().equipment[0] = Some(stack("minecraft:flint_and_steel"));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert_eq!(t.state(c).fuse, 120);
    assert_eq!(t.sim.player_stat(p, "minecraft.used:minecraft.flint_and_steel"), 1);
    // Lit, it does nothing more.
    t.sim.living_by_id_mut(p).unwrap().equipment[0] = Some(stack("minecraft:bucket"));
    assert!(!t.sim.interact_mob(c, p, Slot::MainHand));
}

/// `ITEM_USED` asks the stack once a fire charge is used up: the last one counts as air.
#[test]
fn a_fire_charge_that_lights_a_cube_counts() {
    for (count, used) in [(2, [1, 0]), (1, [0, 1])] {
        let mut t = T::new();
        let c = t.cube([0.5, 1.0, 0.5], "minecraft:tnt");
        t.sim.tick();
        let p = t.player([2.5, 1.0, 0.5], Some(Stack { count, ..stack("minecraft:fire_charge") }));
        assert!(t.sim.interact_mob(c, p, Slot::MainHand));
        let stat = |i: &str| t.sim.player_stat(p, &format!("minecraft.used:minecraft.{i}"));
        assert_eq!(["fire_charge", "air"].map(stat), used);
    }
}

/// `bucketMobPickup`: the bucket keeps the block and the age.
#[test]
fn a_bucket_keeps_the_cubes_block() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:white_wool");
    let p = t.player([2.5, 1.0, 0.5], Some(stack("minecraft:bucket")));
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert!(t.sim.living_by_id(c).is_none());
    let b = t.hand(p).unwrap();
    assert_eq!(b.item, "minecraft:sulfur_cube_bucket");
    let comps = b.components.unwrap();
    assert!(comps.contains("minecraft:sulfur_cube_content") && comps.contains("minecraft:white_wool"), "{comps}");
    assert!(comps.contains("age_locked"), "{comps}");
}

/// `playerPush`: a player standing still gives no push, but a hot cube burns it.
#[test]
fn a_player_standing_still_does_not_push_a_cube() {
    let mut t = T::new();
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:magma_block");
    for _ in 0..40 {
        t.sim.tick();
    }
    let at = t.sim.entities()[t.idx(c)].pos;
    let p = t.player([at[0] + 1.0, 1.0, at[2]], None);
    t.sim.tick();
    assert!(t.vel(c)[0].abs() < 1e-9);
    // Within 1.3 of a hot cube the player burns, by the cube.
    let l = t.sim.living_by_id(p).unwrap();
    assert_eq!(l.last_damage.as_ref().unwrap().0, "minecraft:sulfur_cube_hot");
    assert_eq!(l.last_damage_by, Some(c));
}

/// `playerPush` on a vehicle nobody steers: the push is the vehicle's last movement, doubled,
/// times 0.16, at most 0.5, along the way from the vehicle to the cube.
#[test]
fn a_player_carried_along_pushes_a_cube() {
    let push = |speed: f64| {
        let mut t = T::new();
        let c = t.cube([0.5, 1.0, 0.5], "minecraft:stone");
        for _ in 0..40 {
            t.sim.tick();
        }
        let at = t.sim.entities()[t.idx(c)].pos;
        let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
        let pig = t.sim.summon_mob("minecraft:pig", [at[0] - 1.0, 1.0, at[2]], &opts).unwrap();
        let p = t.player([at[0] - 1.0, 1.0, at[2]], None);
        assert!(t.sim.start_riding(p, pig));
        let before = t.vel(c);
        t.sim.sulfur_push_at_speed(c, p, [speed, 0.0, 0.0]);
        let v = t.vel(c);
        [v[0] - before[0], v[1] - before[1], v[2] - before[2]]
    };
    // Stone resists 0.4 of it, and on the ground 0.3 of the rest lifts it.
    let kb = 1.0 - 0.4f32 as f64;
    for (speed, scaled) in [(0.0, 0.0), (0.2, 0.2 * 2.0 * 0.16f32 as f64), (5.0, 0.5)] {
        let got = push(speed);
        let want = [kb * scaled, kb * 0.3f32 as f64 * scaled, 0.0];
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 1e-9, "{speed}: {got:?} {want:?}");
        }
    }
}

/// `matchingArchetypes` over the registry of the game data: every archetype whose items hold the
/// block gives its own, the later ones' powers winning; the vanilla table is not looked at.
#[test]
fn dumped_archetypes_are_used_as_they_are() {
    let one = |items: serde_json::Value, id: &str, more: serde_json::Value| {
        let mut v = serde_json::json!({
            "items": items,
            "attribute_modifiers": [
                { "attribute": "minecraft:bounciness", "id": format!("pack:{id}"), "amount": 0.25, "operation": "add_value" }
            ],
            "knockback_modifiers": { "horizontal_power": 0.5, "vertical_power": 0.125 },
            "sound_settings": {
                "hit_sound": "minecraft:a", "push_sound": "minecraft:b",
                "push_sound_impulse_threshold": 0.75, "push_sound_cooldown": 1.5
            }
        });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        (format!("pack:{id}"), v)
    };
    let mut d = GameData::from_json(json()).unwrap();
    let hot = serde_json::json!({
        "buoyant": true,
        "contact_damage": {
            "damage_type": "minecraft:sulfur_cube_hot", "attribute_to_source": true,
            "amount": { "type": "minecraft:uniform", "min_inclusive": 2.0, "max_exclusive": 3.0 }
        },
        "knockback_modifiers": { "horizontal_power": 0.0, "vertical_power": 1.0 }
    });
    let bomb = serde_json::json!({ "explosion": { "power": 5, "causes_fire": true, "fuse": 7 } });
    d.sulfur_cube_archetypes = vec![
        one("#minecraft:wool".into(), "bomb", bomb),
        one(serde_json::json!(["minecraft:stone", "minecraft:white_wool"]), "hot", hot),
    ];
    let mut t = T::with(Arc::new(d));
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:white_wool");
    assert_eq!(t.attr(c, "minecraft:bounciness"), 0.5);
    let s = t.state(c);
    assert!(s.floats);
    let e = s.explosion.unwrap();
    assert_eq!((e.power, e.causes_fire, e.fuse), (5, true, 7));
    assert_eq!((s.contact.len(), s.contact[0].attribute_to_source), (1, true));
    assert_eq!((s.knockback, s.push_sound), ((0.0, 1.0), (0.75, 1.5)));
    assert!(!t.sim.notes().iter().any(|n| n.what.contains("sulfur cube archetypes")));
    // In none of them.
    let c = t.cube([8.5, 1.0, 0.5], "minecraft:dirt");
    assert_eq!((t.attr(c, "minecraft:bounciness"), t.state(c).explosion.is_none()), (0.0, true));

    // Without them the vanilla table is used, with a note.
    let mut old = GameData::from_json(json()).unwrap();
    old.sulfur_cube_archetypes.clear();
    let mut t = T::with(Arc::new(old));
    let c = t.cube([0.5, 1.0, 0.5], "minecraft:white_wool");
    assert_eq!(t.state(c).knockback, (0.4125, 0.18));
    assert!(t.sim.notes().iter().any(|n| n.what.contains("sulfur cube archetypes")));
}

/// The registry as the game dumps it (`SulfurCubeArchetypes.bootstrap` through its codec) gives a
/// block of each archetype just what the simulator's own table does. Data dumped before the
/// registry was has nothing to compare.
#[test]
fn the_games_archetypes_are_the_vanilla_ones() {
    let d = data();
    if d.sulfur_cube_archetypes.is_empty() {
        return;
    }
    let mut old = GameData::from_json(json()).unwrap();
    old.sulfur_cube_archetypes.clear();
    let old = Arc::new(old);
    let names = [
        "regular", "bouncy", "slow_bouncy", "slow_flat", "fast_flat", "light", "fast_sliding", "slow_sliding", "sticky",
        "high_resistance", "explosive", "hot", "cold",
    ];
    assert_eq!(d.sulfur_cube_archetypes.len(), names.len());
    for name in names {
        let tag = format!("minecraft:sulfur_cube_archetype/{name}");
        let block = d.items.iter().find(|i| i.has_tag(&tag)).unwrap_or_else(|| panic!("no block is {name}")).id.clone();
        let given = |d: &Arc<GameData>| {
            let mut t = T::with(d.clone());
            let c = t.cube([0.5, 1.0, 0.5], &block);
            assert_eq!(t.sim.notes().iter().any(|n| n.what.contains("sulfur cube archetypes")), Arc::ptr_eq(d, &old));
            let attributes = [
                "knockback_resistance", "explosion_knockback_resistance", "bounciness", "friction_modifier", "air_drag_modifier",
            ];
            let s = t.state(c);
            let gifts = (s.floats, s.explosion, s.contact, s.knockback, s.push_sound);
            (attributes.map(|a| t.attr(c, &format!("minecraft:{a}"))), format!("{gifts:?}"))
        };
        let ((a, gifts), (b, own)) = (given(&d), given(&old));
        assert_eq!(gifts, own, "{name}: {block}");
        // The data's decimals may be a last bit off the constants they were written from.
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-15), "{name}: {a:?} {b:?}");
    }
}

/// The location effect of `cold`: a cube with blue ice on the ground turns the still water within
/// 3 blocks to frosted ice when it takes the ice, and again at each block it comes to. The game's
/// own archetypes and the simulator's do the same.
#[test]
fn a_cold_cube_freezes_the_water_round_it() {
    let mut old = GameData::from_json(json()).unwrap();
    old.sulfur_cube_archetypes.clear();
    for data in [data(), Arc::new(old)] {
        let mut t = T::with(data);
        for x in -8..=8 {
            for z in -8..=8 {
                t.put((x, 0, z), "water");
                t.put((x, -1, z), "stone");
            }
        }
        for x in 0..=6 {
            t.put((x, 0, 0), "stone");
        }
        let ice = |t: &T| {
            let frosted = |&(x, z): &(i32, i32)| {
                t.sim.data().block_of(t.sim.get(Pos::new(x, 0, z))).id == "minecraft:frosted_ice"
            };
            (-8..=8).flat_map(|x| (-8..=8).map(move |z| (x, z))).filter(frosted).collect::<Vec<_>>()
        };
        // Those whose middle is less than 3 from the cube's, but for the stone.
        let round = |x: i32| {
            let near = move |&(a, b): &(i32, i32)| (a - x).pow(2) + b * b < 9 && !(b == 0 && (0..=6).contains(&a));
            (-8..=8).flat_map(|a| (-8..=8).map(move |b| (a, b))).filter(near).collect::<Vec<_>>()
        };
        let c = t.cube([0.5, 1.0, 0.5], "minecraft:white_wool");
        t.sim.run(2);
        assert_eq!(ice(&t), []);
        let i = t.idx(c);
        t.sim.mob_set_item_slot(i, Slot::Body, Some(stack("minecraft:blue_ice")));
        t.sim.tick();
        assert_eq!(ice(&t), round(0));
        assert_eq!(t.state(c).active_effects.len(), 1);
        t.sim.entities_mut_for_tests()[i].pos = [5.5, 1.0, 0.5];
        t.sim.run(2);
        assert!(round(5).iter().all(|p| ice(&t).contains(p)));
        // Another block turns it off.
        let i = t.idx(c);
        t.sim.mob_set_item_slot(i, Slot::Body, Some(stack("minecraft:white_wool")));
        t.sim.tick();
        assert_eq!(t.state(c).active_effects.len(), 0);
    }
}

/// `equipItem` and `readyForShearing`: a primed cube swallows nothing from a dispenser and gives
/// shears nothing.
#[test]
fn a_primed_cube_keeps_its_block() {
    for primed in [false, true] {
        let mut t = T::new();
        let c = t.cube([0.5, 1.0, 0.5], "minecraft:tnt");
        let body = |t: &T| t.sim.living_by_id(c).unwrap().item(Slot::Body).map(|s| s.item.clone());
        if primed {
            let p = t.player([2.5, 1.0, 0.5], Some(stack("minecraft:flint_and_steel")));
            assert!(t.sim.interact_mob(c, p, Slot::MainHand));
            assert!(t.state(c).fuse > 0);
        }
        t.put((1, 1, 0), "dispenser[facing=west,triggered=false]");
        let held = rdk_core::nbt::from_snbt("{Items:[{Slot:0b,id:\"minecraft:stone\",count:1}]}").unwrap();
        t.sim.load_block_entity(Pos::new(1, 1, 0), held);
        let power = t.sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
        t.sim.set(Pos::new(1, 2, 0), power);
        t.sim.run(6);
        assert_eq!(body(&t).as_deref(), Some(if primed { "minecraft:tnt" } else { "minecraft:stone" }));
        assert_eq!(t.sim.shear_mob(c, None, None), !primed);
        assert_eq!(body(&t).is_some(), primed);
    }
}
