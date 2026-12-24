use super::{MobOptions, SpawnReason};
use crate::Sim;
use rdk_core::Pos;
use rdk_core::data::StateId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnStrategy {
    LegacyIronGolem,
    OnTopOfCollider,
    OnTopOfColliderNoLeaves,
}

#[derive(Clone, Copy, Debug)]
pub struct SpawnMob {
    pub type_id: &'static str,
    pub reason: SpawnReason,
    pub start: Pos,
    pub attempts: i32,
    pub range_xz: i32,
    pub range_y: i32,
    pub strategy: SpawnStrategy,
    pub check_collisions: bool,
}

impl SpawnMob {
    pub fn iron_golem(start: Pos) -> SpawnMob {
        SpawnMob {
            type_id: "minecraft:iron_golem",
            reason: SpawnReason::MobSummoned,
            start,
            attempts: 10,
            range_xz: 8,
            range_y: 6,
            strategy: SpawnStrategy::LegacyIronGolem,
            check_collisions: false,
        }
    }

    pub fn warden(start: Pos) -> SpawnMob {
        SpawnMob {
            type_id: "minecraft:warden",
            reason: SpawnReason::Triggered,
            start,
            attempts: 20,
            range_xz: 5,
            range_y: 6,
            strategy: SpawnStrategy::OnTopOfCollider,
            check_collisions: false,
        }
    }

    pub fn creaking(start: Pos) -> SpawnMob {
        SpawnMob {
            type_id: "minecraft:creaking",
            reason: SpawnReason::Spawner,
            start,
            attempts: 5,
            range_xz: 16,
            range_y: 8,
            strategy: SpawnStrategy::OnTopOfColliderNoLeaves,
            check_collisions: true,
        }
    }
}

impl Sim {
    pub(crate) fn try_spawn_mob(&mut self, m: &SpawnMob) -> Option<usize> {
        for _ in 0..m.attempts {
            let dx = self.random.next_int(2 * m.range_xz + 1) - m.range_xz;
            let dz = self.random.next_int(2 * m.range_xz + 1) - m.range_xz;
            let mut pos = Pos::new(m.start.x + dx, m.start.y + m.range_y, m.start.z + dz);
            if !self.border.contains_block(pos) {
                continue;
            }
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
            if m.check_collisions && !self.spawn_box_clear(m.type_id, pos) {
                continue;
            }
            // `EntityType.create` draws the yaw after the constructor and before `finalizeSpawn`.
            let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
            let opts = MobOptions { reason: None, ..Default::default() };
            let uid = self.summon_mob(m.type_id, at, &opts)?;
            let g = self.index_of(uid)?;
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
            // `PathfinderMob.checkSpawnRules`.
            let rules = !self.entity_is_class(g, "PathfinderMob") || {
                let p = self.entities[g].block_pos();
                self.mob_kind(g).walk_target_value(self, g, p) >= 0.0
            };
            if rules && self.check_spawn_obstruction(g) {
                // The sound of a creaking draws a pitch.
                let kind = self.mob_kind(g);
                kind.play_ambient_sound(self, g);
                return Some(g);
            }
            self.remove_entity(g);
        }
        None
    }

    fn can_spawn_on(&self, strategy: SpawnStrategy, s: StateId, pos: Pos, above: StateId, above_pos: Pos) -> bool {
        match strategy {
            SpawnStrategy::LegacyIronGolem => self.legacy_iron_golem_can_spawn_on(s, above),
            SpawnStrategy::OnTopOfCollider | SpawnStrategy::OnTopOfColliderNoLeaves => {
                let ctx = super::control::empty_ctx();
                self.collision_boxes(above, above_pos, &ctx).is_empty()
                    && !(strategy == SpawnStrategy::OnTopOfColliderNoLeaves
                        && self.p.info(s).has_tag("minecraft:leaves"))
                    && crate::path::top_face_full(&self.collision_boxes(s, pos, &ctx))
            }
        }
    }

    pub(crate) fn spawn_box_clear(&self, type_id: &str, pos: Pos) -> bool {
        let Some(t) = crate::living::type_info(type_id) else { return true };
        let (x, y, z) = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
        let scale = crate::spawner::spawn_dimensions_scale(type_id);
        let w = (scale * t.width / 2.0) as f64;
        let b = [x - w, y, z - w, x + w, y + (scale * t.height) as f64, z + w];
        self.no_collision(&b, &super::control::empty_ctx())
    }

    fn check_spawn_obstruction(&self, g: usize) -> bool {
        match self.living(g).id.as_str() {
            "minecraft:iron_golem" => self.iron_golem_spawn_unobstructed(g),
            // `Warden.checkSpawnObstruction` tests the standing box, not the box of an emerging
            // warden.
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
