//! What a player or a command does to the world: placing, breaking and using blocks, and loading
//! blocks without side effects. Mirrors `BlockItem.place`, `ServerPlayerGameMode.destroyBlock` and
//! each block's `useWithoutItem`.

use crate::Sim;
use crate::actor::UseResult;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::load::Map;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent};
use crate::held::ItemUse;
use crate::world::{Data, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::nbt::to_snbt;
use rdk_core::{Dir, Pos, StatePattern, Volume};

/// Takes the UUIDs out of an entity's tag and those of its passengers.
fn forget_uuids(tag: &mut Map) {
    tag.remove("UUID");
    if let Some(Nbt::List(riders)) = tag.get_mut("Passengers") {
        for r in riders {
            if let Nbt::Compound(r) = r {
                forget_uuids(r);
            }
        }
    }
}

impl Sim {
    /// Puts a build, such as a schematic read from a file, into this level with its lowest corner at
    /// `origin`: its blocks but for air as [`put`](Self::put) writes them, each with its saved block
    /// entity, then its entities with what they saved but for their UUIDs, which are new as in
    /// `StructureTemplate.placeEntities`. Gives the ids of the entities. Nothing is placed if the
    /// game data lacks one of the blocks.
    pub fn place_volume(&mut self, build: &Volume, origin: Pos) -> anyhow::Result<Vec<u64>> {
        let palette = build.palette.iter().map(|s| self.p.data.id_of(s)).collect::<anyhow::Result<Vec<_>>>()?;
        let offset = origin - build.area.min;
        for (at, &k) in build.area.iter().zip(&build.blocks) {
            if build.palette[k as usize].is_air() {
                continue;
            }
            self.put(at + offset, palette[k as usize]);
            if let Some(tag) = build.block_entities.get(&at) {
                self.load_block_entity(at + offset, tag.clone());
                self.block_entity_changed(at + offset);
            }
        }
        let mut ids = Vec::new();
        for e in &build.entities {
            let at = [e.pos[0] + offset.x as f64, e.pos[1] + offset.y as f64, e.pos[2] + offset.z as f64];
            let cell = |p: [f64; 3]| {
                let [x, y, z] = p.map(|v| v.floor() as i32);
                Pos::new(x, y, z)
            };
            let mut tag = match &e.nbt {
                Some(Nbt::Compound(m)) => m.clone(),
                _ => Default::default(),
            };
            tag.insert("id".into(), Nbt::String(e.id.clone()));
            // What hangs keeps its block as far from its middle as it was saved.
            let saved = crate::load::Input(&tag);
            let hangs = saved.block_pos("block_pos").map(|block| {
                let was = saved.numbers::<3>("Pos").map_or(block, cell);
                let d = block - was;
                let near = [d.x, d.y, d.z].iter().all(|n| n.abs() < 16);
                if near { cell(at) + d } else { cell(at) }
            });
            if let Some(block) = hangs {
                tag.insert("block_pos".into(), crate::saved::block_pos(block));
                tag.insert("Pos".into(), crate::saved::vec3(at));
            }
            forget_uuids(&mut tag);
            match self.load_entity_at(&tag, hangs.is_none().then_some(at)) {
                Some(id) => ids.push(id),
                None => self.note(cell(at), format!("the simulator cannot make the build's {}", e.id)),
            }
        }
        Ok(ids)
    }

    /// Writes a block with no updates or reactions, as loading a saved world does. Block entities
    /// the block needs are created empty.
    pub fn put(&mut self, pos: Pos, state: StateId) {
        if !self.in_bounds(pos) {
            return;
        }
        let old = self.world.set(pos, state);
        if old == state {
            return;
        }
        self.count_change(pos, old, state, false);
        self.path_types.get_mut().invalidate(pos);
        // `PoiManager.checkConsistencyWithBlocks` as the chunk loads: its points follow its blocks.
        self.update_poi_on_block_state_change(pos, old, state);
        if self.has_be(old) {
            self.bes.remove(pos);
        }
        if self.has_be(state) && self.p.kind(state) != Kind::MovingPiston {
            self.new_block_entity(pos, state);
        }
    }

    /// What `loadAdditional` leaves out or fills in by the block: `tryLoadLootTable` leaves the
    /// items unread, a jigsaw without a joint takes its block's (`getDefaultJointType`), and a
    /// jukebox plays on only a song that its record has and that is not over.
    fn settle_block_entity_tag(&self, s: StateId, tag: &mut Nbt) {
        let Nbt::Compound(m) = tag else { return };
        let info = self.p.info(s);
        if (self.randomizable_container(s) || info.is_a("BrushableBlock"))
            && matches!(m.get("LootTable"), Some(Nbt::String(_)))
        {
            m.remove("Items");
            m.remove("item");
        }
        if info.is_a("JigsawBlock") && !matches!(m.get("joint"), Some(Nbt::String(j)) if j == "rollable" || j == "aligned") {
            let front = self.p.data.get(s, "orientation").unwrap_or("north_up");
            let upright = front.starts_with("up") || front.starts_with("down");
            m.insert("joint".into(), Nbt::String(if upright { "rollable" } else { "aligned" }.into()));
        }
        if info.is_a("JukeboxBlock") {
            let ticks = match m.get("ticks_since_song_started") {
                Some(Nbt::Long(n)) => *n,
                Some(Nbt::Int(n)) => *n as i64,
                _ => return,
            };
            if !self.song_goes_on(m.get("RecordItem"), ticks) {
                m.remove("ticks_since_song_started");
            }
        }
    }

    /// Loads a block entity's saved tag into the block at `pos`, as loading a world does: container
    /// items (`Items`, with `Slot`, `id` and `count`) and a comparator's `OutputSignal` are read; the
    /// tag is kept as it is for reading back.
    pub fn load_block_entity(&mut self, pos: Pos, mut tag: Nbt) {
        if self.p.info(self.get(pos)).is_a("StructureBlock") {
            crate::structures::clamp_area(&mut tag);
        }
        self.meet_uuids(&tag);
        self.settle_block_entity_tag(self.get(pos), &mut tag);
        let get = |k: &str| match &tag {
            Nbt::Compound(m) => m.get(k),
            _ => None,
        };
        let int = |v: Option<&Nbt>| match v {
            Some(Nbt::Byte(n)) => Some(*n as i64),
            Some(Nbt::Short(n)) => Some(*n as i64),
            Some(Nbt::Int(n)) => Some(*n as i64),
            Some(Nbt::Long(n)) => Some(*n),
            _ => None,
        };
        let Some(be) = self.bes.get(pos) else { return };
        let data = match &be.data {
            Data::Comparator { .. } => Data::Comparator { output: int(get("OutputSignal")).unwrap_or(0) as i32 },
            Data::Container(old) => {
                let mut inv = crate::world::Inventory::new(old.items.len());
                if let Some(Nbt::List(items)) = get("Items") {
                    for it in items {
                        let Nbt::Compound(m) = it else { continue };
                        let (Some(slot), Some(st)) = (int(m.get("Slot")), self.stack_from_nbt(it)) else { continue };
                        if let Some(s) = inv.items.get_mut(slot as usize) {
                            *s = Some(st);
                        }
                    }
                }
                inv.cooldown = int(get("TransferCooldown")).unwrap_or(-1) as i32;
                inv.crafting_ticks = int(get("crafting_ticks_remaining")).unwrap_or(0) as i32;
                inv.brew.time = int(get("BrewTime")).unwrap_or(0) as i32;
                if inv.brew.time > 0 {
                    inv.brew.ingredient = inv.items.get(3).cloned().flatten().map(|st| st.item);
                }
                inv.brew.total_time = int(get("total_brew_time")).unwrap_or(400) as i32;
                inv.brew.fuel = int(get("Fuel")).unwrap_or(0) as i32;
                inv.brew.total_fuel = int(get("total_fuel")).unwrap_or(20) as i32;
                inv.brew.speed = match get("speed_multiplier") {
                    Some(Nbt::Float(f)) => *f,
                    _ => 1.0,
                };
                inv.cook = crate::cook::Cook {
                    spent: int(get("cooking_time_spent")).unwrap_or(0) as i32,
                    total: int(get("cooking_total_time")).unwrap_or(0) as i32,
                    lit: int(get("lit_time_remaining")).unwrap_or(0) as i32,
                    lit_total: int(get("lit_total_time")).unwrap_or(0) as i32,
                    speed: inv.brew.speed,
                    used: match get("RecipesUsed") {
                        Some(Nbt::Compound(m)) => m.iter().filter_map(|(k, v)| int(Some(v)).map(|n| (k.clone(), n as i32))).collect(),
                        _ => Vec::new(),
                    },
                };
                if let Some(Nbt::IntArray(a)) = get("disabled_slots") {
                    for &i in a.iter() {
                        if (0..9).contains(&i) {
                            inv.disabled |= 1 << i;
                        }
                    }
                }
                Data::Container(inv)
            }
            // `PistonMovingBlockEntity.loadAdditional`.
            Data::Moving(old) => {
                let float = |k: &str| match get(k) {
                    Some(Nbt::Float(f)) => *f,
                    _ => 0.0,
                };
                let progress = float("progress");
                Data::Moving(crate::world::Moving {
                    moved: get("blockState").and_then(|v| self.state_from_nbt(v)).unwrap_or(self.air()),
                    dir: Dir::from_index(int(get("facing")).unwrap_or(0).clamp(0, 5) as usize),
                    extending: int(get("extending")).unwrap_or(0) != 0,
                    source: int(get("source")).unwrap_or(0) != 0,
                    progress,
                    progress_o: progress,
                    last_ticked: old.last_ticked,
                })
            }
            Data::Listener(_) => Data::Listener(Box::new(self.load_listening(&tag))),
            other => other.clone(),
        };
        if let Some(be) = self.bes.map.get_mut(&pos) {
            be.data = data;
            be.nbt = Some(tag);
        }
        if self.p.info(self.get(pos)).is_a("LecternBlock") {
            self.lectern_loaded(pos);
        }
    }

    /// An item stack as the game saves it: `{id, count, components}`, or the older `Count`.
    pub(crate) fn stack_from_nbt(&self, tag: &Nbt) -> Option<Stack> {
        let Nbt::Compound(m) = tag else { return None };
        let int = |v: Option<&Nbt>| match v {
            Some(Nbt::Byte(n)) => Some(*n as i64),
            Some(Nbt::Short(n)) => Some(*n as i64),
            Some(Nbt::Int(n)) => Some(*n as i64),
            Some(Nbt::Long(n)) => Some(*n),
            _ => None,
        };
        let Some(Nbt::String(id)) = m.get("id") else { return None };
        let count = int(m.get("count").or(m.get("Count"))).unwrap_or(1).max(1) as u32;
        let item = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
        let components = m.get("components").map(to_snbt);
        let max = match m.get("components") {
            Some(Nbt::Compound(c)) => int(c.get("minecraft:max_stack_size")).map(|n| n as u32),
            _ => None,
        };
        let max = max.unwrap_or_else(|| self.p.data.item(&item).map_or(64, |i| i.max_stack));
        Some(Stack { item, count, max, components })
    }

    /// Sets a block with neighbour updates, as `Level.setBlockAndUpdate` and `/setblock` do.
    pub fn set(&mut self, pos: Pos, state: StateId) -> bool {
        self.set_block(pos, state, flag::ALL)
    }

    /// The state a player's placement gives here when aiming for `want`: what the block decides on
    /// its own, such as lamp light or wire connections, replaces the parts of `want` it controls;
    /// settings that need clicks after placing, such as repeater delay, start at their defaults.
    pub fn placement_state(&self, want: StateId, pos: Pos) -> StateId {
        let p = &self.p;
        let base = p.default_of(self.block(want));
        let keep = |s: StateId, props: &[P]| {
            props.iter().fold(s, |s, &q| if p.has(want, q) { p.with_index(s, q, p.index(want, q)) } else { s })
        };
        match p.kind(want) {
            Kind::Wire => self.wire_placement(pos),
            Kind::Repeater => {
                let s = keep(base, &[P::Facing]);
                p.with_flag(s, P::Locked, self.repeater_locked(pos, s))
            }
            Kind::Comparator | Kind::Observer | Kind::Piston => keep(base, &[P::Facing]),
            Kind::RedstoneTorch => base,
            Kind::ConcretePowder if self.should_solidify(pos, self.get(pos)) => self.concrete_of(base),
            Kind::RedstoneWallTorch | Kind::WallTorch => keep(base, &[P::Facing]),
            Kind::Lever | Kind::Button => keep(base, &[P::Face, P::Facing]),
            Kind::Lamp => p.with_flag(base, P::Lit, self.has_neighbor_signal(pos)),
            Kind::Door => {
                let open = self.has_neighbor_signal(pos) || self.has_neighbor_signal(pos.above());
                let s = keep(base, &[P::Facing, P::Hinge]);
                let s = p.with_text(s, P::Half, "lower");
                p.with_flag(p.with_flag(s, P::Powered, open), P::Open, open)
            }
            Kind::Trapdoor => {
                let open = self.has_neighbor_signal(pos);
                let s = keep(base, &[P::Facing, P::Half]);
                p.with_flag(p.with_flag(s, P::Powered, open), P::Open, open)
            }
            Kind::FenceGate => {
                let open = self.has_neighbor_signal(pos);
                let s = keep(base, &[P::Facing]);
                let s = p.with_flag(p.with_flag(s, P::Powered, open), P::Open, open);
                let f = p.dir(s, P::Facing);
                let wall = |d: Dir| self.p.info(self.get(pos.offset(d))).has_tag("minecraft:walls");
                p.with_flag(s, P::InWall, wall(f.clockwise()) || wall(f.counter_clockwise()))
            }
            Kind::NoteBlock => self.note_instrument(base, pos),
            Kind::Hopper | Kind::Dispenser | Kind::Crafter => keep(base, &[P::Facing, P::Orientation]),
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => keep(base, &[P::Shape]),
            Kind::DaylightDetector | Kind::Target | Kind::CopperBulb | Kind::PressurePlate => base,
            _ => want,
        }
    }

    /// A player places a block: `want` adjusted by [`Sim::placement_state`], then the block's
    /// `setPlacedBy`. Returns the state placed, or `None` when it cannot stand here.
    pub fn place(&mut self, pos: Pos, want: StateId) -> Option<StateId> {
        let s = self.placement_state(want, pos);
        let s = self.placement_draws(s, pos);
        if !self.can_survive(s, pos)
            || !self.p.has_flag(self.get(pos), rdk_core::data::flags::REPLACEABLE)
            || !self.unobstructed(s, pos)
        {
            return None;
        }
        let item_block = self.item_block(self.block(want));
        self.place_state(item_block, pos, s, None)
    }

    /// Puts a block a player's click chose, as `BlockItem.place` does after choosing: what the
    /// item does first, set with updates, then the block's `setPlacedBy`.
    pub(crate) fn place_state(&mut self, item_block: u32, pos: Pos, s: StateId, held: Option<&Stack>) -> Option<StateId> {
        let item_base = self.p.default_of(item_block);
        // `PathBlock.getStateForPlacement` lifts entities out of the way when it turns to dirt.
        if self.p.info(item_base).declarer("getStateForPlacement") == Some("PathBlock") && self.block(s) != item_block {
            self.push_entities_up(item_base, s, pos);
        }
        // `DoubleHighBlockItem.placeBlock`: the place above is cleared to air or water first.
        if self.double_high_item(item_block) {
            let above = pos.above();
            let clear = if self.fluid_at(above).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water) {
                self.p.default_of(self.p.t.water)
            } else {
                self.air()
            };
            self.set_block(above, clear, flag::ALL | flag::IMMEDIATE | flag::KNOWN_SHAPE);
        }
        if !self.set_block(pos, s, flag::ALL | flag::IMMEDIATE) {
            return None;
        }
        let mut placed = self.get(pos);
        if self.block(placed) == self.block(s) {
            if let Some(held) = held {
                placed = self.apply_item_to_placed(pos, placed, held);
            }
            match self.p.kind(placed) {
                Kind::Repeater | Kind::Comparator => self.diode_placed(placed, pos),
                Kind::Piston => self.piston_check(placed, pos),
                Kind::Door => {
                    let upper = self.p.with_text(placed, P::Half, "upper");
                    self.set_block(pos.above(), upper, flag::ALL);
                }
                _ if self.is_hook(placed) => self.hook_calculate(pos, placed, false, false, -1, None),
                // `WitherSkullBlock.setPlacedBy`.
                _ if self.p.info(placed).is_a("WitherSkullBlock") || self.p.info(placed).is_a("WitherWallSkullBlock") => {
                    self.try_spawn_wither(pos)
                }
                _ => self.set_placed_by(pos, placed, held),
            }
            self.placed_notes(pos, placed);
        }
        self.player_event(GameEvent::BlockPlace, pos, Some(placed));
        Some(self.get(pos))
    }

    /// Whether the item for `block` is a `DoubleHighBlockItem`: doors, small dripleaf and the
    /// tall flowers and grasses.
    fn double_high_item(&self, block: u32) -> bool {
        let s = self.p.default_of(block);
        self.p.kind(s) == Kind::Door
            || matches!(
                self.p.info(s).id.as_str(),
                "minecraft:small_dripleaf"
                    | "minecraft:sunflower"
                    | "minecraft:lilac"
                    | "minecraft:rose_bush"
                    | "minecraft:peony"
                    | "minecraft:tall_grass"
                    | "minecraft:large_fern"
            )
    }

    /// Places a block as the bench player does: tries every click (see [`Sim::best_click`]), places
    /// with the one closest to `want`, then right-clicks its top up to 16 times until it matches, as
    /// for a repeater's delay. Returns the state it ends in, or `None` when no click places it.
    pub fn place_like_player(&mut self, pos: Pos, want: &StatePattern) -> Option<StateId> {
        let id = self.p.data.id_of(&want.0).ok()?;
        let (_, s) = self.best_click(pos, want)?;
        let s = self.placement_draws(s, pos);
        let item_block = self.item_block(self.block(id));
        let first = self.place_state(item_block, pos, s, None)?;
        let matches = |sim: &Sim, s: StateId| want.matches(&sim.p.data.to_state(s));
        let mut now = first;
        for _ in 0..16 {
            if self.block(now) != self.block(id) || matches(self, now) {
                break;
            }
            // Clicking the top while looking down: the player faces south.
            self.use_block(pos, Dir::South);
            let after = self.get(pos);
            if after == now || after == first {
                break;
            }
            now = after;
        }
        Some(self.get(pos))
    }

    /// A player uses a block with an empty hand, clicking the middle of its top while looking
    /// toward `facing`, as the bench player does. Returns whether it reacted.
    pub fn use_block(&mut self, pos: Pos, facing: Dir) -> bool {
        let hit = [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5];
        self.use_block_on(pos, Dir::Up, hit, facing)
    }

    /// A player uses a block with an empty hand, clicking its face `face` at the point `hit`
    /// while looking toward `facing`. Returns whether the click was used.
    pub fn use_block_on(&mut self, pos: Pos, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        self.use_on(pos, None, face, hit, facing)
    }

    /// A player uses the stack `held` on a block, clicking its face `face` at the point `hit`
    /// while looking toward `facing`, as the bench player does. Returns whether the click was used.
    pub fn use_item_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        self.use_on(pos, Some(held), face, hit, facing)
    }

    /// `ServerPlayerGameMode.useItemOn` for the bench player: the block's reaction, then the
    /// item's own `useOn`.
    fn use_on(&mut self, pos: Pos, held: Option<&Stack>, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        // `Level.mayInteract`.
        if !self.border.contains_block(pos) {
            return false;
        }
        let s = self.get(pos);
        let mut used = self.block_use(pos, s, held, face, hit, facing);
        if !used.consumes_action()
            && let Some(h) = held
        {
            used = self.item_use_on(pos, h, face, hit, facing);
        }
        used.consumes_action()
    }

    /// The block's `useItemOn`, then its `useWithoutItem` when that passes the click on, which it
    /// does only for the main hand.
    pub(crate) fn block_use(
        &mut self,
        pos: Pos,
        s: StateId,
        held: Option<&Stack>,
        face: Dir,
        hit: [f64; 3],
        facing: Dir,
    ) -> UseResult {
        match self.item_use(pos, s, held, face, hit, facing) {
            ItemUse::Done(used) => {
                if let (true, Some(i), Some(held)) = (used, self.actor(), held) {
                    self.award_block_item_use(i, s, held);
                }
                used.into()
            }
            ItemUse::Consume => UseResult::Consume,
            ItemUse::TryEmptyHand if self.actor_off_hand() => UseResult::Pass,
            ItemUse::TryEmptyHand => {
                let opens = self.actor().is_some() && self.container_menu_at(pos).is_some();
                let used = self.use_without(pos, s, face, hit, facing);
                if let Some(i) = self.actor().filter(|_| used.consumes_action()) {
                    self.award_block_use(i, s, opens);
                }
                used
            }
        }
    }

    /// `useWithoutItem`: the blocks with a kind of their own, then the rest by class.
    fn use_without(&mut self, pos: Pos, s: StateId, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        let p = self.p.clone();
        let by_hand = || {
            p.info(s).fields.get("type").and_then(|t| t.get("canOpenByHand")).and_then(|v| v.as_bool()).unwrap_or(true)
        };
        match p.kind(s) {
            Kind::Lever => {
                let n = p.cycle(s, P::Powered);
                self.set_block(pos, n, flag::ALL);
                self.attached_notify(n, pos);
                let on = p.flag(n, P::Powered);
                // `LeverBlock.useWithoutItem` pulls it for no player, so the event has no source.
                let event = if on { GameEvent::BlockActivate } else { GameEvent::BlockDeactivate };
                self.game_event_at(event, pos, Context::default());
                UseResult::Success
            }
            Kind::Button => {
                if p.flag(s, P::Powered) {
                    return UseResult::Consume;
                }
                self.set_block(pos, p.with_flag(s, P::Powered, true), flag::ALL);
                self.attached_notify(s, pos);
                let ticks = p.info(s).field_i64("ticksToStayPressed").unwrap_or(20) as i32;
                self.schedule(pos, self.block(s), ticks, priority::NORMAL);
                self.player_event(GameEvent::BlockActivate, pos, None);
                UseResult::Success
            }
            Kind::Repeater | Kind::Comparator | Kind::Wire | Kind::DaylightDetector if !self.actor_may_build() => {
                UseResult::Pass
            }
            Kind::Repeater | Kind::Comparator => {
                self.diode_use(s, pos);
                UseResult::Success
            }
            Kind::Wire => self.wire_use(s, pos).into(),
            Kind::NoteBlock => {
                let n = p.cycle(s, P::Note);
                self.set_block(pos, n, flag::ALL);
                self.play_note(n, pos, Some(self.actor_source()));
                UseResult::Success
            }
            Kind::Door if by_hand() => {
                let n = p.cycle(s, P::Open);
                self.set_block(pos, n, flag::CLIENTS | flag::IMMEDIATE);
                self.open_sound(pos, p.flag(n, P::Open), Some(self.actor_source()));
                if self.rules.double_doors {
                    self.sync_double_door(pos);
                }
                UseResult::Success
            }
            Kind::Trapdoor if by_hand() => {
                let n = p.cycle(s, P::Open);
                self.set_block(pos, n, flag::CLIENTS);
                if p.flag(n, P::Waterlogged) {
                    self.schedule_water(pos);
                }
                self.open_sound(pos, p.flag(n, P::Open), Some(self.actor_source()));
                if self.rules.double_doors {
                    self.sync_trapdoors(pos);
                }
                UseResult::Success
            }
            Kind::FenceGate => {
                let n = if p.flag(s, P::Open) {
                    p.with_flag(s, P::Open, false)
                } else {
                    let s = if p.dir(s, P::Facing) == facing.opposite() { p.with_dir(s, P::Facing, facing) } else { s };
                    p.with_flag(s, P::Open, true)
                };
                self.set_block(pos, n, flag::CLIENTS | flag::IMMEDIATE);
                self.open_sound(pos, p.flag(n, P::Open), Some(self.actor_source()));
                if self.rules.double_doors {
                    self.sync_fence_gates(pos);
                }
                UseResult::Success
            }
            // `DaylightDetectorBlock.useWithoutItem`.
            Kind::DaylightDetector => {
                let n = p.cycle(s, P::Inverted);
                self.set_block(pos, n, flag::CLIENTS);
                self.player_event(GameEvent::BlockChange, pos, Some(n));
                self.daylight_update_signal_strength(n, pos);
                UseResult::Success
            }
            _ => self.use_without_item(pos, s, face, hit, facing),
        }
    }

    // Josanism's door sync, from its `DoorBlockMixin`, `TrapDoorBlockMixin` and `FenceGateBlockMixin`.

    fn sync_double_door(&mut self, pos: Pos) {
        let cur = self.get(pos);
        if self.p.kind(cur) != Kind::Door {
            return;
        }
        let p = self.p.clone();
        let facing = p.dir(cur, P::Facing);
        let left = p.text(cur, P::Hinge) == "left";
        let open = p.flag(cur, P::Open);
        let other = pos.offset(if left { facing.clockwise() } else { facing.counter_clockwise() });
        let o = self.get(other);
        if self.is(o, self.block(cur))
            && p.dir(o, P::Facing) == facing
            && p.text(o, P::Hinge) != p.text(cur, P::Hinge)
            && p.text(o, P::Half) == p.text(cur, P::Half)
            && p.flag(o, P::Open) != open
        {
            self.set_block(other, p.with_flag(o, P::Open, open), flag::CLIENTS | flag::IMMEDIATE);
        }
    }

    fn sync_trapdoors(&mut self, pos: Pos) {
        let cur = self.get(pos);
        if self.p.kind(cur) != Kind::Trapdoor {
            return;
        }
        let p = self.p.clone();
        let facing = p.dir(cur, P::Facing);
        let open = p.flag(cur, P::Open);
        for d in Dir::HORIZONTAL {
            let at = pos.offset(d);
            let o = self.get(at);
            if self.is(o, self.block(cur))
                && p.text(o, P::Half) == p.text(cur, P::Half)
                && p.flag(o, P::Open) != open
                && p.dir(o, P::Facing).axis() == facing.axis()
            {
                self.set_block(at, p.with_flag(o, P::Open, open), flag::CLIENTS);
            }
        }
    }

    fn sync_fence_gates(&mut self, pos: Pos) {
        let cur = self.get(pos);
        if self.p.kind(cur) != Kind::FenceGate {
            return;
        }
        let p = self.p.clone();
        let facing = p.dir(cur, P::Facing);
        let open = p.flag(cur, P::Open);
        for d in [facing.clockwise(), facing.counter_clockwise(), Dir::Up, Dir::Down] {
            let at = pos.offset(d);
            let o = self.get(at);
            if self.is(o, self.block(cur)) && p.dir(o, P::Facing).axis() == facing.axis() && p.flag(o, P::Open) != open
            {
                let n = p.with_dir(p.with_flag(o, P::Open, open), P::Facing, facing);
                self.set_block(at, n, flag::CLIENTS | flag::IMMEDIATE);
            }
        }
    }

    /// Schedules a tick for the block at `pos`, `delay` ticks from now, as a saved world's pending
    /// block ticks load.
    pub fn schedule_tick(&mut self, pos: Pos, delay: i32) {
        let b = self.block(self.get(pos));
        self.schedule(pos, b, delay, priority::NORMAL);
    }

    /// Runs `n` game ticks.
    pub fn run(&mut self, n: u64) {
        for _ in 0..n {
            self.tick();
        }
    }
}
