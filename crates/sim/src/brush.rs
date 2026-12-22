//! A brush on suspicious sand and gravel: `BrushItem` and `BrushableBlockEntity`.

use crate::Sim;
use crate::level::flag;
use crate::loot::LootParams;
use crate::projectile::{add, scale};
use crate::actor::UseResult;
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// What a `BrushableBlockEntity` keeps while it is brushed.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Brushing {
    count: i32,
    resets_at: i64,
    cooldown_ends_at: i64,
    direction: Option<Dir>,
}

impl Brushing {
    /// `getCompletionState`: the property `dusted`.
    fn dusted(self) -> &'static str {
        match self.count {
            0 => "0",
            1..=2 => "1",
            3..=5 => "2",
            _ => "3",
        }
    }
}

impl Sim {
    /// `BrushItem.useOn`: a player looking at a block starts brushing.
    pub(crate) fn use_brush_on(&mut self) -> UseResult {
        if let (Some(i), Some(a)) = (self.actor(), self.acting)
            && self.brushed_block(i).is_some()
        {
            self.mob_start_using_item(i, a.hand);
        }
        UseResult::Consume
    }

    /// `BrushItem.calculateHitResult`: the block player `i` looks at within its reach, unless an
    /// entity or the world border is met first.
    fn brushed_block(&self, i: usize) -> Option<(Pos, Dir, bool)> {
        let l = self.living(i);
        let view = crate::shooter::view_vector(l.x_rot, l.y_rot);
        let e = &self.entities[i];
        let from = [e.pos[0], self.eye_y(i), e.pos[2]];
        let delta = scale(view, l.attributes.value("minecraft:block_interaction_range"));
        let hit = self.clip_including_border(from, add(from, delta), &self.coll_ctx(i));
        let to = if hit.miss { add(from, delta) } else { hit.loc };
        let b = e.aabb();
        let area = std::array::from_fn(|k| {
            if k < 3 { b[k] + delta[k].min(0.0) - 1.0 } else { b[k] + delta[k - 3].max(0.0) + 1.0 }
        });
        // `EntitySelector.CAN_BE_PICKED`.
        let in_the_way = self.entities_in(&area, |_| true).into_iter().any(|j| {
            j != i
                && !(self.is_living(j) && self.is_spectator(j))
                && self.pickable(j)
                && crate::inside::clip(&self.entities[j].aabb(), from, to).is_some()
        });
        (!hit.miss && !in_the_way).then_some((hit.pos, hit.dir, hit.border))
    }

    /// `BrushItem.onUseTick`, with `remaining` ticks left of the 200: every tenth tick, from the
    /// fifth, brushes the block looked at. Looking away ends it.
    pub(crate) fn brush_tick(&mut self, i: usize, remaining: i32) {
        let Some((pos, dir, _)) = self.brushed_block(i).filter(|_| remaining >= 0) else {
            self.mob_release_using_item(i);
            return;
        };
        if (200 - remaining + 1) % 10 != 5 {
            return;
        }
        let s = self.get(pos);
        if self.sheds_dust(s) {
            // RANDOM: `level.getRandom().nextInt(7, 12)` dust particles, then two `nextDouble`
            // each for their speed.
            for _ in 0..7 + self.random.next_int(5) {
                self.random.next_double();
                self.random.next_double();
            }
        }
        if !self.p.info(s).is_a("BrushableBlock") {
            return;
        }
        let hand = self.living(i).using.as_ref().map(|u| u.hand);
        let brush = hand.and_then(|h| self.living(i).item(h).cloned());
        if self.brush_block(pos, s, i, dir, brush.as_ref())
            && !self.is_creative(i)
            && let Some(hand) = hand
        {
            self.mob_hurt_equipment(i, hand, 1);
        }
    }

    /// Whether brushing a block makes dust: `shouldSpawnTerrainParticles`, and not
    /// `RenderShape.INVISIBLE`.
    fn sheds_dust(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        !(info.is_a("AirBlock")
            || matches!(
                info.id.trim_start_matches("minecraft:"),
                "barrier" | "light" | "structure_void" | "moving_piston" | "end_portal" | "end_gateway" | "bubble_column"
            )
            || self.p.kind(s) == crate::blocks::Kind::Liquid)
    }

