//! `SpawnUtil.trySpawnMob`: a mob summoned onto a fitting block near a place, as villagers
//! summon an iron golem and a shrieker a warden.

use super::{MobOptions, SpawnReason};
use crate::Sim;
use rdk_core::Pos;
use rdk_core::data::StateId;

/// `SpawnUtil.Strategy`: what the mob may stand on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnStrategy {
    /// `LEGACY_IRON_GOLEM`.
    LegacyIronGolem,
    /// `ON_TOP_OF_COLLIDER`: a full top face with nothing solid above.
    OnTopOfCollider,
}

/// The arguments of `trySpawnMob`; `checkCollisions` is false for every caller copied.
#[derive(Clone, Copy, Debug)]
pub struct SpawnMob {
    pub type_id: &'static str,
    pub reason: SpawnReason,
    pub start: Pos,
    pub attempts: i32,
    pub range_xz: i32,
    pub range_y: i32,
    pub strategy: SpawnStrategy,
}

impl SpawnMob {
    /// Villagers' `trySpawnMob(IRON_GOLEM, MOB_SUMMONED, level, start, 10, 8, 6,
    /// LEGACY_IRON_GOLEM, false)`.
    pub fn iron_golem(start: Pos) -> SpawnMob {
        SpawnMob {
            type_id: "minecraft:iron_golem",
            reason: SpawnReason::MobSummoned,
            start,
            attempts: 10,
            range_xz: 8,
            range_y: 6,
            strategy: SpawnStrategy::LegacyIronGolem,
        }
    }

    /// A shrieker's `trySpawnMob(WARDEN, TRIGGERED, level, pos, 20, 5, 6, ON_TOP_OF_COLLIDER,
    /// false)`.
    pub fn warden(start: Pos) -> SpawnMob {
        SpawnMob {
            type_id: "minecraft:warden",
            reason: SpawnReason::Triggered,
            start,
            attempts: 20,
            range_xz: 5,
            range_y: 6,
            strategy: SpawnStrategy::OnTopOfCollider,
        }
    }
}

impl Sim {
    /// `SpawnUtil.trySpawnMob`: up to `attempts` places drawn about `start`, each searched
    /// downward for a block to stand on; the first mob that passes its spawn rules and is not
    /// obstructed stays. The world border is not modelled.
    pub(crate) fn try_spawn_mob(&mut self, m: &SpawnMob) -> Option<usize> {
        for _ in 0..m.attempts {
            // RANDOM: `Mth.randomBetweenInclusive(random, -rangeXZ, rangeXZ)` twice (dx, then
            // dz) on `level.getRandom()`.
            let dx = self.random.next_int(2 * m.range_xz + 1) - m.range_xz;
            let dz = self.random.next_int(2 * m.range_xz + 1) - m.range_xz;
            let mut pos = Pos::new(m.start.x + dx, m.start.y + m.range_y, m.start.z + dz);
            // `moveToPossibleSpawnPosition`.
            let mut above = self.get(pos);
            let mut found = false;
            for _ in -m.range_y..=m.range_y {
                pos = pos.below();
                let cur = self.get(pos);
                if self.can_spawn_on(m.strategy, cur, pos, above, pos.above()) {
                    pos = pos.above();
                    found = true;
                    break;
                }
                above = cur;
            }
            if !found {
                continue;
            }
            // `EntityType.create(level, null, pos, reason, false, false)`: the constructor,
            // `snapTo` with a yaw from the level's generator, then `finalizeSpawn`.
            let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
            let opts = MobOptions { reason: None, ..Default::default() };
            let uid = self.summon_mob(m.type_id, at, &opts)?;
            let g = self.index_of(uid)?;
            // RANDOM: `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
            let yaw = crate::minecart::wrap_degrees(self.random.next_float() * 360.0);
            {
                let l = self.living_mut(g);
                l.y_rot = yaw;
                l.y_rot_o = yaw;
                l.y_head_rot = yaw;
                l.y_body_rot = yaw;
            }
            let kind = self.mob_kind(g);
            kind.finalize_spawn(self, g, m.reason);
            // `checkSpawnRules`: a path finding mob's walk target value where it stands is not
            // below zero.
            let rules = !self.entity_is_class(g, "PathfinderMob") || {
                let p = self.entities[g].block_pos();
                self.mob_kind(g).walk_target_value(self, g, p) >= 0.0
            };
            if rules && self.check_spawn_obstruction(g) {
                // `playAmbientSound`: an iron golem has none, nor a warden emerging, so nothing
                // is drawn.
                return Some(g);
            }
            self.remove_entity(g);
        }
        None
    }

    /// `Strategy.canSpawnOn`.
    fn can_spawn_on(&self, strategy: SpawnStrategy, s: StateId, pos: Pos, above: StateId, above_pos: Pos) -> bool {
        match strategy {
            SpawnStrategy::LegacyIronGolem => self.legacy_iron_golem_can_spawn_on(s, above),
            SpawnStrategy::OnTopOfCollider => {
                let ctx = super::control::empty_ctx();
                self.collision_boxes(above, above_pos, &ctx).is_empty()
                    && crate::path::top_face_full(&self.collision_boxes(s, pos, &ctx))
            }
        }
    }

    /// `checkSpawnObstruction` of the types summoned this way.
    fn check_spawn_obstruction(&self, g: usize) -> bool {
        match self.living(g).id.as_str() {
            "minecraft:iron_golem" => self.iron_golem_spawn_unobstructed(g),
            // `Warden.checkSpawnObstruction`: `Mob`'s, and no collision for its standing box.
            "minecraft:warden" => {
                let p = self.entities[g].pos;
                let (w, h) = ((0.9f32 / 2.0) as f64, 2.9f32 as f64);
                let full = [p[0] - w, p[1], p[2] - w, p[0] + w, p[1] + h, p[2] + w];
                !self.contains_any_liquid(&self.entities[g].aabb())
                    && self.entity_unobstructed(g)
                    && self.no_collision(&full, &self.coll_ctx(g))
            }
            _ => !self.contains_any_liquid(&self.entities[g].aabb()) && self.entity_unobstructed(g),
        }
    }
}
