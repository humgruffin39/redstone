//! `ConduitBlockEntity`: the frame it looks for every two seconds, the power it gives players in
//! water about it, and the hostile mob it hurts.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::EffectInstance;
use crate::trial_spawner::block_dist_sqr;
use rdk_core::Pos;

/// `BLOCK_REFRESH_RATE`.
const REFRESH: u64 = 40;
/// `MIN_ACTIVE_SIZE` and `MIN_KILL_SIZE`.
const ACTIVE_SIZE: usize = 16;
const KILL_SIZE: usize = 42;
/// `KILL_RANGE`.
const KILL_RANGE: f64 = 8.0;

/// `destroyTarget`, as it is saved.
const TARGET: &str = "Target";

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Conduit {
    active: bool,
    /// `nextAmbientSoundActivation`.
    next_ambient_sound: u64,
}

impl Sim {
    /// `ConduitBlockEntity.serverTick`.
    pub(crate) fn conduit_tick(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let mut c = self.conduits.get(&uid).copied().unwrap_or_default();
        let time = self.game_time();
        if time.is_multiple_of(REFRESH) {
            let size = self.conduit_frame(pos);
            c.active = size >= ACTIVE_SIZE;
            if c.active {
                self.conduit_apply(pos, size);
                self.conduit_attack(pos, size >= KILL_SIZE);
            }
        }
        if c.active && time > c.next_ambient_sound {
            // RANDOM: `Level.random` says when the next short ambient sound comes.
            c.next_ambient_sound = time + 60 + self.random.next_int(40) as u64;
        }
        self.conduits.insert(uid, c);
    }

    /// `updateShape`: how many blocks of the frame there are, or none unless water fills the
    /// three blocks each way about the conduit.
    fn conduit_frame(&self, pos: Pos) -> usize {
        let cube = |r: i32| {
            (-r..=r).flat_map(move |x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| (x, y, z))))
        };
        let at = |(x, y, z): (i32, i32, i32)| Pos::new(pos.x + x, pos.y + y, pos.z + z);
        if !cube(1).all(|d| self.water_at(at(d))) {
            return 0;
        }
        // The three rings: two blocks out in one axis and level with the conduit in another.
        let ring = |&(x, y, z): &(i32, i32, i32)| {
            let far = |a: i32| a.abs() == 2;
            x == 0 && (far(y) || far(z)) || y == 0 && (far(x) || far(z)) || z == 0 && (far(x) || far(y))
        };
        cube(2).filter(ring).filter(|&d| self.has_tag_of(self.get(at(d)), "minecraft:conduit_effect_block")).count()
    }

    /// `applyEffects`: sixteen blocks of range for each seven of the frame.
    fn conduit_apply(&mut self, pos: Pos, size: usize) {
        let range = (size / 7 * 16) as f64;
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        // `expandTowards(0.0, level.getHeight(), 0.0)`.
        let top = y + 1.0 + range + f64::from(self.dimension_type().height);
        let area = [x - range, y - range, z - range, x + 1.0 + range, top, z + 1.0 + range];
        for j in self.entities_in(&area, |e| matches!(&e.kind, EntityKind::Living(l) if l.player.is_some())) {
            // `getEntitiesOfClass` leaves out spectators.
            if !self.is_spectator(j)
                && block_dist_sqr(pos, self.entities[j].block_pos()) < range * range
                && self.is_in_water_or_rain(j)
            {
                let e = EffectInstance { ambient: true, ..EffectInstance::new("minecraft:conduit_power", 260, 0) };
                self.living_add_effect(j, e);
            }
        }
    }

    /// `updateAndAttackTarget`. A target that dies or goes too far leaves none until the next
    /// time.
    fn conduit_attack(&mut self, pos: Pos, hunting: bool) {
        let old = self.be_tag(pos, TARGET).filter(|_| hunting);
        let target = match &old {
            _ if !hunting => None,
            None => self.conduit_select(pos),
            Some(id) => self.entity_by_uuid(id).filter(|&u| {
                self.index_of(u).is_some_and(|j| {
                    self.is_living(j)
                        && self.is_alive(j)
                        && block_dist_sqr(pos, self.entities[j].block_pos()) < KILL_RANGE * KILL_RANGE
                })
            }),
        };
        let saved = target.map(|u| self.saved_uuid(u));
        if let Some(j) = target.and_then(|u| self.index_of(u)) {
            self.hurt(j, "minecraft:magic", 4.0);
        }
        self.set_be_tag(pos, TARGET, saved);
    }

    /// `selectNewTarget`: any of the hostile mobs in water or rain within reach.
    fn conduit_select(&mut self, pos: Pos) -> Option<u64> {
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        let r = KILL_RANGE;
        let area = [x - r, y - r, z - r, x + 1.0 + r, y + 1.0 + r, z + 1.0 + r];
        let mut found = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)));
        found.retain(|&j| crate::mob::kinds::is_enemy(self, j) && self.is_in_water_or_rain(j));
        if found.is_empty() {
            return None;
        }
        // RANDOM: `Util.getRandom(candidates, level.getRandom())`.
        let k = self.random.next_int(found.len() as i32) as usize;
        if found.len() > 1 {
            self.chance(pos, "which mob a conduit attacks is drawn by chance");
        }
        Some(self.entities[found[k]].uid)
    }

    /// Whether the conduit at `pos` was active when it last looked at its frame.
    pub fn conduit_active(&self, pos: Pos) -> bool {
        self.bes.get(pos).and_then(|b| self.conduits.get(&b.uid)).is_some_and(|c| c.active)
    }
}
