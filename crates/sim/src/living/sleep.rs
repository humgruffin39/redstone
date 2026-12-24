use crate::Sim;
use crate::entity::CollCtx;
use crate::level::flag;
use crate::mob::kinds::FoxExt;
use crate::mob::util::{cos, sin};
use rdk_core::{Dir, Pos};

/// The top of the bed's outline shape, as in `getSleepHeight`. For a straw bed it is that of the
/// foot.
const BED_SLEEP_HEIGHT: f64 = 0.5625;
const STRAW_BED_SLEEP_HEIGHT: f64 = 0.25;

impl Sim {
    pub fn is_sleeping(&self, i: usize) -> bool {
        // A fox sleeps without a bed.
        if self.is_mob(i)
            && let Some(fox) = self.mob_ext::<FoxExt>(i)
        {
            return fox.is_sleeping();
        }
        self.is_living(i) && self.living(i).sleeping.is_some()
    }

    pub(crate) fn is_bed(&self, pos: Pos) -> bool {
        self.p.info(self.get(pos)).is_a("AbstractBedBlock")
    }

    pub(crate) fn sleeping_bed_exists(&self, i: usize) -> bool {
        self.living(i).sleeping.is_some_and(|p| self.is_bed(p))
    }

    fn set_pos_to_bed(&mut self, i: usize, bed: Pos) {
        let straw = self.p.info(self.get(bed)).is_a("StrawBedBlock");
        let height = if straw { STRAW_BED_SLEEP_HEIGHT } else { BED_SLEEP_HEIGHT };
        let at = [bed.x as f64 + 0.5, bed.y as f64 + height + 0.125, bed.z as f64 + 0.5];
        self.set_entity_pos(i, at);
    }

    /// Runs when a sleeper's data is read again.
    pub(crate) fn settle_sleeper(&mut self, i: usize) {
        match self.living(i).sleeping.filter(|p| self.is_bed(*p)) {
            Some(bed) => self.set_pos_to_bed(i, bed),
            None => self.stop_sleeping(i),
        }
    }

