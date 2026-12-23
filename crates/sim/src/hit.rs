//! What blocks do when a projectile hits them (`BlockBehaviour.onProjectileHit` and its
//! overrides), and buttons that arrows press (`ButtonBlock.checkPressed`).

use crate::Sim;
use crate::blocks::P;
use crate::entity::Aabb;
use crate::level::{UPDATE_LIMIT, flag};
use crate::projectile::BlockHit;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::data::StateId;
use rdk_core::{Axis, Pos};

impl Sim {
    /// `Projectile.onHitBlock`: `BlockState.onProjectileHit` of the block hit, for projectile `i`.
    pub(crate) fn projectile_hit_block(&mut self, i: usize, b: &BlockHit) {
        let pos = b.pos;
        let s = self.get(pos);
        let Some(class) = self.p.info(s).declarer("onProjectileHit").map(str::to_string) else { return };
        match class.as_str() {
            "TargetBlock" => self.target_hit(i, s, b),
            // `BellBlock.onHit`, with `requireHitFromCorrectSide`.
            "BellBlock" => {
                let owner = self.projectile_owner(i).filter(|&o| self.is_player(o));
                let by = owner.map(|o| Source::Entity(self.entities[o].uid));
                self.bell_hit(pos, s, b.dir, b.loc[1] - pos.y as f64, by);
            }
            "CampfireBlock" => {
                let lit = self.p.flag(s, P::Lit);
                if self.projectile_on_fire(i) && self.may_interact(i, pos) && !lit && !self.p.flag(s, P::Waterlogged) {
                    self.set_block(pos, self.p.with_flag(s, P::Lit, true), flag::ALL | flag::IMMEDIATE);
                }
            }
            "AbstractCandleBlock" => {
                // `canBeLit`: unlit, and for candles not under water.
                let wet = self.p.has(s, P::Waterlogged) && self.p.flag(s, P::Waterlogged);
                if self.projectile_on_fire(i) && !self.p.flag(s, P::Lit) && !wet {
                    // `setLit`.
                    self.set_block(pos, self.p.with_flag(s, P::Lit, true), flag::ALL | flag::IMMEDIATE);
                }
            }
            "AmethystBlock" | "AmethystClusterBlock" => {
                // RANDOM: 0.5F + level.getRandom().nextFloat() * 1.2F for the chime's pitch.
                self.random.next_float();
            }
            // `SpeleothemBlock`: a trident flying faster than 0.6 breaks a pointed dripstone.
            "SpeleothemBlock" => {
                let fast = crate::entity::len_sqr(self.entities[i].vel).sqrt() > 0.6;
                if self.may_interact(i, pos) && self.projectile_may_break(i, pos) && self.is_trident(i) && fast {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                }
            }
            "BigDripleafBlock" => self.set_tilt_and_schedule(s, pos, "full"),
            "DecoratedPotBlock" => {
                if self.may_interact(i, pos) && self.projectile_may_break(i, pos) {
                    let cracked = self.p.data.with(s, "cracked", "true");
                    self.set_block(pos, cracked, flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::INVISIBLE);
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                }
            }
            "ChorusFlowerBlock" => {
                if self.may_interact(i, pos) && self.projectile_may_break(i, pos) {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                }
            }
            "TntBlock" => {
                if self.projectile_on_fire(i) && self.may_interact(i, pos) && self.prime_tnt_by_projectile(i, pos) {
                    self.remove_block(pos, false);
                }
            }
            _ => self.note(pos, "a projectile hits a block whose answer to it is not simulated"),
        }
    }

    /// `TargetBlock.updateRedstoneOutput`: the nearer the middle of the face, the stronger, for 20
    /// ticks after an arrow and 8 after anything else.
    fn target_hit(&mut self, i: usize, s: StateId, b: &BlockHit) {
        if let Some(o) = self.projectile_owner(i).filter(|&o| self.is_living(o)) {
            self.award_custom(o, "target_hit", 1);
        }
        // `getRedstoneStrength`.
        let frac = |v: f64| v - v.floor();
        let dx = (frac(b.loc[0]) - 0.5).abs();
        let dy = (frac(b.loc[1]) - 0.5).abs();
        let dz = (frac(b.loc[2]) - 0.5).abs();
        let distance = match b.dir.axis() {
            Axis::Y => dx.max(dz),
            Axis::Z => dx.max(dy),
            Axis::X => dy.max(dz),
        };
        let strength = 1.max((15.0 * ((0.5 - distance) / 0.5).clamp(0.0, 1.0)).ceil() as i32);
        let duration = if self.is_arrow(i) { 20 } else { 8 };
        let block = self.block(s);
        if !self.ticks.has(b.pos, block) {
            // `setOutputPower`.
            self.set_block(b.pos, self.p.with_index(s, P::Power, strength as u32), flag::ALL);
            self.schedule(b.pos, block, duration, priority::NORMAL);
        }
    }

