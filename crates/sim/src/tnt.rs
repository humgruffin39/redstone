//! TNT: how the block is lit (`TntBlock.prime` by power, a dispenser's flint and steel, another
//! explosion's `wasExploded`) and dispensed, and the primed TNT entity, `PrimedTnt`, which falls,
//! burns down its fuse and explodes.

use crate::Sim;
use crate::entity::EntityKind;
use crate::explosion::{Calculator, Interaction};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;

/// `PrimedTnt.DEFAULT_FUSE_TIME`.
const FUSE: i32 = 80;

impl Sim {
    /// The game rule `tnt_explodes`.
    pub(crate) fn tnt_explodes(&self) -> bool {
        self.p.data.settings.game_rule("tnt_explodes") != Some("false")
    }

    /// `new PrimedTnt(level, x, y, z, owner)` and `addFreshEntity`: it is tossed a little in a
    /// direction drawn by chance, with the default fuse.
    pub(crate) fn spawn_tnt(&mut self, at: [f64; 3], owner: Option<Source>) -> usize {
        let uid = self.new_entity_id();
        // RANDOM: `level.getRandom().nextDouble() * (float) (Math.PI * 2)`, the direction of the toss.
        let rot = self.random.next_double() * (std::f64::consts::PI * 2.0) as f32 as f64;
        let vel = [-rot.sin() * 0.02, 0.2f32 as f64, -rot.cos() * 0.02];
        let kind = EntityKind::PrimedTnt { fuse: FUSE, power: 4.0, by_player: owner == Some(Source::Player) };
        let i = self.add_entity_as(uid, kind, at, vel);
        if let Some(Source::Entity(u)) = owner {
            self.entities[i].owner = Some(u);
        }
        let pos = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        self.chance(pos, "primed TNT is tossed in a direction drawn by chance");
        i
    }

    /// `TntBlock.prime`: TNT is lit by `by`, unless the game rule forbids it. The caller removes the block.
    pub(crate) fn prime_tnt(&mut self, pos: Pos, by: Option<Source>) -> bool {
        if !self.tnt_explodes() {
            return false;
        }
        self.spawn_tnt([pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5], by);
        self.game_event_at(GameEvent::PrimeFuse, pos, Context::source(by));
        true
    }

    /// `TntBlock.wasExploded`: TNT caught in an explosion is lit with a short fuse drawn by chance.
    pub(crate) fn tnt_was_exploded(&mut self, pos: Pos, owner: Option<Source>) {
        if !self.tnt_explodes() {
            return;
        }
        let i = self.spawn_tnt([pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5], owner);
        // RANDOM: `PrimedTnt.getRandomShortFuse(fuse, level.getRandom())`:
        // `random.nextInt(Math.max(1, fuse / 4)) + fuse / 8`.
        let fuse = self.random.next_int((FUSE / 4).max(1)) + FUSE / 8;
        if let EntityKind::PrimedTnt { fuse: f, .. } = &mut self.entities[i].kind {
            *f = fuse;
        }
        self.chance(pos, "TNT lit by an explosion has a fuse drawn by chance");
    }

    /// The TNT `OptionalDispenseItemBehavior`: primed TNT appears in front, unless the game rule
    /// forbids it. Returns what stays in the slot.
    pub(crate) fn dispense_tnt(&mut self, front: Pos, st: Stack) -> Option<Stack> {
        if !self.tnt_explodes() {
            return Some(st);
        }
        // `SulfurCubeBlockDispenseItemBehavior.dispenseBlock` first offers it to a sulfur cube in
        // front.
        let mut st = st;
        if self.dispense_into_sulfur_cube(front, &mut st) {
            return Some(st);
        }
        self.spawn_tnt([front.x as f64 + 0.5, front.y as f64, front.z as f64 + 0.5], None);
        self.game_event_at(GameEvent::EntityPlace, front, Context::default());
        Some(Stack { count: st.count - 1, ..st })
    }

    /// `PrimedTnt.tick`.
    pub(crate) fn tnt_tick(&mut self, i: usize) {
        self.handle_portal(i);
        if !self.entities[i].alive {
            // The game's entity left behind still finishes this tick, and explodes here too when
            // its fuse runs out.
            if matches!(self.entities[i].kind, EntityKind::PrimedTnt { fuse, .. } if fuse <= 1) {
                let at = self.entities[i].block_pos();
                self.note(at, "primed TNT that left through a portal also explodes here as it finishes its tick; not simulated");
            }
            return;
        }
        // `applyGravity`.
        self.entities[i].vel[1] -= self.entities[i].gravity();
        self.entity_move(i, self.entities[i].vel);
        self.apply_block_effects(i);
        if !self.entities[i].alive {
            return;
        }
        let drag = 0.98f32 as f64;
        for v in self.entities[i].vel.iter_mut() {
            *v *= drag;
        }
        if self.entities[i].on_ground {
            let v = &mut self.entities[i].vel;
            *v = [v[0] * 0.7, v[1] * -0.5, v[2] * 0.7];
        }
        let EntityKind::PrimedTnt { fuse, .. } = &mut self.entities[i].kind else { return };
        *fuse -= 1;
        let fuse = *fuse;
        if fuse <= 0 {
            self.entities[i].alive = false;
            self.tnt_explode(i);
        } else {
            self.fluid_interaction(i);
        }
    }

    /// `PrimedTnt.explode`: at its middle, a sixteenth of its height up.
    fn tnt_explode(&mut self, i: usize) {
        if !self.tnt_explodes() {
            return;
        }
        let EntityKind::PrimedTnt { power, .. } = self.entities[i].kind else { return };
        let [x, y, z] = self.entities[i].pos;
        // `getY(0.0625)`: the height is the entity type's float.
        let at = [x, y + self.entities[i].size().1 as f64 * 0.0625, z];
        let calc = self.entities[i].used_portal.then_some(Calculator::UsedPortal);
        self.explode(Some(i), None, calc, at, power, false, Interaction::Tnt);
    }

    /// Puts primed TNT where `/summon` would, with `fuse` ticks to go and the game's entity id
    /// `eid`.
    pub fn summon_tnt(&mut self, at: [f64; 3], vel: [f64; 3], fuse: i32, eid: u64) {
        let i = self.add_entity(EntityKind::PrimedTnt { fuse, power: 4.0, by_player: false }, at, vel);
        self.entities[i].uid = eid;
    }

    /// Starts `Level.random` as `new LegacyRandomSource(seed)`, for checks against the game's
    /// own classes.
    #[doc(hidden)]
    pub fn seed_level_random(&mut self, seed: i64) {
        self.random = crate::random::LegacyRandom::new(seed);
    }
}