    /// `BrushableBlockEntity.brush`: at most every 10 ticks, and done the tenth time, when it
    /// drops what it hides and turns to sand or gravel. Whether it was done.
    fn brush_block(&mut self, pos: Pos, s: StateId, user: usize, dir: Dir, brush: Option<&Stack>) -> bool {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return false };
        let now = self.ticks_run() as i64;
        let b = self.brushing.entry(uid).or_default();
        b.direction.get_or_insert(dir);
        b.resets_at = now + 40;
        if now < b.cooldown_ends_at {
            return false;
        }
        b.cooldown_ends_at = now + 10;
        let before = b.dusted();
        b.count += 1;
        let (count, after, direction) = (b.count, b.dusted(), b.direction.unwrap_or(Dir::Up));
        self.unpack_brushable(pos, user, brush);
        if count < 10 {
            self.schedule(pos, self.block(s), 2, crate::ticks::priority::NORMAL);
            if before != after {
                self.set_block(pos, self.p.data.with(s, "dusted", after), flag::ALL);
            }
            return false;
        }
        // `brushingCompleted`, with `dropContent`.
        self.brushing.remove(&uid);
        if let Some(mut st) = self.be_tag(pos, "item").and_then(|t| self.stack_from_nbt(&t)) {
            let p = pos.offset(direction);
            // `ItemEntity` is a quarter wide and high.
            let at = [p.x as f64 + 0.5 * 0.75 + 0.125, p.y as f64 + 0.5 + 0.125, p.z as f64 + 0.5 * 0.75 + 0.125];
            // RANDOM: `item.split(level.getRandom().nextInt(21) + 10)`.
            st.count = st.count.min(self.random.next_int(21) as u32 + 10);
            let k = self.spawn_item(at, st, 0);
            self.entities[k].vel = [0.0; 3];
        }
        let into = if self.p.info(s).id == "minecraft:suspicious_gravel" { "minecraft:gravel" } else { "minecraft:sand" };
        if let Some(b) = self.p.data.block_index(into) {
            self.set_block(pos, self.p.default_of(b), flag::ALL);
        }
        true
    }

    /// `unpackLootTable`: the first brush finds what the block's loot table hides.
    fn unpack_brushable(&mut self, pos: Pos, user: usize, brush: Option<&Stack>) {
        let Some(Nbt::String(id)) = self.be_tag(pos, "LootTable") else { return };
        let seed = match self.be_tag(pos, "LootTableSeed") {
            Some(Nbt::Long(n)) => n,
            Some(Nbt::Int(n)) => n as i64,
            _ => 0,
        };
        self.set_be_tag(pos, "LootTable", None);
        self.set_be_tag(pos, "LootTableSeed", None);
        let mut params = LootParams::origin(pos);
        params.this = Some(user);
        params.luck = self.living(user).attributes.value("minecraft:luck") as f32;
        params.tool = brush.cloned();
        let found = self.loot_table_seeded(&id, &params, seed).into_iter().next();
        let tag = found.filter(|s| s.count > 0).map(|s| crate::held::stack_to_nbt(&s));
        self.set_be_tag(pos, "item", tag);
        self.block_entity_changed(pos);
    }

    /// `BrushableBlockEntity.checkReset`, from the block's scheduled tick: 40 ticks after the
    /// last brush the dust settles again, two brushes' worth every 4 ticks.
    pub(crate) fn brushable_check_reset(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let Some(mut b) = self.brushing.get(&uid).copied() else { return };
        let now = self.ticks_run() as i64;
        if b.count != 0 && now >= b.resets_at {
            let before = b.dusted();
            b.count = (b.count - 2).max(0);
            b.resets_at = now + 4;
            if before != b.dusted() {
                let s = self.p.data.with(self.get(pos), "dusted", b.dusted());
                self.set_block(pos, s, flag::ALL);
            }
        }
        if b.count == 0 {
            self.brushing.remove(&uid);
        } else {
            self.brushing.insert(uid, b);
            self.schedule(pos, self.block(self.get(pos)), 2, crate::ticks::priority::NORMAL);
        }
    }
}