    /// `TntBlock.prime` when burning projectile `i` hits TNT, lit for its owner.
    pub(crate) fn prime_tnt_by_projectile(&mut self, i: usize, pos: Pos) -> bool {
        let owner = self.projectile_owner(i).filter(|&o| self.is_living(o)).map(|o| self.entities[o].uid);
        let adventure = self.projectile_owner(i).and_then(|o| self.player_state(o)).is_some_and(|p| p.game_mode() == "adventure");
        if adventure && !self.arrow_can_break(i, pos) {
            return false;
        }
        self.prime_tnt(pos, owner.map(crate::vibration::Source::Entity))
    }

    /// The bounds of a button's shape (`ButtonBlock.makeShapes`), in the world.
    fn button_box(&self, s: StateId, pos: Pos) -> Aabb {
        let thick = if self.p.flag(s, P::Powered) { 1.0 } else { 2.0 };
        let facing = self.p.data.get(s, "facing").unwrap_or("north");
        let along_x = matches!(facing, "north" | "south");
        // The long side runs across the facing: 5 to 11 one way, 6 to 10 the other.
        let (wide, narrow) = ([5.0, 11.0], [6.0, 10.0]);
        let b = match self.p.data.get(s, "face") {
            Some("floor") | Some("ceiling") => {
                let y = if self.p.data.get(s, "face") == Some("floor") { [0.0, thick] } else { [16.0 - thick, 16.0] };
                let (x, z) = if along_x { (wide, narrow) } else { (narrow, wide) };
                [x[0], y[0], z[0], x[1], y[1], z[1]]
            }
            _ => match facing {
                "north" => [5.0, 6.0, 16.0 - thick, 11.0, 10.0, 16.0],
                "south" => [5.0, 6.0, 0.0, 11.0, 10.0, thick],
                "east" => [0.0, 6.0, 5.0, thick, 10.0, 11.0],
                _ => [16.0 - thick, 6.0, 5.0, 16.0, 10.0, 11.0],
            },
        };
        let o = [pos.x as f64, pos.y as f64, pos.z as f64];
        [b[0] / 16.0 + o[0], b[1] / 16.0 + o[1], b[2] / 16.0 + o[2], b[3] / 16.0 + o[0], b[4] / 16.0 + o[1], b[5] / 16.0 + o[2]]
    }

    fn arrows_press(&self, s: StateId) -> bool {
        let t = self.p.info(s).fields.get("type");
        t.and_then(|t| t.get("canButtonBeActivatedByArrows")).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// `ButtonBlock.checkPressed`: pressed while an arrow is in it; run by its tick and by
    /// `entityInside`.
    pub(crate) fn button_check_pressed(&mut self, s: StateId, pos: Pos) {
        let pressed = self.arrows_press(s) && self.arrows_in(&self.button_box(s, pos));
        let was = self.p.flag(s, P::Powered);
        if pressed != was {
            self.set_block(pos, self.p.with_flag(s, P::Powered, pressed), flag::ALL);
            self.attached_notify(s, pos);
            // The arrow is the event's source, which only a shrieker would ask after.
            let event = if pressed { GameEvent::BlockActivate } else { GameEvent::BlockDeactivate };
            self.game_event_at(event, pos, Context::default());
        }
        if pressed {
            let ticks = self.p.info(s).field_i64("ticksToStayPressed").unwrap_or(20) as i32;
            self.schedule(pos, self.block(s), ticks, priority::NORMAL);
        }
    }

    /// `ButtonBlock.entityInside`, for any entity: only arrows press it.
    pub(crate) fn button_entity_inside(&mut self, s: StateId, pos: Pos) {
        if self.arrows_press(s) && !self.p.flag(s, P::Powered) {
            self.button_check_pressed(s, pos);
        }
    }
}
