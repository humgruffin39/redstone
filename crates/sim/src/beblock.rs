//! Blocks with block entities whose reactions are small: lecterns, jukeboxes, chiseled bookshelves,
//! decorated pots, creaking hearts, copper chests and golem statues, beehives, suspicious sand and
//! gravel, test and structure blocks, block events, and the openers check of chests and
//! barrels. Sculk blocks are dispatched to [`sculk`](crate::sculk). Also the dispatch of the
//! classes copied in [`rod`](crate::rod), [`sponge`](crate::sponge) and [`command`](crate::command).

use crate::Sim;
use crate::blocks::P;
use crate::kept::Kept;
use crate::level::flag;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent};
use crate::world::{Data, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// `BrushableBlock.TICK_DELAY`.
const BRUSH_DELAY: i32 = 2;

/// `BellBlockEntity`'s state, none of which it saves.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bell {
    last_ring: i64,
    ticks: i32,
    shaking: bool,
    /// `nearbyEntities`, by entity id.
    nearby: Option<Vec<u64>>,
    resonating: bool,
    resonation_ticks: i32,
}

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

    /// Names the block entity at `pos`: a container, a banner, a beacon, a command block, an
    /// enchanting table and a skull keep it in a field of their own, any other among the components
    /// it does not read (`BlockEntity.setComponents`).
    pub(crate) fn set_be_name(&mut self, pos: Pos, name: Option<Nbt>) {
        let own = match self.block_entity_type(self.get(pos)).trim_start_matches("minecraft:") {
            "chest" | "trapped_chest" | "barrel" | "shulker_box" | "dispenser" | "dropper" | "hopper" | "crafter"
            | "furnace" | "blast_furnace" | "smoker" | "brewing_stand" | "banner" | "beacon" | "command_block"
            | "enchanting_table" => Some("CustomName"),
            "skull" => Some("custom_name"),
            _ => None,
        };
        if let Some(key) = own {
            return self.set_be_tag(pos, key, name);
        }
        let mut components = match self.be_tag(pos, "components") {
            Some(Nbt::Compound(m)) => m,
            _ => Default::default(),
        };
        match name {
            Some(name) => _ = components.insert("minecraft:custom_name".to_string(), name),
            None => _ = components.remove("minecraft:custom_name"),
        }
        self.set_be_tag(pos, "components", Some(Nbt::Compound(components)));
    }

    // Dispatch, by the class whose method the block runs.

    /// `onPlace` of the classes this module dispatches; false for others.
    pub(crate) fn class_on_place(&mut self, s: StateId, pos: Pos, old: StateId) -> bool {
        match self.p.info(s).declarer("onPlace") {
            Some("LightningRodBlock") => self.rod_on_place(s, pos, old),
            Some("SpongeBlock") => self.sponge_on_place(s, pos, old),
            Some("WetSpongeBlock") => self.wet_sponge_on_place(pos),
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
            // `JukeboxBlock.neighborChanged`.
            Some("JukeboxBlock") => {
                let updated = self.jukebox_playlist_state(s, pos);
                if updated != s {
                    self.set_block(pos, updated, flag::CLIENTS);
                }
            }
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
            "BeehiveBlock" => self.beehive_shape(s, pos, dir),
            "CopperChestBlock" => return Some(self.copper_chest_shape(s, dir, ns)),
            "JukeboxBlock" => return Some(self.jukebox_playlist_state(s, pos)),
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
            Some("BellBlock") if a == 1 => {
                self.bell_rung(pos);
                true
            }
            // A chest's lid moves; a spawner's delay is reset only on the client.
            Some("ChestBlock" | "EnderChestBlock" | "SpawnerBlock") => a == 1,
            // `wobbleStartedAtTick`, which only times the wobble drawn.
            Some("DecoratedPotBlock") => a == 1 && (0..2).contains(&b),
            Some("ShulkerBoxBlock") => self.shulker_box_event(pos, a, b),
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

    // Bells.

    /// `BellBlockEntity.onHit`, before its block event: the bell swings from the hit on, and a
    /// swinging one starts over.
    pub(crate) fn bell_struck(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let bell = self.bells.entry(uid).or_default();
        if bell.shaking {
            bell.ticks = 0;
        } else {
            bell.shaking = true;
        }
    }

    /// `BellBlockEntity.triggerEvent`: the bell starts to swing, and the living things about
    /// (looked up at most every 60 ticks) that are within 32 remember hearing it.
    fn bell_rung(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let time = self.time as i64;
        let mut bell = self.bells.remove(&uid).unwrap_or_default();
        if time > bell.last_ring + 60 || bell.nearby.is_none() {
            bell.last_ring = time;
            let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
            let area = [x - 48.0, y - 48.0, z - 48.0, x + 49.0, y + 49.0, z + 49.0];
            let found = self.living_in(&area, crate::mob::EntityFilter::Living);
            bell.nearby = Some(found.into_iter().map(|j| self.entities[j].uid).collect());
        }
        for &u in bell.nearby.iter().flatten() {
            if let Some(j) = self.index_of(u)
                && self.is_alive(j)
                && crate::path::closer_to_center_than(pos, self.entities[j].pos, 32.0)
                && self.is_mob(j)
                && let Some(b) = self.mob_mut(j).brain.as_mut()
            {
                b.set(crate::mob::brain::Memory::HeardBellTime, crate::mob::brain::MemoryValue::Long(time));
            }
        }
        bell.resonation_ticks = 0;
        bell.ticks = 0;
        bell.shaking = true;
        self.bells.insert(uid, bell);
    }

    /// The raiders among a bell's `nearbyEntities` alive within `range`.
    fn bell_raiders(&self, pos: Pos, nearby: Option<&[u64]>, range: f64) -> Vec<usize> {
        nearby
            .into_iter()
            .flatten()
            .filter_map(|&u| self.index_of(u))
            .filter(|&j| {
                self.is_alive(j)
                    && crate::path::closer_to_center_than(pos, self.entities[j].pos, range)
                    && self.entity_type_is(j, "minecraft:raiders")
            })
            .collect()
    }

    /// `BellBlockEntity.serverTick`: a swinging bell with raiders within 32 resonates from its
    /// fifth tick on, and 40 ticks later the raiders within 48 glow for 60.
    pub(crate) fn bell_tick(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let Some(mut bell) = self.bells.remove(&uid) else { return };
        if bell.shaking {
            bell.ticks += 1;
        }
        if bell.ticks >= 50 {
            bell.shaking = false;
            bell.ticks = 0;
        }
        if bell.ticks >= 5
            && bell.resonation_ticks == 0
            && !self.bell_raiders(pos, bell.nearby.as_deref(), 32.0).is_empty()
        {
            bell.resonating = true;
        }
        if bell.resonating {
            if bell.resonation_ticks < 40 {
                bell.resonation_ticks += 1;
            } else {
                for j in self.bell_raiders(pos, bell.nearby.as_deref(), 48.0) {
                    self.living_add_effect(j, crate::living::EffectInstance::new("minecraft:glowing", 60, 0));
                }
                bell.resonating = false;
            }
        }
        self.bells.insert(uid, bell);
    }

    // Jukeboxes.

    /// `JukeboxSong.fromStack` of the record in the jukebox: its length in ticks and comparator output.
    fn jukebox_song(&self, pos: Pos) -> Option<(u32, u8)> {
        self.kept_item(pos, Kept::Record, 0).and_then(|st| self.record_song(&st))
    }

    /// `JukeboxSong.fromStack`: the song the stack's `jukebox_playable` names. The data lists the
    /// songs by the record that plays each, `music_disc_<song>`.
    pub(crate) fn record_song(&self, record: &Stack) -> Option<(u32, u8)> {
        let own = self.stack_component(record, "minecraft:jukebox_playable")?;
        let song = own.as_str()?.trim_start_matches("minecraft:");
        let songs = &self.p.data.jukebox_songs;
        songs.iter().find(|(i, ..)| i.strip_prefix("minecraft:music_disc_") == Some(song)).map(|&(_, len, out)| (len, out))
    }

    /// `JukeboxBlockEntity.isInPlaylistMode`: a chest above that is not half of a pair.
    pub(crate) fn jukebox_playlist(&self, pos: Pos) -> bool {
        let above = self.get(pos.above());
        self.p.info(above).has_tag("minecraft:jukebox_containers")
            && matches!(self.bes.get(pos.above()).map(|b| &b.data), Some(Data::Container(_)))
            && self.p.data.get(above, "type").is_none_or(|t| t == "single")
    }

    /// `JukeboxBlock.withUpdatedPlaylistMode`.
    pub(crate) fn jukebox_playlist_state(&self, s: StateId, pos: Pos) -> StateId {
        self.p.data.with(s, "playlist_mode", if self.jukebox_playlist(pos) { "true" } else { "false" })
    }

    /// `JukeboxBlockEntity.tryToAdvancePlaylist`: the next record of the container above, looked for
    /// from the slot after the last one, changes places with the one in the jukebox. With none there,
    /// the jukebox plays its own once more, if `replay`.
    fn jukebox_advance(&mut self, pos: Pos, replay: bool) {
        let Some(c) = self.block_container(pos.above()) else { return };
        // `getItem` draws a loot table not yet drawn.
        self.unpack_container_loot(pos.above(), None);
        let size = self.size(c) as i32;
        let last = self.be_tag(pos, "playlist_position").and_then(|n| crate::spawner::nbt_int(&n)).unwrap_or(-1);
        let start = last.clamp(-1, size);
        let next = (1..=size).map(|n| ((start + n) % size) as usize).find(|&slot| {
            self.item(c, slot).is_some_and(|st| self.stack_component(&st, "minecraft:jukebox_playable").is_some())
        });
        self.set_be_tag(pos, "playlist_position", next.map(|n| Nbt::Int(n as i32)));
        let mine = self.kept_item(pos, Kept::Record, 0);
        match next {
            Some(slot) => {
                let record = self.item(c, slot).map(|st| st.into_owned());
                self.set_item(c, slot, mine);
                self.jukebox_set_item(pos, record.as_ref());
            }
            None if replay => self.jukebox_set_item(pos, mine.as_ref()),
            None => {}
        }
    }

    /// `JukeboxBlockEntity.shouldLoop`.
    fn jukebox_loops(&self, pos: Pos) -> bool {
        self.jukebox_playlist(pos)
            && self
                .kept_item(pos, Kept::Record, 0)
                .is_some_and(|st| self.stack_component(&st, "minecraft:jukebox_playable").is_some())
    }

    /// `JukeboxBlockEntity.onSongChanged`: a song that is over makes way for the next one, then the
    /// neighbours and comparators hear.
    pub(crate) fn jukebox_song_changed(&mut self, pos: Pos, block: u32) {
        if self.jukebox_ticks(pos).is_none() && self.jukebox_loops(pos) {
            self.jukebox_advance(pos, true);
        }
        self.update_neighbors_at(pos, block);
        // `setChanged`, with the state the block entity had: the block itself may be gone.
        self.mark_unsaved(pos);
        self.update_neighbour_for_output_signal(pos, block);
    }

    /// Where `JukeboxBlockEntity.popOutTheItem` lets the record out: past the lid of the chest of a
    /// playlist, or else at a spot over the jukebox drawn by chance.
    pub(crate) fn jukebox_exit(&mut self, pos: Pos) -> [f64; 3] {
        if self.jukebox_playlist(pos) {
            return [pos.x as f64 + 0.5, pos.y as f64 + 2.2f32 as f64, pos.z as f64 + 0.5];
        }
        self.chance(pos, "the record pops out at a place drawn by chance");
        self.offset_random_xz(pos)
    }

    /// `JukeboxBlockEntity.loadAdditional`: whether a saved `ticks_since_song_started` starts a song.
    /// It takes a record with a song that is not over (`setSongWithoutPlaying`). A jukebox of an old
    /// version can have the ticks without a record (`JukeboxTicksSinceSongStartedFix`).
    pub(crate) fn song_goes_on(&self, record: Option<&rdk_core::nbt::Nbt>, ticks: i64) -> bool {
        record.and_then(|r| self.record_song(&self.stack_from_nbt(r)?)).is_some_and(|(len, _)| ticks < len as i64 + 20)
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

    /// `JukeboxBlockEntity.tickWithRecord` and `tickWithoutRecord`, by the block's state
    /// (`JukeboxBlock.getTicker`), with `JukeboxSongPlayer.tick`: a song stops 20 ticks after its
    /// length, and every 20 ticks of play the particle colour is drawn.
    pub(crate) fn jukebox_tick(&mut self, pos: Pos, s: StateId) {
        if self.p.data.get(s, "has_record") != Some("true") {
            if self.p.data.get(s, "playlist_mode") == Some("true") {
                self.jukebox_advance(pos, false);
            }
            return;
        }
        let Some(ticks) = self.jukebox_ticks(pos) else {
            if self.jukebox_loops(pos) {
                self.jukebox_advance(pos, true);
            }
            return;
        };
        let Some((len, _)) = self.jukebox_song(pos) else { return };
        if ticks >= len as i64 + 20 {
            // `stop`.
            self.set_be_tag(pos, "ticks_since_song_started", None);
            self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::state(s));
            self.jukebox_song_changed(pos, self.block(s));
        } else {
            if ticks % 20 == 0 {
                // `JUKEBOX_PLAY`, then `spawnMusicParticles`: the colour comes from the level's
                // generator.
                self.game_event_at(GameEvent::JukeboxPlay, pos, Context::state(s));
                self.random.next_int(4);
            }
            self.set_be_tag(pos, "ticks_since_song_started", Some(Nbt::Long(ticks + 1)));
        }
    }

    /// `JukeboxBlockEntity.popOutTheItem` as the block goes: a song that plays stops and tells
    /// the neighbours, the record hops out, and the neighbours hear again.
    /// The block is already replaced, so `notifyItemChangedInJukebox` sets nothing.
    pub(crate) fn jukebox_pop_out(&mut self, pos: Pos, old: StateId) {
        let Some(record) = self.kept_item(pos, Kept::Record, 0) else { return };
        let block = self.block(old);
        self.kept_put(pos, Kept::Record, 0, None);
        if self.jukebox_ticks(pos).is_some() {
            // `JukeboxSongPlayer.stop`.
            self.set_be_tag(pos, "ticks_since_song_started", None);
            self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::of(None, Some(old)));
            self.jukebox_song_changed(pos, block);
        }
        let at = self.jukebox_exit(pos);
        self.spawn_item(at, record, 10);
        self.jukebox_song_changed(pos, block);
    }

    // Lecterns.

    /// `LecternBlock.updateBelow`.
    pub(crate) fn lectern_update_below(&mut self, s: StateId, pos: Pos) {
        let front = self.p.dir(s, P::Facing).opposite();
        let orientation = self.initial_orientation(Some(front), Some(Dir::Up));
        self.update_neighbors_toward(pos.below(), self.block(s), orientation);
    }

    /// `LecternBlock.changePowered`.
    pub(crate) fn lectern_change_powered(&mut self, s: StateId, pos: Pos, powered: bool) {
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
            self.p.info(n).has_tag("minecraft:pale_oak_logs") && self.p.data.get(n, "axis").is_none_or(|a| a == axis)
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
    pub(crate) fn copper_chest_connects(&self, ns: StateId) -> bool {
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
            self.block_entity_super_changed(pos);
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

    /// `BeehiveBlock.updateShape`: fire beside the hive sends its bees out.
    fn beehive_shape(&mut self, s: StateId, pos: Pos, dir: Dir) {
        if self.p.info(self.get(pos.offset(dir))).is_a("FireBlock") {
            self.beehive_empty(pos, s, None, crate::mob::kinds::BeeRelease::Emergency);
        }
    }

    // Suspicious sand and gravel.

    /// `BrushableBlock.tick`.
    fn brushable_tick(&mut self, s: StateId, pos: Pos) {
        self.brushable_check_reset(pos);
        if self.is_free(self.get(pos.below())) && pos.y >= self.min_y() {
            // `FallingBlockEntity.fall`, then `disableDrop`.
            let i = self.fall(s, pos);
            self.cancel_drop(i);
        }
    }

    // Chests, barrels and ender chests.

    /// The opener count and widest interaction range of the container at `pos`
    /// (`ContainerOpenersCounter`).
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
                    && (self.player_menu_contains(j, pos)
                        || self.is_mob(j) && crate::mob::kinds::copper_golem_has_container_open(self, j, pos))
            })
            .collect()
    }

    /// `ContainerOpenersCounter.onOpen` and `onClose`: a chest's left half is silent.
    /// `BarrelBlockEntity.updateBlockState` follows the sound with neighbour updates.
    fn container_lid(&mut self, pos: Pos, s: StateId, open: bool) {
        if !self.p.info(s).is_a("ChestBlock") || self.p.text(s, P::Type) != "left" {
            // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F` for the pitch.
            self.random.next_float();
        }
        if self.p.info(s).is_a("BarrelBlock") {
            self.set_block(pos, self.p.with_flag(s, P::Open, open), flag::ALL);
        }
    }

    /// `ChestBlockEntity.signalOpenCount`: the lid event, and for a trapped chest whose count
    /// changed, its neighbours and those of the block below are updated.
    pub(crate) fn chest_signal_open_count(&mut self, pos: Pos, s: StateId, previous: i32, current: i32) {
        // `BarrelBlockEntity` sends no lid event.
        if self.p.info(s).is_a("BarrelBlock") {
            return;
        }
        let block = self.block(s);
        self.block_event(pos, block, 1, current);
        if self.p.info(s).is_a("TrappedChestBlock") && previous != current {
            let front = self.p.dir(s, P::Facing).opposite();
            let orientation = self.initial_orientation(Some(front), Some(Dir::Up));
            self.update_neighbors_toward(pos, block, orientation);
            self.update_neighbors_toward(pos.below(), block, orientation);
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
            self.container_lid(pos, s, true);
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
            self.container_lid(pos, s, false);
            let uid = self.entities[who].uid;
            let ctx = Context::of(Some(crate::vibration::Source::Entity(uid)), None);
            self.game_event_at(GameEvent::ContainerClose, pos, ctx);
            if let Some(c) = self.chest_counter(pos) {
                c.1 = 0.0;
            }
        }
        self.chest_signal_open_count(pos, s, previous, current);
    }

    /// `ContainerOpenersCounter.recheckOpeners`: recounts players and copper golems, then
    /// checks again in five ticks while there are any.
    fn recheck_openers(&mut self, s: StateId, pos: Pos) {
        let users = self.chest_users(pos);
        let range = users.iter().map(|&i| self.container_interaction_range(i)).fold(0.0f64, f64::max);
        let count = users.len() as i32;
        let Some(c) = self.chest_counter(pos) else { return };
        c.1 = range;
        let previous = c.0;
        if previous != count {
            if count != 0 && previous == 0 {
                self.container_lid(pos, s, true);
                self.game_event_at(GameEvent::ContainerOpen, pos, Context::of(None, None));
            } else if count == 0 {
                self.container_lid(pos, s, false);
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
        if self.conductor_at(pos.above()) {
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
        self.chest_halves_of(self.get(pos), pos, ignore_blocked)
    }

    /// [`Sim::chest_halves`] going by `s` as the state at `pos`.
    pub(crate) fn chest_halves_of(&self, s: StateId, pos: Pos, ignore_blocked: bool) -> Option<Vec<Pos>> {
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

    // Test blocks and structure blocks. Their block entities keep `mode` and `powered` in their
    // saved tag; one made in the world has no tag yet and takes its mode from its block.

    /// A game master block entity's `mode`: the block's for a block entity made in the world, else
    /// the tag's if it names one of `modes`, else `modes[0]`, which a tag without one loads as.
    /// `from_state` turns the block's mode into the tag's spelling.
    pub(crate) fn master_mode(&self, pos: Pos, modes: &[&str], from_state: fn(&str) -> String) -> String {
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
        let mode = self.structure_mode(pos);
        let trigger = self.has_neighbor_signal(pos);
        let powered = self.master_powered(pos);
        if trigger && !powered {
            self.set_master_powered(pos, true, &mode);
            self.structure_trigger(pos, &mode);
        } else if !trigger && powered {
            self.set_master_powered(pos, false, &mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        Sim::new(data.clone(), crate::Rules::detect(&data))
    }

    /// `BellBlockEntity.onHit` starts a swinging bell over at the hit, not at its block event, so
    /// one struck on its fourth tick (by a projectile, after the tick's block events) does not
    /// begin to resonate on what would have been its fifth.
    #[test]
    fn a_bell_struck_again_starts_over_before_its_block_event() {
        let mut sim = sim();
        let pos = Pos::new(0, 1, 0);
        let bell = sim.p.data.block("minecraft:bell").unwrap().default_state;
        sim.put(pos, bell);
        let still = crate::MobOptions { no_ai: true, ..Default::default() };
        sim.summon_mob("pillager", [5.5, 1.0, 5.5], &still).unwrap();
        let uid = sim.bes.get(pos).unwrap().uid;
        sim.ring_bell(pos, None, None);
        assert!(sim.bells[&uid].shaking);
        assert!(sim.trigger_event(bell, pos, 1, 0));
        for _ in 0..4 {
            sim.bell_tick(pos);
        }
        sim.ring_bell(pos, None, None);
        sim.bell_tick(pos);
        assert_eq!((sim.bells[&uid].ticks, sim.bells[&uid].resonating), (1, false));
        assert!(sim.trigger_event(bell, pos, 1, 0));
        for n in 1..=5 {
            sim.bell_tick(pos);
            assert_eq!(sim.bells[&uid].resonating, n == 5, "tick {n}");
        }
    }

    /// `getTicker` of these blocks asks for the state, or the dimension: one that stops ticking
    /// loses its place in `Level.blockEntityTickers` and comes back at the end, and one whose
    /// ticker stays keeps its place.
    #[test]
    fn a_block_entity_that_ticks_again_goes_to_the_end_of_the_line() {
        let first = Pos::new(0, 1, 0);
        let hopper = Pos::new(3, 1, 0);
        for (off, on, other) in [
            ("jukebox[has_record=false]", "jukebox[has_record=true]", None),
            (
                "creaking_heart[creaking_heart_state=uprooted]",
                "creaking_heart[creaking_heart_state=dormant]",
                Some("creaking_heart[creaking_heart_state=awake]"),
            ),
            (
                "potent_sulfur[potent_sulfur_state=dry]",
                "potent_sulfur[potent_sulfur_state=wet]",
                Some("potent_sulfur[potent_sulfur_state=dormant]"),
            ),
        ] {
            let mut sim = sim();
            let id = |sim: &Sim, s: &str| sim.p.data.id_of(&rdk_core::BlockState::parse(s).unwrap()).unwrap();
            let quiet = flag::CLIENTS | flag::KNOWN_SHAPE | flag::SKIP_ON_PLACE;
            let (off, on) = (id(&sim, off), id(&sim, on));
            sim.put(first, on);
            sim.put(hopper, id(&sim, "hopper"));
            assert_eq!(sim.bes.ticking(), [first, hopper]);
            if let Some(other) = other {
                let other = id(&sim, other);
                assert!(sim.set_block(first, other, quiet));
                assert_eq!(sim.bes.ticking(), [first, hopper]);
            }
            assert!(sim.set_block(first, off, quiet));
            assert_eq!(sim.bes.ticking(), [hopper]);
            assert!(sim.set_block(first, on, quiet));
            assert_eq!(sim.bes.ticking(), [hopper, first]);
        }
        for (dimension, ticks) in [(crate::Dimension::Overworld, true), (crate::Dimension::TheNether, false)] {
            let mut sim = sim();
            let data = sim.p.data.clone();
            sim.rules.set_dimension(&data, dimension);
            let detector = sim.p.data.block("minecraft:daylight_detector").unwrap().default_state;
            sim.put(first, detector);
            assert_eq!(!sim.bes.ticking().is_empty(), ticks);
        }
    }
}
