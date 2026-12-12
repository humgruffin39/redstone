//! Blocks with block entities whose reactions are small: lecterns, jukeboxes, chiseled bookshelves,
//! decorated pots, creaking hearts, copper chests and golem statues, beehives, suspicious sand and
//! gravel, vaults, test and structure blocks, block events, and the openers check of chests and
//! barrels. Sculk blocks are dispatched to [`sculk`](crate::sculk). Also the dispatch of the
//! classes copied in [`rod`](crate::rod), [`sponge`](crate::sponge) and [`command`](crate::command).

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// `BrushableBlock.TICK_DELAY`.
const BRUSH_DELAY: i32 = 2;

impl Sim {
    /// A field of a block entity's tag.
    pub(crate) fn be_tag(&self, pos: Pos, key: &str) -> Option<Nbt> {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            Some(Nbt::Compound(m)) => m.get(key).cloned(),
            _ => None,
        }
    }

    /// Sets or, with `None`, removes a field of a block entity's tag.
    pub(crate) fn set_be_tag(&mut self, pos: Pos, key: &str, v: Option<Nbt>) {
        let Some(be) = self.bes.get_mut(pos) else { return };
        if !matches!(be.nbt, Some(Nbt::Compound(_))) {
            be.nbt = Some(Nbt::Compound(Default::default()));
        }
        if let Some(Nbt::Compound(m)) = be.nbt.as_mut() {
            match v {
                Some(v) => _ = m.insert(key.to_string(), v),
                None => _ = m.remove(key),
            }
        }
    }

    // Dispatch, by the class whose method the block runs.

    /// `onPlace` of the classes this module dispatches; false for others.
    pub(crate) fn class_on_place(&mut self, s: StateId, pos: Pos, old: StateId) -> bool {
        match self.p.info(s).declarer("onPlace") {
            Some("LightningRodBlock") => self.rod_on_place(s, pos, old),
            Some("SpongeBlock") => self.sponge_on_place(s, pos, old),
            Some("WetSpongeBlock") => self.wet_sponge_on_place(),
            Some("SculkSensorBlock") => self.sensor_on_place(s, pos, old),
            // `BrushableBlock.onPlace`.
            Some("BrushableBlock") => self.schedule(pos, self.block(s), BRUSH_DELAY, priority::NORMAL),
            _ => return false,
        }
        true
    }

    /// `neighborChanged` of the classes this module dispatches; false for others.
    pub(crate) fn class_neighbor_changed(&mut self, s: StateId, pos: Pos) -> bool {
        match self.p.info(s).declarer("neighborChanged") {
            // `SpongeBlock.neighborChanged`; `Block.neighborChanged` does nothing more.
            Some("SpongeBlock") => self.sponge_try_absorb(pos),
            Some("CommandBlock") => self.command_neighbor_changed(s, pos),
            Some("TestBlock") => self.test_neighbor_changed(pos),
            Some("StructureBlock") => self.structure_neighbor_changed(pos),
            _ => return false,
        }
        true
    }

    /// `affectNeighborsAfterRemoval` of the classes this module dispatches; false for others.
    pub(crate) fn class_after_removal(&mut self, s: StateId, pos: Pos) -> bool {
        match self.p.info(s).declarer("affectNeighborsAfterRemoval") {
            Some("LightningRodBlock") => self.rod_after_removal(s, pos),
            Some("SculkSensorBlock") => self.sensor_after_removal(s, pos),
            Some("LecternBlock") => {
                if self.p.flag(s, P::Powered) {
                    self.lectern_update_below(s, pos);
                }
            }
            // `Containers.updateNeighboursAfterDestroy` and the statue's own call.
            Some(
                "JukeboxBlock" | "ChiseledBookShelfBlock" | "DecoratedPotBlock" | "CreakingHeartBlock"
                | "CopperGolemStatueBlock",
            ) => self.update_neighbour_for_output_signal(pos, self.block(s)),
            _ => return false,
        }
        true
    }

    /// `tick` of the classes this module dispatches; false for others.
    pub(crate) fn be_class_tick(&mut self, s: StateId, pos: Pos) -> bool {
        match self.p.info(s).declarer("tick") {
            Some("LightningRodBlock") => self.rod_tick(s, pos),
            Some("LecternBlock") => self.lectern_change_powered(s, pos, false),
            Some("CreakingHeartBlock") => self.heart_tick(s, pos),
            Some("CommandBlock") => self.command_tick(s, pos),
            Some("BrushableBlock") => self.brushable_tick(s, pos),
            Some("SculkSensorBlock") => self.sensor_tick(s, pos),
            Some("SculkShriekerBlock") => self.shrieker_tick(s, pos),
            Some("SculkCatalystBlock") => self.catalyst_tick(s, pos),
            Some("ChestBlock" | "BarrelBlock" | "EnderChestBlock") => self.recheck_openers(s, pos),
            Some("TestBlock") => self.test_tick(pos),
            _ => return false,
        }
        true
    }

    /// `updateShape` of the classes this module dispatches.
    pub(crate) fn be_class_update_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> Option<StateId> {
        match self.p.info(s).declarer("updateShape")? {
            // `CreakingHeartBlock.updateShape`.
            "CreakingHeartBlock" => self.schedule(pos, self.block(s), 1, priority::NORMAL),
            // `BrushableBlock.updateShape`.
            "BrushableBlock" => self.schedule(pos, self.block(s), BRUSH_DELAY, priority::NORMAL),
            "BeehiveBlock" => self.beehive_shape(pos, dir),
            "CopperChestBlock" => return Some(self.copper_chest_shape(s, dir, ns)),
            _ => return None,
        }
        Some(s)
    }

    /// `getAnalogOutputSignal` of the classes this module reads; `None` for others.
    pub(crate) fn be_analog(&self, s: StateId, pos: Pos) -> Option<i32> {
        match self.p.info(s).declarer("getAnalogOutputSignal")? {
            "CreakingHeartBlock" => Some(self.heart_analog(s, pos)),
            _ => None,
        }
    }

    /// `BaseEntityBlock.triggerEvent`: the event goes to the block entity, as
    /// `BlockEntity.triggerEvent` of its kind. Only the server's answer, whether to send the
    /// event to players, comes of most.
    pub(crate) fn be_trigger_event(&mut self, s: StateId, pos: Pos, a: i32, b: i32) -> bool {
        if self.bes.get(pos).is_none() {
            return false;
        }
        let info = self.p.info(s);
        const KINDS: [&str; 7] = [
            "BellBlock",
            "ChestBlock",
            "EnderChestBlock",
            "DecoratedPotBlock",
            "ShulkerBoxBlock",
            "SpawnerBlock",
            "EndGatewayBlock",
        ];
        let kind = KINDS.into_iter().find(|c| info.is_a(c));
        match kind {
            // The bell starts swinging, which only makes raiders glow; a chest's lid moves; a
            // spawner's delay is reset only on the client.
            Some("BellBlock" | "ChestBlock" | "EnderChestBlock" | "SpawnerBlock") => a == 1,
            // `wobbleStartedAtTick`, which only times the wobble drawn.
            Some("DecoratedPotBlock") => a == 1 && (0..2).contains(&b),
            Some("ShulkerBoxBlock") if a == 1 => {
                self.note(pos, "a shulker box opens or closes its lid, which pushes entities; the simulator does not copy it");
                true
            }
            Some("EndGatewayBlock") => self.gateway_event(pos, a),
            _ => false,
        }
    }

    /// `BlockBehaviour.shouldChangedStateKeepBlockEntity`: whether `new` keeps the block entity of
    /// the different block `old` it replaces.
    pub(crate) fn keeps_block_entity(&self, new: StateId, old: StateId) -> bool {
        let tag = match self.p.info(new).declarer("shouldChangedStateKeepBlockEntity") {
            Some("CopperChestBlock") => "minecraft:copper_chests",
            Some("CopperGolemStatueBlock") => "minecraft:copper_golem_statues",
            _ => return false,
        };
        self.p.info(old).has_tag(tag)
    }

    // Jukeboxes.

    /// `JukeboxSong.fromStack` of the record in the jukebox: its length in ticks and comparator output.
    fn jukebox_song(&self, pos: Pos) -> Option<(u32, u8)> {
        let Some(rdk_core::nbt::Nbt::Compound(m)) = self.bes.get(pos).and_then(|b| b.nbt.as_ref()) else { return None };
        let record = self.stack_from_nbt(m.get("RecordItem")?)?;
        self.p.data.jukebox_songs.iter().find(|(i, ..)| *i == record.item).map(|&(_, len, out)| (len, out))
    }

    /// `JukeboxSongPlayer.ticksSinceSongStarted`, while a song plays; the game saves it only then.
    fn jukebox_ticks(&self, pos: Pos) -> Option<i64> {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            Some(rdk_core::nbt::Nbt::Compound(m)) => match m.get("ticks_since_song_started")? {
                rdk_core::nbt::Nbt::Long(n) => Some(*n),
                rdk_core::nbt::Nbt::Int(n) => Some(*n as i64),
                _ => None,
            },
            _ => None,
        }
    }

    /// `JukeboxBlock.ownSignal`: 15 to every side while a song plays.
    pub(crate) fn jukebox_signal(&self, pos: Pos) -> i32 {
        if self.jukebox_ticks(pos).is_some() { 15 } else { 0 }
    }

    /// `JukeboxBlockEntity.getComparatorOutput`: the song's own number, playing or not.
    pub(crate) fn jukebox_analog(&self, pos: Pos) -> i32 {
        self.jukebox_song(pos).map_or(0, |(_, out)| out as i32)
    }

    /// `JukeboxSongPlayer.tick`: a song stops 20 ticks after its length, which tells the
    /// neighbours and comparators; every 20 ticks of play the particle colour is drawn.
    pub(crate) fn jukebox_tick(&mut self, pos: Pos, s: StateId) {
        let Some(ticks) = self.jukebox_ticks(pos) else { return };
        let Some((len, _)) = self.jukebox_song(pos) else { return };
        let set = |sim: &mut Self, v: Option<i64>| {
            if let Some(rdk_core::nbt::Nbt::Compound(m)) = sim.bes.get_mut(pos).and_then(|b| b.nbt.as_mut()) {
                match v {
                    Some(n) => _ = m.insert("ticks_since_song_started".into(), rdk_core::nbt::Nbt::Long(n)),
                    None => _ = m.remove("ticks_since_song_started"),
                }
            }
        };
        if ticks >= len as i64 + 20 {
            // `stop`, then `onSongChanged`.
            set(self, None);
            self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::state(s));
            self.update_neighbors_at(pos, self.block(s));
            self.block_entity_changed(pos);
        } else {
            if ticks % 20 == 0 {
                // `JUKEBOX_PLAY`, then `spawnMusicParticles`: the colour comes from the level's
                // generator.
                self.game_event_at(GameEvent::JukeboxPlay, pos, Context::state(s));
                self.random.next_int(4);
            }
            set(self, Some(ticks + 1));
        }
    }

    /// `JukeboxBlockEntity.popOutTheItem` as the block goes: a song that plays stops and tells
    /// the neighbours, the record hops out a little to the side, and the neighbours hear again.
    /// The block is already replaced, so `notifyItemChangedInJukebox` sets nothing.
    pub(crate) fn jukebox_pop_out(&mut self, pos: Pos, old: StateId) {
        let Some(record) = self.be_tag(pos, "RecordItem").and_then(|t| self.stack_from_nbt(&t)) else { return };
        let block = self.block(old);
        if self.jukebox_ticks(pos).is_some() {
            // `JukeboxSongPlayer.stop`.
            self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::of(None, Some(old)));
            self.update_neighbors_at(pos, block);
        }
        // RANDOM: offsetRandomXZ(level.getRandom(), 0.7F): two nextFloat.
        self.chance(pos, "throws the record out at a spot drawn by chance");
        let fx = (self.random.next_float() - 0.5) * 0.7f32;
        let fz = (self.random.next_float() - 0.5) * 0.7f32;
        let at = [pos.x as f64 + 0.5 + fx as f64, pos.y as f64 + 1.01, pos.z as f64 + 0.5 + fz as f64];
        self.spawn_item(at, record, 10);
        // `onSongChanged`.
        self.update_neighbors_at(pos, block);
    }

    // Lecterns.

    /// `LecternBlock.updateBelow`.
    fn lectern_update_below(&mut self, s: StateId, pos: Pos) {
        self.update_neighbors_at(pos.below(), self.block(s));
    }

    /// `LecternBlock.changePowered`.
    fn lectern_change_powered(&mut self, s: StateId, pos: Pos, powered: bool) {
        self.set_block(pos, self.p.with_flag(s, P::Powered, powered), flag::ALL);
        self.lectern_update_below(s, pos);
    }

    // Creaking hearts.

    pub(crate) fn heart_state(&self, s: StateId) -> &str {
        self.p.data.get(s, "creaking_heart_state").unwrap_or("uprooted")
    }

    /// `CreakingHeartBlock.hasRequiredLogs`.
    pub(crate) fn heart_has_logs(&self, s: StateId, pos: Pos) -> bool {
        let axis = self.p.data.get(s, "axis").unwrap_or("y");
        let dirs = match axis {
            "x" => [Dir::West, Dir::East],
            "z" => [Dir::North, Dir::South],
            _ => [Dir::Down, Dir::Up],
        };
        dirs.iter().all(|&d| {
            let n = self.get(pos.offset(d));
            self.p.info(n).has_tag("minecraft:pale_oak_logs") && self.p.data.get(n, "axis") == Some(axis)
        })
    }

    /// `CreakingHeartBlock.tick`, with `updateState`.
    fn heart_tick(&mut self, s: StateId, pos: Pos) {
        if self.heart_has_logs(s, pos) && self.heart_state(s) == "uprooted" {
            let heart_state = if self.creaking_active(pos) { "awake" } else { "dormant" };
            let new = self.p.data.with(s, "creaking_heart_state", heart_state);
            self.set_block(pos, new, flag::ALL);
        }
    }

    // Copper chests.

    /// `CopperChestBlock.chestCanConnectTo`.
    fn copper_chest_connects(&self, ns: StateId) -> bool {
        self.p.info(ns).has_tag("minecraft:copper_chests") && self.p.has(ns, P::Type)
    }

    /// `CopperChestBlock.updateShape`, around `ChestBlock.updateShape`, which calls the copper
    /// `chestCanConnectTo`. The water tick is scheduled with the other fluids.
    fn copper_chest_shape(&self, s: StateId, dir: Dir, ns: StateId) -> StateId {
        let p = &self.p;
        let connects = self.copper_chest_connects(ns);
        let mut out = s;
        if connects && dir.is_horizontal() {
            let nt = p.text(ns, P::Type);
            if p.text(s, P::Type) == "single"
                && nt != "single"
                && p.dir(s, P::Facing) == p.dir(ns, P::Facing)
                && self.chest_partner_dir(ns) == dir.opposite()
            {
                out = p.with_text(s, P::Type, if nt == "left" { "right" } else { "left" });
            }
        } else if !connects && self.chest_partner_dir(s) == dir {
            out = p.with_text(s, P::Type, "single");
        }
        if connects && p.text(out, P::Type) != "single" && self.chest_partner_dir(out) == dir {
            return self.with_properties_of(self.block(ns), out);
        }
        out
    }

    // Beehives.

    /// `BeehiveBlockEntity.serverTick`: each bee inside counts its time, and one in long enough
    /// leaves when it may; then, with bees inside, the level's generator draws for a sound.
    pub(crate) fn beehive_tick(&mut self, pos: Pos, s: StateId) {
        let Some(Nbt::List(bees)) = self.be_tag(pos, "bees") else { return };
        if bees.is_empty() {
            return;
        }
        let flower = crate::mob::kinds::nbt_pos(self.be_tag(pos, "flower_pos").as_ref());
        let mut kept = Vec::with_capacity(bees.len());
        let mut changed = false;
        for bee in bees {
            let Nbt::Compound(mut b) = bee else {
                kept.push(bee);
                continue;
            };
            let int = |b: &std::collections::HashMap<String, Nbt>, k: &str| match b.get(k) {
                Some(Nbt::Int(n)) => *n,
                _ => 0,
            };
            // `BeeData.tick`: `ticksInHive++ > minTicksInHive`.
            let ticks = int(&b, "ticks_in_hive");
            let due = ticks > int(&b, "min_ticks_in_hive");
            b.insert("ticks_in_hive".to_string(), Nbt::Int(ticks + 1));
            if due && self.release_bee(pos, s, &b, flower) {
                changed = true;
            } else {
                kept.push(Nbt::Compound(b));
            }
        }
        let inside = !kept.is_empty();
        self.set_be_tag(pos, "bees", Some(Nbt::List(kept)));
        if changed {
            self.block_entity_changed(pos);
        }
        // RANDOM: `level.getRandom().nextDouble() < 0.005`, whether the hive hums.
        if inside {
            self.random.next_double();
        }
    }

    /// `BeehiveBlockEntity.releaseOccupant` for a bee whose time is up, by `state`, the hive as it
    /// was when the tick began: with nectar it delivers honey. Returns whether it left.
    fn release_bee(&mut self, pos: Pos, state: StateId, bee: &std::collections::HashMap<String, Nbt>, flower: Option<Pos>) -> bool {
        let status = if matches!(bee.get("entity_data"), Some(Nbt::Compound(d)) if matches!(d.get("HasNectar"), Some(Nbt::Byte(1))))
        {
            crate::mob::kinds::BeeRelease::HoneyDelivered
        } else {
            crate::mob::kinds::BeeRelease::BeeReleased
        };
        self.beehive_release_occupant(pos, state, bee, status, flower).0
    }

    /// `BaseSpawner.serverTick`: nothing happens without a player within its range, and the
    /// simulator has no players in the world.
    pub(crate) fn spawner_tick(&mut self, pos: Pos) {
        self.note(pos, "a spawner works only with a player near it; the simulator has no players in the world");
    }

    /// The trial spawner's active configuration, `normal_config` or `ominous_config`: a name in
    /// the registry or written out; `TrialSpawnerConfig.DEFAULT` when missing.
    fn trial_config(&self, pos: Pos, ominous: bool) -> serde_json::Value {
        let key = if ominous { "ominous_config" } else { "normal_config" };
        match self.be_tag(pos, key) {
            Some(Nbt::String(id)) => self.p.data.trial_spawners.get(&id).cloned().unwrap_or(serde_json::Value::Null),
            Some(n @ Nbt::Compound(_)) => nbt_json(&n),
            _ => serde_json::Value::Null,
        }
    }

    /// `TrialSpawnerStateData.getOrCreateNextSpawnData`: the saved `spawn_data`, or one drawn
    /// from the configuration's `spawn_potentials` and saved. Returns whether it names an entity.
    fn trial_next_spawn(&mut self, pos: Pos, config: &serde_json::Value) -> bool {
        let names = |d: &Nbt| matches!(d, Nbt::Compound(m) if matches!(m.get("entity"), Some(Nbt::Compound(e)) if matches!(e.get("id"), Some(Nbt::String(_)))));
        if let Some(d) = self.be_tag(pos, "spawn_data") {
            return names(&d);
        }
        let potentials: Vec<&serde_json::Value> = config.get("spawn_potentials").and_then(|p| p.as_array()).map_or(Vec::new(), |l| l.iter().collect());
        let weight = |e: &serde_json::Value| e.get("weight").and_then(|w| w.as_i64()).unwrap_or(1) as i32;
        let total: i32 = potentials.iter().map(|e| weight(e)).sum();
        let data = if potentials.is_empty() || total <= 0 {
            Nbt::Compound(Default::default())
        } else {
            // RANDOM: `WeightedList.getRandom`: `random.nextInt(totalWeight)`, the mob it spawns next.
            let mut n = self.random.next_int(total);
            self.chance(pos, "the mob a trial spawner shows and spawns next is drawn by chance");
            let mut picked = potentials[potentials.len() - 1];
            for e in &potentials {
                n -= weight(e);
                if n < 0 {
                    picked = e;
                    break;
                }
            }
            picked.get("data").map_or(Nbt::Compound(Default::default()), rdk_core::brewing::json_to_nbt)
        };
        let named = names(&data);
        self.set_be_tag(pos, "spawn_data", Some(data));
        named
    }

    /// `TrialSpawnerStateData.resetStatistics`.
    fn trial_reset_statistics(&mut self, pos: Pos) {
        self.set_be_tag(pos, "registered_players", None);
        self.set_be_tag(pos, "total_mobs_spawned", None);
        self.set_be_tag(pos, "next_mob_spawns_at", None);
        self.set_be_tag(pos, "cooldown_ends_at", None);
    }

    /// `TrialSpawner.tickServer`, with no players in the world: the mobs it tracks are gone, and
    /// `TrialSpawnerState.tickAndGetNext` moves between the states that need no players.
    pub(crate) fn trial_spawner_tick(&mut self, pos: Pos, s: StateId) {
        let ominous = self.p.data.get(s, "ominous") == Some("true");
        let config = self.trial_config(pos, ominous);
        if matches!(self.be_tag(pos, "current_mobs"), Some(Nbt::List(l)) if !l.is_empty()) {
            let between = config.get("ticks_between_spawn").and_then(|t| t.as_i64()).unwrap_or(40);
            self.set_be_tag(pos, "current_mobs", None);
            self.set_be_tag(pos, "next_mob_spawns_at", Some(Nbt::Long(self.time as i64 + between)));
        }
        let rule_on = |k: &str| self.p.data.settings.game_rule(k) != Some("false");
        let can_spawn = rule_on("spawner_blocks_work") && self.difficulty_id() != 0 && rule_on("spawn_mobs");
        let has_potentials = config.get("spawn_potentials").and_then(|p| p.as_array()).is_some_and(|l| !l.is_empty());
        let state = self.p.data.get(s, "trial_spawner_state").unwrap_or("inactive").to_string();
        let next = match state.as_str() {
            // `getOrCreateDisplayEntity`: a mob to show moves it on.
            "inactive" => {
                if self.trial_next_spawn(pos, &config) {
                    "waiting_for_players"
                } else {
                    "inactive"
                }
            }
            "waiting_for_players" => {
                if !can_spawn {
                    self.trial_reset_statistics(pos);
                    "waiting_for_players"
                } else if !(self.trial_next_spawn(pos, &config) || has_potentials) {
                    "inactive"
                } else {
                    "waiting_for_players"
                }
            }
            "cooldown" => {
                let ends = match self.be_tag(pos, "cooldown_ends_at") {
                    Some(Nbt::Long(n)) => n,
                    Some(Nbt::Int(n)) => n as i64,
                    _ => 0,
                };
                if self.time as i64 >= ends {
                    // `removeOminous`, then `TrialSpawnerStateData.reset`.
                    if ominous {
                        self.set_block(pos, self.p.data.with(s, "ominous", "false"), flag::ALL);
                    }
                    self.set_be_tag(pos, "current_mobs", None);
                    self.set_be_tag(pos, "spawn_data", None);
                    self.trial_reset_statistics(pos);
                    "waiting_for_players"
                } else {
                    "cooldown"
                }
            }
            "active" => {
                if !can_spawn {
                    self.trial_reset_statistics(pos);
                    "waiting_for_players"
                } else if !(self.trial_next_spawn(pos, &config) || has_potentials) {
                    "inactive"
                } else {
                    self.note(pos, "an active trial spawner spawns mobs and gives rewards, which the simulator does not copy");
                    "active"
                }
            }
            other => {
                self.note(pos, format!("a trial spawner in the state {other}, ejecting its rewards, is not simulated"));
                return;
            }
        };
        self.trial_set_state(pos, &state, next);
    }

    /// `TrialSpawnerBlockEntity.setState`: `setChanged`, then the block's state.
    fn trial_set_state(&mut self, pos: Pos, from: &str, to: &str) {
        if from != to {
            self.block_entity_changed(pos);
            let now = self.get(pos);
            self.set_block(pos, self.p.data.with(now, "trial_spawner_state", to), flag::ALL);
        }
    }

    /// `BeehiveBlock.updateShape`: fire beside the hive sends its bees out.
    fn beehive_shape(&mut self, pos: Pos, dir: Dir) {
        let fire = self.p.info(self.get(pos.offset(dir))).is_a("FireBlock");
        if fire
            && self.bes.get(pos).is_some()
            && matches!(self.be_tag(pos, "bees"), Some(Nbt::List(l)) if !l.is_empty())
        {
            self.note(pos, "fire sends its bees out; bees are not simulated");
        }
    }

    // Suspicious sand and gravel.

    /// `BrushableBlock.tick`. `BrushableBlockEntity.checkReset` does nothing while no player
    /// brushes the block, as its brush count is then 0.
    fn brushable_tick(&mut self, s: StateId, pos: Pos) {
        if self.is_free(self.get(pos.below())) && pos.y >= crate::world::MIN_Y {
            // `FallingBlockEntity.fall`, then `disableDrop`.
            let i = self.fall(s, pos);
            self.cancel_drop(i);
        }
    }

    // Chests, barrels and ender chests.

    /// `recheckOpen` with `ContainerOpenersCounter.recheckOpeners`. Of the entities that open
    /// containers, the simulator has copper golems, which open chests; the player's screens are
    /// not simulated, so a barrel's and an ender chest's count stays 0, and `openerCountChanged`
    /// runs with 0 and 0: an ender chest sends its lid event, which only moves the lid, and a
    /// barrel does nothing.
    fn recheck_openers(&mut self, s: StateId, pos: Pos) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let info = self.p.info(s);
        if info.is_a("ChestBlock") {
            self.chest_recheck_openers(pos, s);
        } else if info.is_a("EnderChestBlock") {
            let b = self.p.data.block_index("minecraft:ender_chest").unwrap_or(self.block(s));
            self.block_event(pos, b, 1, 0);
        }
    }

    /// The opener count and widest interaction range of the chest at `pos`
    /// (`ChestBlockEntity.openersCounter`).
    fn chest_counter(&mut self, pos: Pos) -> Option<&mut (i32, f64)> {
        let uid = self.bes.get(pos)?.uid;
        Some(self.chest_openers.entry(uid).or_insert((0, 0.0)))
    }

    /// `ChestBlockEntity.getOpenCount`.
    pub(crate) fn chest_open_count(&self, pos: Pos) -> i32 {
        self.bes.get(pos).and_then(|b| self.chest_openers.get(&b.uid)).map_or(0, |c| c.0)
    }

    /// `ContainerOpenersCounter.getEntitiesWithContainerOpen` of the chest at `pos`: the
    /// entities near it, other than spectators, that hold it open.
    pub(crate) fn chest_users(&self, pos: Pos) -> Vec<usize> {
        let range = self.bes.get(pos).and_then(|b| self.chest_openers.get(&b.uid)).map_or(0.0, |c| c.1) + 4.0;
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x - range, y - range, z - range, x + 1.0 + range, y + 1.0 + range, z + 1.0 + range];
        (0..self.entities.len())
            .filter(|&j| {
                self.entities[j].alive
                    && crate::entity::intersects(&self.entities[j].aabb(), &area)
                    && self.is_living(j)
                    && !self.is_spectator(j)
                    && crate::mob::kinds::copper_golem_has_container_open(self, j, pos)
            })
            .collect()
    }

    /// `ChestBlockEntity.playSound`: a chest's left half is silent; the pitch is drawn.
    fn chest_lid_sound(&mut self, s: StateId) {
        if self.p.text(s, P::Type) != "left" {
            // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F` for the pitch.
            self.random.next_float();
        }
    }

    /// `ChestBlockEntity.signalOpenCount`: the lid event, and for a trapped chest whose count
    /// changed, its neighbours and those of the block below are updated.
    fn chest_signal_open_count(&mut self, pos: Pos, s: StateId, previous: i32, current: i32) {
        let block = self.block(s);
        self.block_event(pos, block, 1, current);
        if self.p.info(s).is_a("TrappedChestBlock") && previous != current {
            self.update_neighbors_at(pos, block);
            self.update_neighbors_at(pos.below(), block);
        }
    }

    /// `ChestBlockEntity.startOpen` with `ContainerOpenersCounter.incrementOpeners`, by entity
    /// `who`, which reaches `range` blocks.
    pub(crate) fn chest_start_open(&mut self, pos: Pos, who: usize, range: f64) {
        if self.is_spectator(who) {
            return;
        }
        let s = self.get(pos);
        let Some(c) = self.chest_counter(pos) else { return };
        let previous = c.0;
        c.0 += 1;
        let current = c.0;
        if previous == 0 {
            self.chest_lid_sound(s);
            let uid = self.entities[who].uid;
            let ctx = Context::of(Some(crate::vibration::Source::Entity(uid)), None);
            self.game_event_at(GameEvent::ContainerOpen, pos, ctx);
            self.schedule(pos, self.block(s), 5, priority::NORMAL);
        }
        self.chest_signal_open_count(pos, s, previous, current);
        if let Some(c) = self.chest_counter(pos) {
            c.1 = c.1.max(range);
        }
    }

    /// `ChestBlockEntity.stopOpen` with `ContainerOpenersCounter.decrementOpeners`.
    pub(crate) fn chest_stop_open(&mut self, pos: Pos, who: usize) {
        if self.is_spectator(who) {
            return;
        }
        let s = self.get(pos);
        let Some(c) = self.chest_counter(pos) else { return };
        let previous = c.0;
        c.0 -= 1;
        let current = c.0;
        if current == 0 {
            self.chest_lid_sound(s);
            let uid = self.entities[who].uid;
            let ctx = Context::of(Some(crate::vibration::Source::Entity(uid)), None);
            self.game_event_at(GameEvent::ContainerClose, pos, ctx);
            if let Some(c) = self.chest_counter(pos) {
                c.1 = 0.0;
            }
        }
        self.chest_signal_open_count(pos, s, previous, current);
    }

    /// `ContainerOpenersCounter.recheckOpeners` of a chest: the count becomes the number of
    /// entities holding it open, and while there are any it checks again in 5 ticks.
    fn chest_recheck_openers(&mut self, pos: Pos, s: StateId) {
        let users = self.chest_users(pos);
        let range = users.iter().map(|_| 3.0).fold(0.0f64, f64::max);
        let count = users.len() as i32;
        let Some(c) = self.chest_counter(pos) else { return };
        c.1 = range;
        let previous = c.0;
        if previous != count {
            if count != 0 && previous == 0 {
                self.chest_lid_sound(s);
                self.game_event_at(GameEvent::ContainerOpen, pos, Context::of(None, None));
            } else if count == 0 {
                self.chest_lid_sound(s);
                self.game_event_at(GameEvent::ContainerClose, pos, Context::of(None, None));
            }
            if let Some(c) = self.chest_counter(pos) {
                c.0 = count;
            }
        }
        self.chest_signal_open_count(pos, s, previous, count);
        if count > 0 {
            self.schedule(pos, self.block(s), 5, priority::NORMAL);
        }
    }

    /// `ChestBlock.isChestBlockedAt`: a conductor on top, or a cat sitting there.
    pub(crate) fn chest_blocked_at(&self, pos: Pos) -> bool {
        if self.conductor(self.get(pos.above())) {
            return true;
        }
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x, y + 1.0, z, x + 1.0, y + 2.0, z + 1.0];
        (0..self.entities.len()).any(|j| {
            self.entities[j].alive
                && self.is_mob(j)
                && self.living(j).id == "minecraft:cat"
                && crate::entity::intersects(&self.entities[j].aabb(), &area)
                && self.mob(j).sitting
        })
    }

    /// `ChestBlock.getContainer(block, state, level, pos, ignoreBeingBlocked)` through
    /// `DoubleBlockCombiner.combineWithNeigbour`: the chest's halves, first then second (a
    /// double chest's right half is its first), or none for a chest without its block entity or
    /// a blocked one.
    pub(crate) fn chest_halves(&self, pos: Pos, ignore_blocked: bool) -> Option<Vec<Pos>> {
        let s = self.get(pos);
        if !self.p.info(s).is_a("ChestBlock") || !matches!(self.bes.get(pos).map(|b| &b.data), Some(crate::world::Data::Container(_))) {
            return None;
        }
        let blocked = |at: Pos| !ignore_blocked && self.chest_blocked_at(at);
        if blocked(pos) {
            return None;
        }
        let ty = self.p.text(s, P::Type);
        if ty == "single" {
            return Some(vec![pos]);
        }
        let other = pos.offset(self.chest_partner_dir(s));
        let os = self.get(other);
        if self.block(os) == self.block(s)
            && self.p.text(os, P::Type) != "single"
            && self.p.text(os, P::Type) != ty
            && self.p.dir(os, P::Facing) == self.p.dir(s, P::Facing)
        {
            if blocked(other) {
                return None;
            }
            if matches!(self.bes.get(other).map(|b| &b.data), Some(crate::world::Data::Container(_))) {
                return Some(if ty == "right" { vec![pos, other] } else { vec![other, pos] });
            }
        }
        Some(vec![pos])
    }

    // Vaults.

    /// `VaultBlockEntity.Server.tick` with nobody about, as the simulator has no players: an
    /// active vault goes inactive at its next update, an unlocking one starts ejecting, and an
    /// ejecting one throws out its rewards one at a time, 20 ticks apart, then goes inactive.
    pub(crate) fn vault_tick(&mut self, pos: Pos, s: StateId) {
        let state = self.p.data.get(s, "vault_state").unwrap_or("inactive").to_string();
        let time = self.time as i64;
        let mut server = compound(self.be_tag(pos, "server_data"));
        let mut shared = compound(self.be_tag(pos, "shared_data"));
        let (mut server_dirty, mut shared_dirty) = (false, false);
        // `shouldCycleDisplayItem`.
        if time % 20 == 0 && state == "active" {
            self.vault_cycle_display(pos, &state, &mut shared, &mut shared_dirty);
        }
        let resumes = match server.get("state_updating_resumes_at") {
            Some(Nbt::Long(n)) => *n,
            Some(Nbt::Int(n)) => *n as i64,
            _ => 0,
        };
        if time >= resumes {
            // `VaultState.tickAndGetNext`; with no players connected the vault is never active.
            let next = match state.as_str() {
                "unlocking" => "ejecting",
                "ejecting" => {
                    let mut items = match server.get("items_to_eject") {
                        Some(Nbt::List(l)) => l.clone(),
                        _ => Vec::new(),
                    };
                    match items.pop() {
                        None => {
                            // `markEjectionFinished`.
                            server.insert("total_ejections_needed".into(), Nbt::Int(0));
                            vault_disconnect(&mut shared, &mut shared_dirty);
                            "inactive"
                        }
                        Some(item) => {
                            if let Some(st) = self.stack_from_nbt(&item) {
                                // `ejectResultItem`: the sound and particles aside.
                                let at = [pos.x as f64 + 0.5, pos.y as f64 + 1.2, pos.z as f64 + 0.5];
                                self.throw_item_with(at, Dir::Up, st, 2);
                            }
                            let shown = items.last().cloned();
                            server.insert("items_to_eject".into(), Nbt::List(items));
                            self.vault_set_display(&mut shared, shown, &mut shared_dirty);
                            "ejecting"
                        }
                    }
                }
                _ => {
                    vault_disconnect(&mut shared, &mut shared_dirty);
                    "inactive"
                }
            };
            server.insert("state_updating_resumes_at".into(), Nbt::Long(time + 20));
            server_dirty = true;
            if next != state {
                // `setVaultState`; leaving and entering play sounds, and only `INACTIVE.onEnter`
                // changes something.
                self.set_block(pos, self.p.data.with(s, "vault_state", next), flag::ALL);
                if next == "inactive" {
                    self.vault_set_display(&mut shared, None, &mut shared_dirty);
                }
            }
        }
        self.set_be_tag(pos, "server_data", Some(Nbt::Compound(server)));
        self.set_be_tag(pos, "shared_data", Some(Nbt::Compound(shared)));
        if server_dirty || shared_dirty {
            self.block_entity_changed(pos);
        }
    }

    /// `VaultBlockEntity.Server.cycleDisplayItemFromLootTable`.
    fn vault_cycle_display(&mut self, pos: Pos, state: &str, shared: &mut NbtMap, dirty: &mut bool) {
        // `canEjectReward`: a key it takes and a state other than inactive. With no `config` the
        // vault takes the default trial key.
        let key = match self.be_tag(pos, "config") {
            None => true,
            Some(c) => matches!(c, Nbt::Compound(ref m) if m.contains_key("key_item")),
        };
        if key && state != "inactive" {
            self.note(pos, "a vault shows an item drawn from its loot table, which the simulator does not copy");
        } else {
            self.vault_set_display(shared, None, dirty);
        }
    }

    /// `VaultSharedData.setDisplayItem`: dirty only when the item differs.
    fn vault_set_display(&self, shared: &mut NbtMap, item: Option<Nbt>, dirty: &mut bool) {
        let old = shared.get("display_item").and_then(|n| self.stack_from_nbt(n));
        let new = item.as_ref().and_then(|n| self.stack_from_nbt(n));
        if old != new {
            match item {
                Some(n) => _ = shared.insert("display_item".into(), n),
                None => _ = shared.remove("display_item"),
            }
            *dirty = true;
        }
    }

    // Test blocks and structure blocks. Their block entities keep `mode` and `powered` in their
    // saved tag; one made in the world has no tag yet and takes its mode from its block.

    /// A game master block entity's `mode`: the block's for a block entity made in the world, else
    /// the tag's if it names one of `modes`, else `modes[0]`, which a tag without one loads as.
    /// `from_state` turns the block's mode into the tag's spelling.
    fn master_mode(&self, pos: Pos, modes: &[&str], from_state: fn(&str) -> String) -> String {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            None => from_state(self.p.data.get(self.get(pos), "mode").unwrap_or(modes[0])),
            Some(_) => match self.be_tag(pos, "mode") {
                Some(Nbt::String(m)) if modes.contains(&m.as_str()) => m,
                _ => modes[0].to_string(),
            },
        }
    }

    fn master_powered(&self, pos: Pos) -> bool {
        matches!(self.be_tag(pos, "powered"), Some(Nbt::Byte(b)) if b != 0)
    }

    /// `setPowered`. The tag of a block entity made in the world starts with its mode, as
    /// `saveAdditional` would write it.
    fn set_master_powered(&mut self, pos: Pos, powered: bool, mode: &str) {
        if self.bes.get(pos).is_some_and(|b| b.nbt.is_none()) {
            self.set_be_tag(pos, "mode", Some(Nbt::String(mode.to_string())));
        }
        self.set_be_tag(pos, "powered", Some(Nbt::Byte(powered as i8)));
    }

    /// `TestBlockEntity.getMode`; a loaded tag without one loads as `fail`.
    fn test_mode(&self, pos: Pos) -> String {
        self.master_mode(pos, &["fail", "start", "log", "accept"], str::to_string)
    }

    /// `TestBlock.neighborChanged`: a test block not in start mode is triggered by a rising signal.
    fn test_neighbor_changed(&mut self, pos: Pos) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let mode = self.test_mode(pos);
        if mode == "start" {
            return;
        }
        let trigger = self.has_neighbor_signal(pos);
        let powered = self.master_powered(pos);
        if trigger && !powered {
            self.set_master_powered(pos, true, &mode);
            self.test_trigger(pos, &mode);
        } else if !trigger && powered {
            self.set_master_powered(pos, false, &mode);
        }
    }

    /// `TestBlockEntity.trigger`: a start block powers itself; the others only mark themselves
    /// triggered (and a log block logs its message), which only a running game test reads.
    fn test_trigger(&mut self, pos: Pos, mode: &str) {
        if mode == "start" {
            self.set_master_powered(pos, true, mode);
            self.update_neighbors_at(pos, self.block(self.get(pos)));
            // `willTickThisTick` only asks, and the answer is not used.
        } else {
            self.note(pos, "a test block is triggered, which only a running game test reads");
        }
    }

    /// `TestBlock.tick`: `TestBlockEntity.reset`, which lets a start block's power go.
    fn test_tick(&mut self, pos: Pos) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let mode = self.test_mode(pos);
        if mode == "start" {
            self.set_master_powered(pos, false, &mode);
            self.update_neighbors_at(pos, self.block(self.get(pos)));
        }
    }

    /// `TestBlock.ownSignal`: 15 to every side from a powered block in start mode, by the block's
    /// mode and the block entity's power.
    pub(crate) fn test_signal(&self, s: StateId, pos: Pos) -> i32 {
        if self.p.data.get(s, "mode") != Some("start") || self.bes.get(pos).is_none() {
            return 0;
        }
        if self.master_powered(pos) { 15 } else { 0 }
    }

    /// `StructureBlock.neighborChanged`: a rising signal triggers the block by its mode. Its
    /// `mode` tag is the mode's upper-case name (`StructureMode.LEGACY_CODEC`); a loaded tag
    /// without one loads as `DATA`.
    fn structure_neighbor_changed(&mut self, pos: Pos) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let mode = self.master_mode(pos, &["DATA", "SAVE", "LOAD", "CORNER"], str::to_uppercase);
        let trigger = self.has_neighbor_signal(pos);
        let powered = self.master_powered(pos);
        if trigger && !powered {
            self.set_master_powered(pos, true, &mode);
            // `StructureBlock.trigger`; a corner block only forgets a loaded template.
            match mode.as_str() {
                "SAVE" => self.note(pos, "a structure block saves a structure, which the simulator does not copy"),
                "LOAD" => self.note(pos, "a structure block places a structure, which the simulator does not copy"),
                _ => {}
            }
        } else if !trigger && powered {
            self.set_master_powered(pos, false, &mode);
        }
    }
}

