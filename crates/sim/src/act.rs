//! What a player or a command does to the world.

use crate::Sim;
use crate::actor::UseResult;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::load::Map;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use crate::held::ItemUse;
use crate::world::{Data, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::nbt::to_snbt;
use rdk_core::{Dir, Pos, StatePattern, Volume};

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
    /// Places a build with its lowest corner at `origin`, as [`put`](Self::put) writes blocks. Air
    /// is left out, and entities get new UUIDs as in `StructureTemplate.placeEntities`. Gives their
    /// ids. Nothing is placed if the game data lacks one of the blocks.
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

    /// Writes a block with no updates or reactions, as loading a saved world does. A block entity
    /// it needs is created empty.
    pub fn put(&mut self, pos: Pos, state: StateId) {
        if !self.in_bounds(pos) {
            return;
        }
        let old = self.world.set(pos, state);
        if old == state {
            return;
        }
        self.mark_unsaved(pos);
        self.count_change(pos, old, state, false);
        self.path_types.get_mut().invalidate(pos);
        // `PoiManager.checkConsistencyWithBlocks`.
        self.update_poi_on_block_state_change(pos, old, state);
        if self.has_be(old) {
            self.bes.remove(pos);
        }
        if self.has_be(state) && self.p.kind(state) != Kind::MovingPiston {
            self.new_block_entity(pos, state);
        }
    }

    /// Loads a block entity's saved tag, as loading a world does. The tag is kept for reading back.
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
        // `getInt` and `getFloat` take any number.
        let int = |v: Option<&Nbt>| v.and_then(crate::load::int).map(i64::from);
        let float_or = |k: &str, or: f32| get(k).and_then(crate::load::number).map_or(or, |n| n as f32);
        self.mark_unsaved(pos);
        let Some(be) = self.bes.get(pos) else { return };
        let data = match &be.data {
            Data::Comparator { .. } => Data::Comparator { output: int(get("OutputSignal")).unwrap_or(0) as i32 },
            Data::Container(old) => {
                let mut inv = crate::world::Inventory::new(old.items.len());
                if let Some(Nbt::List(items)) = get("Items") {
                    for it in items {
                        let Nbt::Compound(m) = it else { continue };
                        let (slot, Some(st)) = (crate::load_tag::slot(m), self.stack_from_nbt(it)) else { continue };
                        if let Some(s) = inv.items.get_mut(slot) {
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
                inv.brew.speed = float_or("speed_multiplier", 1.0);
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
                        // `slotCanBeDisabled`: an empty one.
                        if (0..9).contains(&i) && inv.items.get(i as usize).is_some_and(|s| s.is_none()) {
                            inv.disabled |= 1 << i;
                        }
                    }
                }
                Data::Container(inv)
            }
            // `PistonMovingBlockEntity.loadAdditional`.
            Data::Moving(old) => {
                let progress = float_or("progress", 0.0);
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

    /// `ItemStack.CODEC` as `ValueInput` takes it, errors included: a count outside 1 to 99 reads
    /// as 1. The older `Count` is not read.
    pub(crate) fn stack_from_nbt(&self, tag: &Nbt) -> Option<Stack> {
        let Nbt::Compound(m) = tag else { return None };
        let Some(Nbt::String(id)) = m.get("id") else { return None };
        let count = m.get("count").and_then(crate::load::int);
        let count = count.filter(|n| (1..=99).contains(n)).unwrap_or(1) as u32;
        let item = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
        if item == "minecraft:air" {
            return None;
        }
        let max = self.p.data.item(&item)?.max_stack;
        let components = m.get("components").filter(|c| matches!(c, Nbt::Compound(m) if !m.is_empty())).map(to_snbt);
        Some(self.settle_stack(Stack { item, count, max, components }))
    }

    /// As `Level.setBlockAndUpdate` and `/setblock` do.
    pub fn set(&mut self, pos: Pos, state: StateId) -> bool {
        self.set_block(pos, state, flag::ALL)
    }

    /// The state a player's placement gives when aiming for `want`. What the block decides itself,
    /// such as wire connections, is worked out; what needs clicks afterwards, such as repeater
    /// delay, starts at its default.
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

    /// A player places `want`, adjusted by [`Sim::placement_state`]. `None` when it cannot stand
    /// here.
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

    /// `BlockItem.place` from the point where the state `s` is chosen.
    pub(crate) fn place_state(&mut self, item_block: u32, pos: Pos, s: StateId, held: Option<&Stack>) -> Option<StateId> {
        self.place_state_by(item_block, pos, s, held, Some(self.actor_source()))
    }

    /// `PathBlock.getStateForPlacement` pushes entities up when it turns to dirt, before `canPlace`
    /// looks for them.
    pub(crate) fn path_push(&mut self, item_block: u32, s: StateId, pos: Pos) {
        let path = self.p.default_of(item_block);
        if self.p.info(path).declarer("getStateForPlacement") == Some("PathBlock") && self.block(s) != item_block {
            self.push_entities_up(path, s, pos);
        }
    }

    /// `by` is `None` when no player places it.
    pub(crate) fn place_state_by(&mut self, item_block: u32, pos: Pos, s: StateId, held: Option<&Stack>, by: Option<Source>) -> Option<StateId> {
        // `DoubleHighBlockItem.placeBlock`.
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
        self.game_event_at(GameEvent::BlockPlace, pos, Context::of(by, Some(placed)));
        Some(self.get(pos))
    }

    /// The blocks whose item is a `DoubleHighBlockItem`.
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

    /// Places a block as the bench player does: with the click whose result is closest to `want`
    /// (see [`Sim::best_click`]), then up to 16 clicks on its top, as for a repeater's delay.
    pub fn place_like_player(&mut self, pos: Pos, want: &StatePattern) -> Option<StateId> {
        let id = self.p.data.id_of(&want.0).ok()?;
        let (_, s) = self.best_click(pos, want)?;
        let s = self.placement_draws(s, pos);
        let item_block = self.item_block(self.block(id));
        self.path_push(item_block, s, pos);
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

    /// The bench player clicks the middle of the block's top with an empty hand. Returns whether it
    /// reacted.
    pub fn use_block(&mut self, pos: Pos, facing: Dir) -> bool {
        let hit = [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5];
        self.use_block_on(pos, Dir::Up, hit, facing)
    }

    /// With an empty hand. `hit` is in world coordinates. Returns whether the click was used.
    pub fn use_block_on(&mut self, pos: Pos, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        self.use_on(pos, None, face, hit, facing)
    }

    /// As the bench player. `hit` is in world coordinates. Returns whether the click was used.
    pub fn use_item_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> bool {
        self.use_on(pos, Some(held), face, hit, facing)
    }

    /// `ServerPlayerGameMode.useItemOn` for the bench player.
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

    /// `useItemOn`, then `useWithoutItem` when that passes the click on, which it does only for the
    /// main hand.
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

    /// `useWithoutItem`; `use_without_item` has the blocks without a kind of their own.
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

    /// As a saved world's pending block ticks load.
    pub fn schedule_tick(&mut self, pos: Pos, delay: i32) {
        let b = self.block(self.get(pos));
        self.schedule(pos, b, delay, priority::NORMAL);
    }

    pub fn run(&mut self, n: u64) {
        for _ in 0..n {
            self.tick();
        }
    }
}