    pub fn start_sleeping(&mut self, i: usize, bed: Pos) -> bool {
        if !self.is_bed(bed) {
            return false;
        }
        if self.entities[i].vehicle.is_some() {
            self.entity_stop_riding(i);
        }
        self.set_pos_to_bed(i, bed);
        let s = self.get(bed);
        let occupied = self.with_prop(s, "occupied", "true");
        self.set_block(bed, occupied, flag::ALL);
        self.living_mut(i).sleeping = Some(bed);
        self.reset_stat(i, "time_since_rest");
        self.entities[i].vel = [0.0; 3];
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.started_sleeping(self, i);
        }
        true
    }

    pub fn stop_sleeping(&mut self, i: usize) {
        if let Some(bed) = self.living(i).sleeping
            && self.has_chunk_at(bed)
            && self.is_bed(bed)
        {
            let s = self.get(bed);
            let facing = self.p.data.get(s, "facing").and_then(Dir::parse).unwrap_or(Dir::North);
            let free = self.with_prop(s, "occupied", "false");
            self.set_block(bed, free, flag::ALL);
            if self.p.info(s).is_a("StrawBedBlock") && self.bed_rule(s).destroy_on_leave {
                let air = self.air();
                self.set_block(bed, air, flag::ALL);
            }
            let y_rot = self.living(i).y_rot;
            let id = self.entity_type_id(i);
            let stand = self.find_stand_up_position(&id, bed, facing, y_rot).unwrap_or([
                bed.x as f64 + 0.5,
                bed.y as f64 + 1.0 + 0.1,
                bed.z as f64 + 0.5,
            ]);
            let yaw = look_at_yaw(stand, bed);
            self.set_entity_pos(i, stand);
            let l = self.living_mut(i);
            l.y_rot = yaw;
            l.x_rot = 0.0;
        }
        let at = self.entities[i].pos;
        self.living_mut(i).sleeping = None;
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.sleep_counter = 0;
            p.teleported = true;
        }
        self.set_entity_pos(i, at);
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.stopped_sleeping(self, i);
        }
    }

    pub(crate) fn anchor_stand_up_position(&self, pos: Pos) -> Option<[f64; 3]> {
        const AROUND: [(i32, i32); 8] = [(0, -1), (-1, 0), (0, 1), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)];
        let find = |check: bool| {
            [0, -1, 1]
                .iter()
                .flat_map(|&y| AROUND.iter().map(move |&(x, z)| Pos::new(x, y, z)))
                .chain([Pos::new(0, 1, 0)])
                .find_map(|d| self.find_safe_dismount_location("minecraft:player", pos + d, check))
        };
        find(true).or_else(|| find(false))
    }

    pub(crate) fn find_stand_up_position(&self, id: &str, pos: Pos, forward: Dir, yaw: f32) -> Option<[f64; 3]> {
        let right = forward.clockwise();
        let side = if is_facing_angle(right, yaw) { right.opposite() } else { right };
        let surround = bed_surround_offsets(forward, side);
        let above = bed_above_offsets(forward);
        if self.is_bed(pos.below()) {
            let below = pos.below();
            return self
                .stand_up_at_offset(id, pos, &surround, true)
                .or_else(|| self.stand_up_at_offset(id, below, &surround, true))
                .or_else(|| self.stand_up_at_offset(id, pos, &above, true))
                .or_else(|| self.stand_up_at_offset(id, pos, &surround, false))
                .or_else(|| self.stand_up_at_offset(id, below, &surround, false))
                .or_else(|| self.stand_up_at_offset(id, pos, &above, false));
        }
        let mut offsets = surround;
        offsets.extend(above);
        self.stand_up_at_offset(id, pos, &offsets, true).or_else(|| self.stand_up_at_offset(id, pos, &offsets, false))
    }

    fn stand_up_at_offset(
        &self,
        id: &str,
        pos: Pos,
        offsets: &[(i32, i32)],
        check_dangerous: bool,
    ) -> Option<[f64; 3]> {
        offsets.iter().find_map(|&(x, z)| {
            self.find_safe_dismount_location(id, Pos::new(pos.x + x, pos.y, pos.z + z), check_dangerous)
        })
    }

    /// For a type that is neither fire immune nor immune to any block.
    pub(crate) fn block_dangerous(&self, pos: Pos) -> bool {
        let s = self.get(pos);
        let info = self.p.info(s);
        crate::path::is_burning(self, s)
            || ["minecraft:wither_rose", "minecraft:sweet_berry_bush", "minecraft:cactus", "minecraft:powder_snow"]
                .contains(&info.id.as_str())
    }

    fn find_safe_dismount_location(&self, id: &str, pos: Pos, check_dangerous: bool) -> Option<[f64; 3]> {
        if check_dangerous && self.block_dangerous(pos) {
            return None;
        }
        let floor = Self::floor_height(&self.non_climbable_shape(pos), || self.non_climbable_shape(pos.below()));
        if !Self::floor_valid(floor) {
            return None;
        }
        if check_dangerous && floor <= 0.0 && self.block_dangerous(pos.below()) {
            return None;
        }
        let at = [pos.x as f64 + 0.5, pos.y as f64 + floor, pos.z as f64 + 0.5];
        let info = super::type_info(id)?;
        let r = (info.width / 2.0) as f64;
        let bb = [at[0] - r, at[1], at[2] - r, at[0] + r, at[1] + info.height as f64, at[2] + r];
        let ctx = CollCtx {
            bottom: f64::MAX,
            falling_block: false,
            fall_distance: 0.0,
            who: None,
            walks_on_snow: false,
            stands_on_lava: false,
            ignored: [None; 2],
        };
        if !self.colliders(&bb, &ctx).is_empty() {
            return None;
        }
        let invalid = |p: Pos| self.p.info(self.get(p)).has_tag("minecraft:invalid_spawn_inside");
        if id == "minecraft:player" && (invalid(pos) || invalid(pos.above())) {
            return None;
        }
        self.border.contains_box(&bb).then_some(at)
    }
}

pub(crate) fn look_at_yaw(at: [f64; 3], block: Pos) -> f32 {
    let d = [block.x as f64 + 0.5 - at[0], block.y as f64 - at[1], block.z as f64 + 0.5 - at[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let (dx, dz) = if len < 1.0e-5 { (0.0, 0.0) } else { (d[0] / len, d[2] / len) };
    crate::mob::util::wrap_degrees((crate::mob::util::atan2(dz, dx) * 180.0 / std::f64::consts::PI - 90.0) as f32)
}

fn is_facing_angle(d: Dir, yaw: f32) -> bool {
    let rad = yaw * (std::f32::consts::PI / 180.0);
    let dx = -sin(rad as f64);
    let dz = cos(rad as f64);
    let v = d.vec();
    v.x as f32 * dx + v.z as f32 * dz > 0.0
}

fn bed_surround_offsets(forward: Dir, side: Dir) -> Vec<(i32, i32)> {
    let (f, s) = (forward.vec(), side.vec());
    vec![
        (s.x, s.z),
        (s.x - f.x, s.z - f.z),
        (s.x - f.x * 2, s.z - f.z * 2),
        (-f.x * 2, -f.z * 2),
        (-s.x - f.x * 2, -s.z - f.z * 2),
        (-s.x - f.x, -s.z - f.z),
        (-s.x, -s.z),
        (-s.x + f.x, -s.z + f.z),
        (f.x, f.z),
        (s.x + f.x, s.z + f.z),
    ]
}

fn bed_above_offsets(forward: Dir) -> Vec<(i32, i32)> {
    let f = forward.vec();
    vec![(0, 0), (-f.x, -f.z)]
}