type NbtMap = std::collections::HashMap<String, Nbt>;

fn compound(n: Option<Nbt>) -> NbtMap {
    match n {
        Some(Nbt::Compound(m)) => m,
        _ => NbtMap::new(),
    }
}

/// `VaultSharedData.updateConnectedPlayersWithinRange` with no players in range.
fn vault_disconnect(shared: &mut NbtMap, dirty: &mut bool) {
    if matches!(shared.get("connected_players"), Some(Nbt::List(l)) if !l.is_empty()) {
        shared.remove("connected_players");
        *dirty = true;
    }
}

/// NBT as JSON, for a configuration written out in a block entity's tag.
fn nbt_json(n: &Nbt) -> serde_json::Value {
    use serde_json::Value;
    match n {
        Nbt::Byte(b) => Value::from(*b),
        Nbt::Short(v) => Value::from(*v),
        Nbt::Int(v) => Value::from(*v),
        Nbt::Long(v) => Value::from(*v),
        Nbt::Float(v) => Value::from(*v),
        Nbt::Double(v) => Value::from(*v),
        Nbt::String(v) => Value::from(v.clone()),
        Nbt::List(l) => Value::Array(l.iter().map(nbt_json).collect()),
        Nbt::Compound(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), nbt_json(v))).collect()),
        _ => Value::Null,
    }
}
