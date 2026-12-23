//! `Bee` and the bee side of `BeehiveBlockEntity`: bees find a hive, fly out to pollinate
//! flowers, grow crops on the way back, and go into the hive (its block entity's occupants) to
//! make honey; an angry bee stings once and dies of it later.

use crate::Sim;
use crate::goal_basics;
use crate::level::flag;
use crate::living::{DamageSource, LivingOptions, Slot};
use crate::mob::control::{LookKind, MoveKind};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, HurtByTargetGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    ResetUniversalAngerTargetGoal, TemptGoal, item_in_tag,
};
use crate::mob::goals::view_vector_old;
use crate::mob::sensing::{EntityFilter, inflate};
use crate::mob::util::{adjusted_tick_delay, manhattan_ordered};
use crate::mob::{MobExt, MobKind, MobOptions};
use crate::path::{NavKind, Path, PathType, closer_to_center_than};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::nbt::{IntArray, Nbt};
use rdk_core::{Dir, Pos};
use std::any::Any;
use std::collections::HashMap;

type NbtMap = HashMap<String, Nbt>;

const ROLL: u8 = 2;
const HAS_STUNG: u8 = 4;
const HAS_NECTAR: u8 = 8;

/// `BeehiveBlockEntity.MAX_OCCUPANTS`.
const MAX_OCCUPANTS: usize = 3;

/// What a bee keeps of its own.
#[derive(Clone, Debug, Default)]
pub struct BeeExt {
    /// `DATA_FLAGS_ID`: rolling 2, has stung 4, has nectar 8.
    pub flags: u8,
    pub roll_amount: f32,
    pub time_since_sting: i32,
    /// `ticksWithoutNectarSinceExitingHive`.
    pub ticks_without_nectar: i32,
    /// `stayOutOfHiveCountdown`.
    pub stay_out_of_hive: i32,
    /// `numCropsGrownSincePollination`.
    pub crops_grown: i32,
    /// `remainingCooldownBeforeLocatingNewHive` and `...NewFlower`.
    pub hive_cooldown: i32,
    pub flower_cooldown: i32,
    pub saved_flower: Option<Pos>,
    pub hive_pos: Option<Pos>,
    pub under_water_ticks: i32,
    /// `beePollinateGoal.pollinating`, which the navigation and the look control read.
    pub pollinating: bool,
    /// `goToHiveGoal.blacklistedTargets`, which `BeeLocateHiveGoal` reads.
    pub blacklisted_hives: Vec<Pos>,
}

impl BeeExt {
    pub fn has_nectar(&self) -> bool {
        self.flags & HAS_NECTAR != 0
    }
    pub fn has_stung(&self) -> bool {
        self.flags & HAS_STUNG != 0
    }
    pub fn is_rolling(&self) -> bool {
        self.flags & ROLL != 0
    }
}

impl MobExt for BeeExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &BeeExt {
    sim.mob_ext::<BeeExt>(i).expect("a bee")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut BeeExt {
    sim.mob_ext_mut::<BeeExt>(i).expect("a bee")
}

/// The bee state of mob `uid`.
pub fn bee_ext(sim: &Sim, uid: u64) -> Option<&BeeExt> {
    sim.index_of(uid).filter(|&i| sim.is_mob(i)).and_then(|i| sim.mob_ext::<BeeExt>(i))
}

fn is_bee(sim: &Sim, i: usize) -> bool {
    sim.is_mob(i) && sim.mob_ext::<BeeExt>(i).is_some()
}

fn set_flag(sim: &mut Sim, i: usize, f: u8, v: bool) {
    let e = ext_mut(sim, i);
    if v {
        e.flags |= f;
    } else {
        e.flags &= !f;
    }
}

/// `Vec3i.closerThan(other, distance)`: integer squared distance under `distance` squared.
fn pos_closer_than(a: Pos, b: Pos, distance: i32) -> bool {
    let (dx, dy, dz) = ((a.x - b.x) as i64, (a.y - b.y) as i64, (a.z - b.z) as i64);
    dx * dx + dy * dy + dz * dz < (distance as i64) * (distance as i64)
}

fn pos_dist_sqr(a: Pos, b: Pos) -> i64 {
    let (dx, dy, dz) = ((a.x - b.x) as i64, (a.y - b.y) as i64, (a.z - b.z) as i64);
    dx * dx + dy * dy + dz * dz
}

fn pos_nbt(p: Pos) -> Nbt {
    Nbt::IntArray(IntArray::new(vec![p.x, p.y, p.z]))
}

pub(crate) fn nbt_pos(n: Option<&Nbt>) -> Option<Pos> {
    match n {
        Some(Nbt::IntArray(a)) if a.len() == 3 => Some(Pos::new(a[0], a[1], a[2])),
        _ => None,
    }
}

fn nbt_int(m: &NbtMap, k: &str) -> Option<i64> {
    match m.get(k)? {
        Nbt::Byte(n) => Some(*n as i64),
        Nbt::Short(n) => Some(*n as i64),
        Nbt::Int(n) => Some(*n as i64),
        Nbt::Long(n) => Some(*n),
        _ => None,
    }
}

/// `Bee.attractsBees`: a block of `bee_attractive` not waterlogged, and only a sunflower's top.
pub(crate) fn attracts_bees(sim: &Sim, pos: Pos) -> bool {
    let s = sim.get(pos);
    if !sim.p.info(s).has_tag("minecraft:bee_attractive") {
        return false;
    }
    if sim.p.data.get(s, "waterlogged") == Some("true") {
        return false;
    }
    sim.p.info(s).id != "minecraft:sunflower" || sim.p.data.get(s, "half") == Some("upper")
}

/// Why `BeehiveBlockEntity.releaseOccupant` lets a bee out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BeeRelease {
    HoneyDelivered,
    BeeReleased,
    Emergency,
}

// The hive's side.
impl Sim {
    /// A beehive or bee nest block entity at `pos` (`BlockEntityTypes.BEEHIVE`).
    pub(crate) fn beehive_at(&self, pos: Pos) -> bool {
        self.bes.get(pos).is_some() && self.p.info(self.get(pos)).is_a("BeehiveBlock")
    }

    /// `BeehiveBlockEntity.isFireNearby`: a `FireBlock` in the 3 by 3 by 3 around the hive.
    pub(crate) fn fire_near_beehive(&self, pos: Pos) -> bool {
        (-1..=1).any(|dx| {
            (-1..=1).any(|dy| (-1..=1).any(|dz| self.p.info(self.get(Pos::new(pos.x + dx, pos.y + dy, pos.z + dz))).is_a("FireBlock")))
        })
    }

    /// The occupants stored in the hive at `pos`.
    fn beehive_bees(&self, pos: Pos) -> Vec<Nbt> {
        match self.be_tag(pos, "bees") {
            Some(Nbt::List(l)) => l,
            _ => Vec::new(),
        }
    }

    /// `BeehiveBlockEntity.isFull`.
    pub(crate) fn beehive_is_full(&self, pos: Pos) -> bool {
        self.beehive_bees(pos).len() == MAX_OCCUPANTS
    }

    /// `BeehiveBlockEntity.isFireNearby`: fire in the 3 by 3 by 3 around it.
    pub(crate) fn beehive_fire_nearby(&self, pos: Pos) -> bool {
        (-1..=1).any(|x| {
            (-1..=1).any(|y| {
                (-1..=1).any(|z| self.p.info(self.get(Pos::new(pos.x + x, pos.y + y, pos.z + z))).is_a("FireBlock"))
            })
        })
    }

    /// `BeehiveBlockEntity.addOccupant`: the bee's saved data becomes an occupant (out after
    /// 2400 ticks with nectar, else 600), the hive may take its flower, and the bee is gone.
    pub(crate) fn beehive_add_occupant(&mut self, pos: Pos, i: usize) {
        let mut bees = self.beehive_bees(pos);
        if bees.len() >= MAX_OCCUPANTS {
            return;
        }
        self.entity_stop_riding(i);
        self.eject_passengers(i);
        self.drop_leash(i);
        let data = self.bee_save(i);
        let nectar = ext(self, i).has_nectar();
        let mut occ = NbtMap::new();
        occ.insert("entity_data".to_string(), Nbt::Compound(data));
        occ.insert("ticks_in_hive".to_string(), Nbt::Int(0));
        occ.insert("min_ticks_in_hive".to_string(), Nbt::Int(if nectar { 2400 } else { 600 }));
        bees.push(Nbt::Compound(occ));
        self.set_be_tag(pos, "bees", Some(Nbt::List(bees)));
        if let Some(flower) = ext(self, i).saved_flower {
            let hive_has = self.be_tag(pos, "flower_pos").is_some();
            // RANDOM: `this.level.getRandom().nextBoolean()`, whether the hive takes this bee's
            // flower over the one it knows.
            if !hive_has || self.random.next_bool() {
                self.set_be_tag(pos, "flower_pos", Some(pos_nbt(flower)));
            }
        }
        let uid = self.entities[i].uid;
        let state = self.get(pos);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(Some(Source::Entity(uid)), Some(state)));
        self.remove_entity(i);
        self.block_entity_super_changed(pos);
    }

    /// `Entity.save` of a bee less `BeehiveBlockEntity.IGNORED_BEE_TAGS`: what the simulator
    /// keeps of it. Effects, names and the like are not saved.
    fn bee_save(&self, i: usize) -> NbtMap {
        let e = ext(self, i);
        let m = self.mob(i);
        let mut d = NbtMap::new();
        d.insert("id".to_string(), Nbt::String("minecraft:bee".to_string()));
        d.insert("Health".to_string(), rdk_core::nbt::float(self.living(i).health));
        d.insert("Age".to_string(), Nbt::Int(m.age));
        d.insert("InLove".to_string(), Nbt::Int(m.in_love));
        d.insert("HasNectar".to_string(), Nbt::Byte(e.has_nectar() as i8));
        d.insert("HasStung".to_string(), Nbt::Byte(e.has_stung() as i8));
        if let Some(f) = e.saved_flower {
            d.insert("flower_pos".to_string(), pos_nbt(f));
        }
        if m.anger_end_time > 0 {
            d.insert("anger_end_time".to_string(), Nbt::Long(m.anger_end_time));
        }
        d
    }

    /// `BeehiveBlockEntity.releaseOccupant` for the occupant `bee` of the hive at `pos` as
    /// `state`, with the hive's `flower`. Returns whether it left, and the bee that came out.
    pub(crate) fn beehive_release_occupant(
        &mut self,
        pos: Pos,
        state: rdk_core::data::StateId,
        bee: &NbtMap,
        status: BeeRelease,
        flower: Option<Pos>,
    ) -> (bool, Option<usize>) {
        if self.bees_stay_in_hive(pos) && status != BeeRelease::Emergency {
            return (false, None);
        }
        let facing = self.p.dir(state, crate::blocks::P::Facing);
        let front = pos.offset(facing);
        let ctx = crate::projectile::empty_ctx();
        let blocked = !self.collision_boxes(self.get(front), front, &ctx).is_empty();
        if blocked && status != BeeRelease::Emergency {
            return (false, None);
        }
        let data = match bee.get("entity_data") {
            Some(Nbt::Compound(m)) => m.clone(),
            _ => NbtMap::new(),
        };
        if !matches!(data.get("id"), Some(Nbt::String(id)) if id == "minecraft:bee") {
            // `createEntity` gives nothing for a type not in `beehive_inhabitors`.
            self.note(pos, "something other than a bee is in the hive; it is not let out");
            return (false, None);
        }
        let ticks_in_hive = nbt_int(bee, "ticks_in_hive").unwrap_or(0) as i32;
        // `createEntity`: the bee loads (its constructor draws), without gravity, knowing the hive.
        // `delta` places it in front of the hive, or inside it when the front is blocked.
        let (w, h) = (0.7f32, 0.6f32);
        let delta = if blocked { 0.0 } else { 0.55 + (w / 2.0) as f64 };
        let (sx, sz) = (facing_step(facing).0 as f64, facing_step(facing).1 as f64);
        let at = [
            pos.x as f64 + 0.5 + delta * sx,
            pos.y as f64 + 0.5 - (h / 2.0) as f64,
            pos.z as f64 + 0.5 + delta * sz,
        ];
        let health = match data.get("Health") {
            Some(Nbt::Float(h)) => Some(*h),
            _ => None,
        };
        let living = LivingOptions { y_rot: Some(0.0), health, no_gravity: true, ..Default::default() };
        let opts = MobOptions { reason: None, living, ..Default::default() };
        let Some(uid) = self.summon_mob("minecraft:bee", at, &opts) else { return (false, None) };
        let Some(b) = self.index_of(uid) else { return (false, None) };
        self.bee_load(b, &data);
        ext_mut(self, b).hive_pos = Some(pos);
        // `setBeeReleaseData`: its age and love go on by the time spent inside.
        let m = self.mob_mut(b);
        if !m.age_locked {
            if m.age < 0 {
                m.age = (m.age + ticks_in_hive).min(0);
            } else if m.age > 0 {
                m.age = (m.age - ticks_in_hive).max(0);
            }
        }
        m.in_love = (m.in_love - ticks_in_hive).max(0);
        // RANDOM: `random.nextFloat() < 0.9F`, whether the bee takes the hive's flower.
        if let Some(f) = flower
            && ext(self, b).saved_flower.is_none()
            && self.random.next_float() < 0.9
        {
            ext_mut(self, b).saved_flower = Some(f);
        }
        if status == BeeRelease::HoneyDelivered {
            // `dropOffNectar`.
            set_flag(self, b, HAS_NECTAR, false);
            ext_mut(self, b).crops_grown = 0;
            if let Some(honey) = self.p.data.get(state, "honey_level").and_then(|h| h.parse::<i32>().ok())
                && honey < 5
            {
                // RANDOM: `random.nextInt(100) == 0`, a second level of honey.
                let mut more = if self.random.next_int(100) == 0 { 2 } else { 1 };
                if honey + more > 5 {
                    more -= 1;
                }
                self.chance(pos, "how much honey a bee brings is drawn by chance");
                let filled = self.p.data.with(state, "honey_level", &(honey + more).to_string());
                self.set_block(pos, filled, flag::ALL);
            }
        }
        let now = self.get(pos);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(Some(Source::Entity(uid)), Some(now)));
        (true, Some(b))
    }

    /// The bee's `readAdditionalSaveData` and `AgeableMob`'s, from what [`Sim::bee_save`] kept.
    fn bee_load(&mut self, b: usize, data: &NbtMap) {
        let nectar = nbt_int(data, "HasNectar").unwrap_or(0) != 0;
        let stung = nbt_int(data, "HasStung").unwrap_or(0) != 0;
        let flower = nbt_pos(data.get("flower_pos"));
        let e = ext_mut(self, b);
        e.flags = 0;
        if nectar {
            e.flags |= HAS_NECTAR;
        }
        if stung {
            e.flags |= HAS_STUNG;
        }
        e.saved_flower = flower;
        let m = self.mob_mut(b);
        if let Some(a) = nbt_int(data, "Age") {
            m.age = a as i32;
        }
        if let Some(l) = nbt_int(data, "InLove") {
            m.in_love = l as i32;
        }
        if let Some(t) = nbt_int(data, "anger_end_time") {
            m.anger_end_time = t;
        }
    }

    /// `BeehiveBlockEntity.releaseAllOccupants` from `bees`, the occupants of the hive at `pos`
    /// as `state`. Returns the ones left inside and the bees that came out.
    pub(crate) fn beehive_release_list(
        &mut self,
        pos: Pos,
        state: rdk_core::data::StateId,
        bees: Vec<Nbt>,
        flower: Option<Pos>,
        status: BeeRelease,
    ) -> (Vec<Nbt>, Vec<usize>) {
        let mut kept = Vec::new();
        let mut spawned = Vec::new();
        for bee in bees {
            let Nbt::Compound(m) = &bee else {
                kept.push(bee);
                continue;
            };
            let (left, b) = self.beehive_release_occupant(pos, state, m, status, flower);
            if let Some(b) = b {
                spawned.push(self.entities[b].uid);
            }
            if !left {
                kept.push(bee);
            }
        }
        let spawned = spawned.into_iter().filter_map(|u| self.index_of(u)).collect();
        (kept, spawned)
    }

    /// `BeehiveBlockEntity.emptyAllLivingFromHive(player, state, status)` for the hive at `pos`:
    /// the bees come out, and those within 4 of the player go for it unless smoke calms them.
    pub(crate) fn beehive_empty(&mut self, pos: Pos, state: rdk_core::data::StateId, player: Option<usize>, status: BeeRelease) {
        if !self.beehive_at(pos) {
            return;
        }
        let bees = self.beehive_bees(pos);
        if bees.is_empty() {
            return;
        }
        let flower = nbt_pos(self.be_tag(pos, "flower_pos").as_ref());
        let (kept, spawned) = self.beehive_release_list(pos, state, bees, flower, status);
        self.set_be_tag(pos, "bees", Some(Nbt::List(kept)));
        if !spawned.is_empty() {
            self.block_entity_super_changed(pos);
        }
        self.beehive_released_near(pos, &spawned, player);
    }

    /// The end of `emptyAllLivingFromHive`: bees within 4 of the player target it, or, under
    /// smoke, stay out of the hive for 400 ticks.
    pub(crate) fn beehive_released_near(&mut self, pos: Pos, spawned: &[usize], player: Option<usize>) {
        let Some(p) = player else { return };
        let uids: Vec<u64> = spawned.iter().map(|&b| self.entities[b].uid).collect();
        for u in uids {
            let Some(b) = self.index_of(u) else { continue };
            if crate::mob::util::dist_sqr(self.entities[p].pos, self.entities[b].pos) <= 16.0 {
                if !self.smokey_pos(pos) {
                    self.mob_set_target(b, Some(p));
                } else {
                    ext_mut(self, b).stay_out_of_hive = 400;
                }
            }
        }
    }

    /// `BeehiveBlock.angerNearbyBees`: bees within 8 (6 up and down) with no target go for a
    /// player there, drawn from the level's generator.
    pub(crate) fn beehive_anger_nearby_bees(&mut self, pos: Pos) {
        let b = [pos.x as f64, pos.y as f64, pos.z as f64, pos.x as f64 + 1.0, pos.y as f64 + 1.0, pos.z as f64 + 1.0];
        let area = inflate(&b, 8.0, 6.0, 8.0);
        let bees: Vec<u64> =
            self.entities_in(&area, |_| true).into_iter().filter(|&j| is_bee(self, j)).map(|j| self.entities[j].uid).collect();
        if bees.is_empty() {
            return;
        }
        let players: Vec<u64> =
            self.entities_in(&area, |_| true).into_iter().filter(|&j| self.is_player(j)).map(|j| self.entities[j].uid).collect();
        if players.is_empty() {
            return;
        }
        for u in bees {
            let Some(b) = self.index_of(u) else { continue };
            if self.mob_target(b).is_none() {
                // RANDOM: `Util.getRandom(playersToBeAngryAt, level.getRandom())`.
                let k = self.random.next_int(players.len() as i32) as usize;
                let t = self.index_of(players[k]);
                self.mob_set_target(b, t);
            }
        }
    }
}

/// `Direction.getStepX` and `getStepZ`.
fn facing_step(d: Dir) -> (i32, i32) {
    match d {
        Dir::East => (1, 0),
        Dir::West => (-1, 0),
        Dir::South => (0, 1),
        Dir::North => (0, -1),
        _ => (0, 0),
    }
}

// The bee's side.
impl Sim {
    /// `getBeehiveBlockEntity`: the hive it knows, when within 48 and still a hive.
    fn bee_hive(&self, i: usize) -> Option<Pos> {
        let h = ext(self, i).hive_pos?;
        (!self.bee_too_far(i, h) && self.beehive_at(h)).then_some(h)
    }

    fn bee_closer_than(&self, i: usize, p: Pos, d: i32) -> bool {
        pos_closer_than(p, self.entities[i].block_pos(), d)
    }

    /// `isTooFarAway`: 48 or more away.
    fn bee_too_far(&self, i: usize, p: Pos) -> bool {
        !self.bee_closer_than(i, p, 48)
    }

    /// `dropHive`.
    fn bee_drop_hive(&mut self, i: usize) {
        let e = ext_mut(self, i);
        e.hive_pos = None;
        e.hive_cooldown = 200;
    }

    /// `dropFlower`.
    fn bee_drop_flower(&mut self, i: usize) {
        ext_mut(self, i).saved_flower = None;
        // RANDOM: `Mth.nextInt(this.random, 20, 60)`.
        let c = self.entities[i].random.next_int_between(20, 60);
        ext_mut(self, i).flower_cooldown = c;
    }

    /// `setHasNectar`.
    fn bee_set_nectar(&mut self, i: usize, v: bool) {
        if v {
            ext_mut(self, i).ticks_without_nectar = 0;
        }
        set_flag(self, i, HAS_NECTAR, v);
    }

    /// `wantsToEnterHive`.
    fn bee_wants_to_enter_hive(&self, i: usize) -> bool {
        let e = ext(self, i);
        if e.stay_out_of_hive > 0 || e.pollinating || e.has_stung() || self.mob_target(i).is_some() {
            return false;
        }
        let pos = self.entities[i].block_pos();
        let wants = e.has_nectar() || e.ticks_without_nectar > 3600 || self.bees_stay_in_hive(pos);
        wants && !self.bee_hive(i).is_some_and(|h| self.beehive_fire_nearby(h))
    }

    /// `pathfindRandomlyTowards`: part of the way, by `AirRandomPos.getPosTowards`.
    fn bee_pathfind_randomly_towards(&mut self, i: usize, target: Pos) {
        let tv = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
        let bp = self.entities[i].block_pos();
        let y_delta = tv[1] as i32 - bp.y;
        let y_adjust = if y_delta > 2 {
            4
        } else if y_delta < -2 {
            -4
        } else {
            0
        };
        let (mut xz, mut y) = (6, 8);
        let dist = (bp.x - target.x).abs() + (bp.y - target.y).abs() + (bp.z - target.z).abs();
        if dist < 15 {
            xz = dist / 2;
            y = dist / 2;
        }
        let radians = std::f32::consts::PI as f64 / 10.0;
        let radians = radians as f32 as f64;
        let next = self.with_nav(i, |s, nav, pm, r| {
            crate::path::air_pos_towards(s, pm, nav, r, xz, y, y_adjust, tv, radians, &mut |p| {
                s.walk_target_value(i, p) as f64
            })
        });
        if let Some(at) = next {
            if let Some(n) = self.mob_mut(i).nav.as_mut() {
                n.set_max_visited_nodes_multiplier(0.5);
            }
            self.mob_move_to(i, at, 1.0);
        }
    }

    /// `doHurtTarget`: a sting, poison on normal (10 seconds) and hard (18), and the bee calms.
    fn bee_sting(&mut self, i: usize, t: usize) -> bool {
        let uid = self.entities[i].uid;
        let src = DamageSource { kind: "minecraft:sting", direct: Some(uid), causing: Some(uid), at: None };
        let dmg = self.living(i).attributes.value("minecraft:attack_damage") as i32 as f32;
        let hurt = if self.is_living(t) { self.living_hurt(t, &src, dmg) } else { self.hurt_with(t, &src, dmg) };
        if hurt {
            self.ench_post_attack_effects(t, &src);
            if self.index_of(self.entities[t].uid).is_some() && self.is_living(t) {
                self.living_mut(t).stingers += 1;
                let poison = match self.difficulty_id() {
                    2 => 10,
                    3 => 18,
                    _ => 0,
                };
                if poison > 0 {
                    let tu = self.entities[t].uid;
                    self.add_effect(tu, "minecraft:poison", poison * 20, 0);
                }
            }
            set_flag(self, i, HAS_STUNG, true);
            self.neutral_stop_being_angry(i);
        }
        hurt
    }
}

/// `this::isAngryAt`.
fn angry_at(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    me.is_some_and(|me| sim.neutral_angry_at(me, t))
}

fn bee_food(sim: &Sim, st: &Stack) -> bool {
    item_in_tag(sim, st, "minecraft:bee_food")
}

/// `minecraft:bee`.
#[derive(Debug)]
pub struct Bee;

impl MobKind for Bee {
    /// `Bee.isFlapping`: in flight, each `TICKS_PER_FLAP` (`Mth.ceil(1.4959966F)`) ticks.
    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        !sim.entities[i].on_ground && (sim.entities[i].ticks as i32) % 2 == 0
    }

    /// `Bee.registerGoals`. The two validating goals draw their cooldowns as they are made.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `Mth.nextInt(Bee.this.random, 20, 40)`, `ValidateHiveGoal`'s cooldown.
        let hive_cd = sim.entities[i].random.next_int_between(20, 40);
        // RANDOM: `Mth.nextInt(Bee.this.random, 20, 40)`, `ValidateFlowerGoal`'s cooldown.
        let flower_cd = sim.entities[i].random.next_int_between(20, 40);
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, BeeAttackGoal { base: MeleeAttackGoal::new(1.4f32 as f64, true) });
        g.add(1, BeeEnterHiveGoal);
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.25, bee_food, false));
        g.add(3, ValidateHiveGoal { cooldown: hive_cd, last_validate_tick: -1 });
        g.add(3, ValidateFlowerGoal { cooldown: flower_cd, last_validate_tick: -1 });
        g.add(4, BeePollinateGoal::default());
        g.add(5, FollowParentGoal::new(1.25));
        g.add(5, BeeLocateHiveGoal);
        g.add(5, BeeGoToHiveGoal { travelling_ticks: 0, last_path: None, ticks_stuck: 0 });
        g.add(6, BeeGoToKnownFlowerGoal { travelling_ticks: 0 });
        g.add(7, BeeGrowCropGoal);
        g.add(8, BeeWanderGoal);
        g.add(9, float);
        let t = &mut sim.mob_mut(i).targets;
        t.add(1, BeeHurtByOtherGoal { base: HurtByTargetGoal::new(vec![]).set_alert_others(vec![]) });
        t.add(
            2,
            BeeBecomeAngryTargetGoal {
                base: NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(angry_at)),
            },
        );
        t.add(3, ResetUniversalAngerTargetGoal::new(true));
    }

    /// The field initialiser's draw, then the constructor: its own path malus, and the
    /// navigation that `createNavigation` set up (no doors, paths up to 48).
    fn construct(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `Mth.nextInt(this.random, 20, 60)`, `remainingCooldownBeforeLocatingNewFlower`.
        let c = sim.entities[i].random.next_int_between(20, 60);
        ext_mut(sim, i).flower_cooldown = c;
        let pm = sim.path_mob(i);
        let m = sim.mob_mut(i);
        m.set_malus(PathType::Fire, -1.0);
        m.set_malus(PathType::Water, -1.0);
        m.set_malus(PathType::WaterBorder, 16.0);
        m.set_malus(PathType::AvoidInAir, -1.0);
        m.set_malus(PathType::Fence, -1.0);
        if let Some(n) = m.nav.as_mut() {
            n.set_can_open_doors(false);
            n.set_required_path_length(&pm, 48.0);
            n.stable_over_non_air = true;
        }
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Flying
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Flying { max_turn: 20, hovers_in_place: true }
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    /// `BeeLookControl.tick`: not while angry; the pitch is kept while pollinating.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.neutral_is_angry(i) {
            let reset = !ext(sim, i).pollinating;
            sim.default_look_tick(i, reset);
        }
    }

    /// The navigation's `tick`: not while pollinating.
    fn nav_ticks(&self, sim: &Sim, i: usize) -> bool {
        !ext(sim, i).pollinating
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(BeeExt::default()))
    }

    /// `getWalkTargetValue`: air is worth 10, anything else nothing.
    fn walk_target_value(&self, sim: &Sim, _i: usize, pos: Pos) -> f32 {
        if sim.p.is_air(sim.get(pos)) { 10.0 } else { 0.0 }
    }

    /// `getAmbientSound` is null: no sound and no pitch drawn.
    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn omnidirectional_air_mover(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `Bee.jumpInLiquid`: 0.01 up, in water or lava.
    fn jump_in_liquid(&self, sim: &mut Sim, i: usize, _lava: bool) -> bool {
        sim.entities[i].vel[1] += 0.01;
        true
    }

    /// `checkFallDamage` does nothing.
    fn checks_fall_damage(&self) -> bool {
        false
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        bee_food(sim, stack)
    }

    /// `Bee.tick` after `super.tick()`: nectar dripping now and then, and the roll.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        let e = ext(sim, i);
        // RANDOM: `this.random.nextFloat() < 0.05F`, for nectar particles.
        if e.has_nectar() && e.crops_grown < 10 && sim.entities[i].random.next_float() < 0.05 {
            let mut k = 0;
            // RANDOM: `i < this.random.nextInt(2) + 1`, asked before each particle and once
            // more at the end; each particle draws two `level.getRandom().nextDouble()`.
            while k < sim.entities[i].random.next_int(2) + 1 {
                sim.random.next_double();
                sim.random.next_double();
                k += 1;
            }
        }
        let rolling = ext(sim, i).is_rolling();
        let e = ext_mut(sim, i);
        e.roll_amount = if rolling { (e.roll_amount + 0.2).min(1.0) } else { (e.roll_amount - 0.24).max(0.0) };
    }

    /// `Bee.customServerAiStep`, which does not call `Animal`'s.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let uid = sim.entities[i].uid;
        let stung = ext(sim, i).has_stung();
        if sim.is_in_water(i) {
            ext_mut(sim, i).under_water_ticks += 1;
        } else {
            ext_mut(sim, i).under_water_ticks = 0;
        }
        if ext(sim, i).under_water_ticks > 20 {
            sim.damage_entity(uid, "minecraft:drown", 1.0);
        }
        let Some(i) = sim.index_of(uid) else { return };
        if stung {
            ext_mut(sim, i).time_since_sting += 1;
            let t = ext(sim, i).time_since_sting;
            // RANDOM: `this.random.nextInt(Mth.clamp(1200 - this.timeSinceSting, 1, 1200)) == 0`,
            // every fifth tick.
            if t % 5 == 0 && sim.entities[i].random.next_int((1200 - t).clamp(1, 1200)) == 0 {
                let h = sim.living(i).health;
                sim.damage_entity(uid, "minecraft:generic", h);
            }
        }
        let Some(i) = sim.index_of(uid) else { return };
        if !ext(sim, i).has_nectar() {
            ext_mut(sim, i).ticks_without_nectar += 1;
        }
        sim.neutral_update_persistent_anger(i, false);
    }

    /// `Bee.aiStep` after `super.aiStep()`: the cooldowns, the roll when close to its target,
    /// and a check of the hive every second.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        e.stay_out_of_hive = (e.stay_out_of_hive - 1).max(0).min(e.stay_out_of_hive);
        if e.hive_cooldown > 0 {
            e.hive_cooldown -= 1;
        }
        if e.flower_cooldown > 0 {
            e.flower_cooldown -= 1;
        }
        let roll = sim.neutral_is_angry(i)
            && !ext(sim, i).has_stung()
            && sim.mob_target(i).is_some_and(|t| sim.dist_sqr_between(t, i) < 4.0);
        set_flag(sim, i, ROLL, roll);
        if sim.entities[i].ticks.is_multiple_of(20) && sim.bee_hive(i).is_none() {
            ext_mut(sim, i).hive_pos = None;
        }
    }

    /// `Bee.hurtServer`: being hurt stops its pollinating.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        ext_mut(sim, i).pollinating = false;
        sim.living_hurt_server(i, src, amount)
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        sim.bee_sting(i, target)
    }

    /// `BeeHurtByOtherGoal.alertOther`: only bees, and only if this one sees the attacker.
    fn alert_other(&self, sim: &mut Sim, i: usize, other: usize, hurt_by: Option<usize>) {
        if is_bee(sim, other)
            && let Some(h) = hurt_by
            && sim.mob_has_line_of_sight(i, h)
        {
            sim.mob_set_target(other, Some(h));
        }
    }

    /// `PERSISTENT_ANGER_TIME`, `TimeUtil.rangeOfSeconds(20, 39)`.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `PERSISTENT_ANGER_TIME.sample(this.random)`: `nextInt(780 - 400 + 1) + 400`.
        let t = sim.entities[i].random.next_int_between(400, 780);
        sim.neutral_set_time_to_remain_angry(i, t as i64);
    }

    /// `Bee.mobInteract`: a flower with an effect for bees (a wither rose, an eyeblossom) gives
    /// it; anything else is `Animal`'s.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let st = sim.living(player).item(hand).cloned();
        if let Some(st) = st.filter(|s| bee_food(sim, s)) {
            let effect = match st.item.as_str() {
                "minecraft:wither_rose" => Some(("minecraft:wither", 40)),
                "minecraft:open_eyeblossom" | "minecraft:closed_eyeblossom" => Some(("minecraft:poison", 25)),
                _ => None,
            };
            if let Some((id, duration)) = effect {
                sim.use_player_item(player, hand);
                let uid = sim.entities[i].uid;
                sim.add_effect(uid, id, duration, 0);
                return true;
            }
        }
        sim.animal_mob_interact(i, player, hand)
    }

    /// `Bee.getBreedOffspring`: a new bee, made for breeding.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:bee", at, &opts)?;
        sim.index_of(uid)
    }
}

/// `BaseBeeGoal`: not while angry.
fn calm(sim: &Sim, me: usize) -> bool {
    !sim.neutral_is_angry(me)
}

/// `Bee.BeeAttackGoal`: only angry and with its sting.
#[derive(Clone, Debug)]
pub struct BeeAttackGoal {
    pub base: MeleeAttackGoal,
}

impl Goal for BeeAttackGoal {
    goal_basics!("BeeAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && sim.neutral_is_angry(me) && !ext(sim, me).has_stung()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me) && sim.neutral_is_angry(me) && !ext(sim, me).has_stung()
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Bee.BeeEnterHiveGoal`: within 2 of its hive, wanting to go in, it goes in.
#[derive(Clone, Debug)]
pub struct BeeEnterHiveGoal;

impl Goal for BeeEnterHiveGoal {
    goal_basics!("BeeEnterHiveGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let use_ = (|| {
            let h = ext(sim, me).hive_pos?;
            if !sim.bee_wants_to_enter_hive(me) || !closer_to_center_than(h, sim.entities[me].pos, 2.0) {
                return None;
            }
            let hive = sim.bee_hive(me)?;
            Some(!sim.beehive_is_full(hive))
        })();
        match use_ {
            Some(true) => calm(sim, me),
            Some(false) => {
                ext_mut(sim, me).hive_pos = None;
                false
            }
            None => false,
        }
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(h) = sim.bee_hive(me) {
            sim.beehive_add_occupant(h, me);
        }
    }
}

/// `Bee.BeeGoToHiveGoal`: heads home, wanting to go in; a hive it cannot reach goes on a list
/// of three to skip.
#[derive(Clone, Debug)]
pub struct BeeGoToHiveGoal {
    travelling_ticks: i32,
    last_path: Option<Path>,
    ticks_stuck: i32,
}

impl BeeGoToHiveGoal {
    fn can_bee_use(sim: &Sim, me: usize) -> bool {
        let Some(h) = ext(sim, me).hive_pos else { return false };
        !sim.bee_too_far(me, h)
            && !sim.mob(me).has_home()
            && sim.bee_wants_to_enter_hive(me)
            && !BeeGoToHiveGoal::has_reached_target(sim, me, h)
            && sim.p.info(sim.get(h)).has_tag("minecraft:beehives")
    }

    fn has_reached_target(sim: &Sim, me: usize, h: Pos) -> bool {
        if sim.bee_closer_than(me, h, 2) {
            return true;
        }
        let path = sim.mob(me).nav.as_ref().and_then(|n| n.path());
        path.is_some_and(|p| p.target() == h && p.can_reach() && p.is_done())
    }

    fn drop_and_blacklist(sim: &mut Sim, me: usize) {
        if let Some(h) = ext(sim, me).hive_pos {
            let list = &mut ext_mut(sim, me).blacklisted_hives;
            list.push(h);
            while list.len() > 3 {
                list.remove(0);
            }
        }
        sim.bee_drop_hive(me);
    }

    /// `pathfindDirectlyTowards`.
    fn pathfind_directly(sim: &mut Sim, me: usize, h: Pos) -> bool {
        let close = if sim.bee_closer_than(me, h, 3) { 1 } else { 2 };
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.set_max_visited_nodes_multiplier(10.0);
        }
        let at = [h.x as f64, h.y as f64, h.z as f64];
        sim.with_nav(me, |s, nav, pm, r| nav.move_to(s, pm, r, at, close, 1.0));
        sim.mob(me).nav.as_ref().and_then(|n| n.path()).is_some_and(|p| p.can_reach())
    }
}

impl Goal for BeeGoToHiveGoal {
    goal_basics!("BeeGoToHiveGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGoToHiveGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGoToHiveGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.travelling_ticks = 0;
        self.ticks_stuck = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.travelling_ticks = 0;
        self.ticks_stuck = 0;
        sim.mob_nav_stop(me);
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.reset_max_visited_nodes_multiplier();
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(h) = ext(sim, me).hive_pos else { return };
        self.travelling_ticks += 1;
        let in_progress = sim.mob(me).nav.as_ref().is_some_and(|n| n.is_in_progress());
        if self.travelling_ticks > adjusted_tick_delay(false, 2400) {
            BeeGoToHiveGoal::drop_and_blacklist(sim, me);
        } else if !in_progress {
            if !sim.bee_closer_than(me, h, 16) {
                if sim.bee_too_far(me, h) {
                    sim.bee_drop_hive(me);
                } else {
                    sim.bee_pathfind_randomly_towards(me, h);
                }
            } else if !BeeGoToHiveGoal::pathfind_directly(sim, me, h) {
                BeeGoToHiveGoal::drop_and_blacklist(sim, me);
            } else {
                let path = sim.mob(me).nav.as_ref().and_then(|n| n.path()).cloned();
                if self.last_path.is_some() && path.as_ref().is_some_and(|p| p.same_as(self.last_path.as_ref())) {
                    self.ticks_stuck += 1;
                    if self.ticks_stuck > 60 {
                        sim.bee_drop_hive(me);
                        self.ticks_stuck = 0;
                    }
                } else {
                    self.last_path = path;
                }
            }
        }
    }
}

/// `Bee.BeeGoToKnownFlowerGoal`: after 600 ticks without nectar, back to the flower it knows.
#[derive(Clone, Debug)]
pub struct BeeGoToKnownFlowerGoal {
    travelling_ticks: i32,
}

impl BeeGoToKnownFlowerGoal {
    fn can_bee_use(sim: &Sim, me: usize) -> bool {
        let Some(f) = ext(sim, me).saved_flower else { return false };
        !sim.mob(me).has_home() && ext(sim, me).ticks_without_nectar > 600 && !sim.bee_closer_than(me, f, 2)
    }
}

impl Goal for BeeGoToKnownFlowerGoal {
    goal_basics!("BeeGoToKnownFlowerGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGoToKnownFlowerGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGoToKnownFlowerGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.travelling_ticks = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.travelling_ticks = 0;
        sim.mob_nav_stop(me);
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.reset_max_visited_nodes_multiplier();
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(f) = ext(sim, me).saved_flower else { return };
        self.travelling_ticks += 1;
        let in_progress = sim.mob(me).nav.as_ref().is_some_and(|n| n.is_in_progress());
        if self.travelling_ticks > adjusted_tick_delay(false, 2400) {
            sim.bee_drop_flower(me);
        } else if !in_progress {
            if sim.bee_too_far(me, f) {
                sim.bee_drop_flower(me);
            } else {
                sim.bee_pathfind_randomly_towards(me, f);
            }
        }
    }
}

/// `Bee.BeeGrowCropGoal`: with nectar and a hive, a bee over crops (one or two below) now and
/// then grows them a stage, up to 10 since it pollinated.
#[derive(Clone, Debug)]
pub struct BeeGrowCropGoal;

impl BeeGrowCropGoal {
    fn can_bee_use(sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).crops_grown >= 10 {
            return false;
        }
        // RANDOM: `Bee.this.random.nextFloat() < 0.3F`.
        if sim.entities[me].random.next_float() < 0.3 {
            return false;
        }
        ext(sim, me).has_nectar() && sim.bee_hive(me).is_some()
    }
}

impl Goal for BeeGrowCropGoal {
    goal_basics!("BeeGrowCropGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGrowCropGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        BeeGrowCropGoal::can_bee_use(sim, me) && calm(sim, me)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `Bee.this.random.nextInt(this.adjustedTickDelay(30)) == 0`.
        if sim.entities[me].random.next_int(adjusted_tick_delay(false, 30)) != 0 {
            return;
        }
        for k in 1..=2 {
            let bp = sim.entities[me].block_pos();
            let below = Pos::new(bp.x, bp.y - k, bp.z);
            let s = sim.get(below);
            let info = sim.p.info(s);
            if !info.has_tag("minecraft:bee_growables") {
                continue;
            }
            let mut grow = None;
            if info.is_a("CropBlock") {
                let age = sim.age(s);
                let torchflower = info.is_a("TorchflowerCropBlock");
                let max = if torchflower { 2 } else { sim.max_age(s) };
                if age < max {
                    // `getStateForAge`: the default state at that age; a torchflower crop at 2
                    // is the flower.
                    grow = if torchflower && age + 1 == 2 {
                        sim.p.data.block_index("minecraft:torchflower").map(|b| sim.p.default_of(b))
                    } else {
                        Some(sim.with_age(sim.p.default_of(sim.block(s)), age + 1))
                    };
                }
            } else if info.is_a("StemBlock") {
                let age = sim.age(s);
                if age < 7 {
                    grow = Some(sim.with_age(s, age + 1));
                }
            } else if info.id == "minecraft:sweet_berry_bush" {
                let age = sim.age(s);
                if age < 3 {
                    grow = Some(sim.with_age(s, age + 1));
                }
            } else if (info.id == "minecraft:cave_vines" || info.id == "minecraft:cave_vines_plant")
                && sim.p.data.get(s, "berries") == Some("false")
            {
                // `performBonemeal`: berries, set with flag 2, then read back.
                let n = sim.p.data.with(s, "berries", "true");
                sim.set_block(below, n, flag::CLIENTS);
                grow = Some(sim.get(below));
            }
            if let Some(n) = grow {
                // `levelEvent(2011, ...)` only tells the clients.
                sim.set_block(below, n, flag::ALL);
                ext_mut(sim, me).crops_grown += 1;
            }
        }
    }
}

/// `Bee.BeeHurtByOtherGoal`: `HurtByTargetGoal` that keeps on only while angry, alerting other
/// bees through [`MobKind::alert_other`].
#[derive(Clone, Debug)]
pub struct BeeHurtByOtherGoal {
    pub base: HurtByTargetGoal,
}

impl Goal for BeeHurtByOtherGoal {
    goal_basics!("BeeHurtByOtherGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.neutral_is_angry(me) && self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `Bee.BeeBecomeAngryTargetGoal`: players it is angry at, while it still has its sting.
#[derive(Clone, Debug)]
pub struct BeeBecomeAngryTargetGoal {
    pub base: NearestAttackableTargetGoal,
}

fn bee_can_target(sim: &Sim, me: usize) -> bool {
    sim.neutral_is_angry(me) && !ext(sim, me).has_stung()
}

impl Goal for BeeBecomeAngryTargetGoal {
    goal_basics!("BeeBecomeAngryTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        bee_can_target(sim, me) && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if bee_can_target(sim, me) && sim.mob_target(me).is_some() {
            self.base.can_continue_to_use(sim, me)
        } else {
            self.base.base.target_mob = None;
            false
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `Bee.BeeLocateHiveGoal`: every 200 ticks without a hive, wanting one, the nearest hive
/// within 20 with room that it has not given up on.
#[derive(Clone, Debug)]
pub struct BeeLocateHiveGoal;

impl BeeLocateHiveGoal {
    /// `findNearbyHivesWithSpace`: the `#bee_home` points of interest within 20 with room, nearest
    /// first, ties in the order the points are searched in.
    fn hives_with_space(sim: &Sim, me: usize) -> Vec<Pos> {
        let c = sim.entities[me].block_pos();
        let mut out: Vec<Pos> = sim
            .poi_in_range(crate::poi::PoiType::is_bee_home, c, 20, crate::poi::Occupancy::Any)
            .into_iter()
            .map(|r| r.pos)
            .filter(|&p| sim.beehive_at(p) && !sim.beehive_is_full(p))
            .collect();
        out.sort_by_key(|&p| pos_dist_sqr(p, c));
        out
    }
}

impl Goal for BeeLocateHiveGoal {
    goal_basics!("BeeLocateHiveGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        e.hive_cooldown == 0 && e.hive_pos.is_none() && sim.bee_wants_to_enter_hive(me) && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).hive_cooldown = 200;
        let hives = BeeLocateHiveGoal::hives_with_space(sim, me);
        if hives.is_empty() {
            return;
        }
        let e = ext_mut(sim, me);
        if let Some(&h) = hives.iter().find(|h| !e.blacklisted_hives.contains(h)) {
            e.hive_pos = Some(h);
            return;
        }
        e.blacklisted_hives.clear();
        e.hive_pos = Some(hives[0]);
    }
}

/// `Bee.BeePollinateGoal`: a flower within 5 it can reach, hovered over for 400 ticks or more,
/// gives it nectar.
#[derive(Clone, Debug, Default)]
pub struct BeePollinateGoal {
    successful_ticks: i32,
    last_sound_tick: i32,
    hover_pos: Option<[f64; 3]>,
    pollinating_ticks: i32,
    /// `unreachableFlowerCache`: flowers it could not reach, until when.
    unreachable: HashMap<Pos, i64>,
}

impl BeePollinateGoal {
    /// `findNearbyFlower`: by Manhattan distance, the first it can find a path to; the ones it
    /// cannot are skipped for 600 ticks.
    fn find_nearby_flower(&mut self, sim: &mut Sim, me: usize) -> Option<Pos> {
        let mut temp = HashMap::new();
        let mut found = None;
        let now = sim.game_time() as i64;
        for p in manhattan_ordered(sim.entities[me].block_pos(), 5, 5, 5, 15) {
            if !attracts_bees(sim, p) {
                continue;
            }
            let until = self.unreachable.get(&p).copied().unwrap_or(i64::MIN);
            if now < until {
                temp.insert(p, until);
                continue;
            }
            let path = sim.with_nav(me, |s, nav, pm, r| nav.create_path(s, pm, r, p, 1));
            if path.is_some_and(|p| p.can_reach()) {
                found = Some(p);
                break;
            }
            temp.insert(p, now + 600);
        }
        self.unreachable = temp;
        found
    }

    fn set_wanted_pos(&self, sim: &mut Sim, me: usize) {
        if let Some(h) = self.hover_pos {
            sim.mob_mut(me).move_control.set_wanted_position(h[0], h[1], h[2], 0.35f32 as f64);
        }
    }

    /// `getOffset`.
    fn offset(sim: &mut Sim, me: usize) -> f64 {
        // RANDOM: `(Bee.this.random.nextFloat() * 2.0F - 1.0F) * 0.33333334F`.
        ((sim.entities[me].random.next_float() * 2.0 - 1.0) * 0.33333334) as f64
    }

    fn can_bee_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        if e.flower_cooldown > 0 || e.has_nectar() || sim.is_raining() {
            return false;
        }
        match self.find_nearby_flower(sim, me) {
            Some(f) => {
                ext_mut(sim, me).saved_flower = Some(f);
                sim.mob_move_to(me, [f.x as f64 + 0.5, f.y as f64 + 0.5, f.z as f64 + 0.5], 1.2f32 as f64);
                true
            }
            None => {
                // RANDOM: `Mth.nextInt(Bee.this.random, 20, 60)`.
                let c = sim.entities[me].random.next_int_between(20, 60);
                ext_mut(sim, me).flower_cooldown = c;
                false
            }
        }
    }

    fn can_bee_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        if !e.pollinating || e.saved_flower.is_none() || sim.is_raining() {
            return false;
        }
        if self.successful_ticks > 400 {
            // RANDOM: `Bee.this.random.nextFloat() < 0.2F`.
            sim.entities[me].random.next_float() < 0.2
        } else {
            true
        }
    }
}

impl Goal for BeePollinateGoal {
    goal_basics!("BeePollinateGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_bee_use(sim, me) && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_bee_continue_to_use(sim, me) && calm(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.successful_ticks = 0;
        self.pollinating_ticks = 0;
        self.last_sound_tick = 0;
        let e = ext_mut(sim, me);
        e.pollinating = true;
        e.ticks_without_nectar = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if self.successful_ticks > 400 {
            sim.bee_set_nectar(me, true);
        }
        ext_mut(sim, me).pollinating = false;
        sim.mob_nav_stop(me);
        ext_mut(sim, me).flower_cooldown = 200;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(f) = ext(sim, me).saved_flower else { return };
        self.pollinating_ticks += 1;
        if self.pollinating_ticks > 600 {
            sim.bee_drop_flower(me);
            let e = ext_mut(sim, me);
            e.pollinating = false;
            e.flower_cooldown = 200;
            return;
        }
        let fp = [f.x as f64 + 0.5, f.y as f64 + 0.6f32 as f64, f.z as f64 + 0.5];
        let pos = sim.entities[me].pos;
        let dist = |a: [f64; 3], b: [f64; 3]| crate::mob::util::dist_sqr(a, b).sqrt();
        if dist(fp, pos) > 1.0 {
            self.hover_pos = Some(fp);
            self.set_wanted_pos(sim, me);
            return;
        }
        let hover = *self.hover_pos.get_or_insert(fp);
        let arrived = dist(pos, hover) <= 0.1;
        let mut set_wanted = true;
        if !arrived && self.pollinating_ticks > 600 {
            sim.bee_drop_flower(me);
            return;
        }
        if arrived {
            // RANDOM: `Bee.this.random.nextInt(25) == 0`, whether to hover somewhere else.
            if sim.entities[me].random.next_int(25) == 0 {
                let x = fp[0] + BeePollinateGoal::offset(sim, me);
                let z = fp[2] + BeePollinateGoal::offset(sim, me);
                self.hover_pos = Some([x, fp[1], z]);
                sim.mob_nav_stop(me);
            } else {
                set_wanted = false;
            }
            sim.mob_look_at(me, fp);
        }
        if set_wanted {
            self.set_wanted_pos(sim, me);
        }
        self.successful_ticks += 1;
        // RANDOM: `Bee.this.random.nextFloat() < 0.05F`, for the pollinating sound.
        if sim.entities[me].random.next_float() < 0.05 && self.successful_ticks > self.last_sound_tick + 60 {
            self.last_sound_tick = self.successful_ticks;
        }
    }
}

/// `Bee.BeeWanderGoal`: idle, now and then, somewhere above the ground ahead (or toward the
/// hive once far from it).
#[derive(Clone, Debug)]
pub struct BeeWanderGoal;

impl BeeWanderGoal {
    fn find_pos(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
        let e = ext(sim, me);
        let threshold = 48 - if e.hive_pos.is_none() && e.saved_flower.is_none() { 16 } else { 24 };
        let dir = match sim.bee_hive(me) {
            Some(h) if !sim.bee_closer_than(me, h, threshold) => {
                let c = [h.x as f64 + 0.5, h.y as f64 + 0.5, h.z as f64 + 0.5];
                let p = sim.entities[me].pos;
                let d = [c[0] - p[0], c[1] - p[1], c[2] - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if len < 1.0e-5f32 as f64 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] }
            }
            _ => view_vector_old(sim, me),
        };
        let dir = [dir[0], dir[2]];
        let radians = std::f32::consts::FRAC_PI_2;
        let hover = sim.with_nav(me, |s, nav, pm, r| {
            crate::path::hover_pos(s, pm, nav, r, 8, 7, dir, radians, 3, 1, &mut |p| s.walk_target_value(me, p) as f64)
        });
        if hover.is_some() {
            return hover;
        }
        sim.with_nav(me, |s, nav, pm, r| {
            crate::path::air_and_water_pos(s, pm, nav, r, 8, 4, -2, dir, radians as f64, &mut |p| {
                s.walk_target_value(me, p) as f64
            })
        })
    }
}

impl Goal for BeeWanderGoal {
    goal_basics!("BeeWanderGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `Bee.this.random.nextInt(10) == 0`, once the navigation is done.
        sim.mob_nav_done(me) && sim.entities[me].random.next_int(10) == 0
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob(me).nav.as_ref().is_some_and(|n| n.is_in_progress())
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(at) = BeeWanderGoal::find_pos(sim, me) {
            sim.mob_move_to(me, at, 1.0);
        }
    }
}

/// `Bee.ValidateHiveGoal`: every 20 to 40 ticks, forgets a hive that is gone.
#[derive(Clone, Debug)]
pub struct ValidateHiveGoal {
    cooldown: i32,
    last_validate_tick: i64,
}

impl Goal for ValidateHiveGoal {
    goal_basics!("ValidateHiveGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.game_time() as i64 > self.last_validate_tick + self.cooldown as i64 && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if ext(sim, me).hive_pos.is_some_and(|p| sim.has_chunk_at(p)) && sim.bee_hive(me).is_none() {
            sim.bee_drop_hive(me);
        }
        self.last_validate_tick = sim.game_time() as i64;
    }
}

/// `Bee.ValidateFlowerGoal`: every 20 to 40 ticks, forgets a flower that is gone.
#[derive(Clone, Debug)]
pub struct ValidateFlowerGoal {
    cooldown: i32,
    last_validate_tick: i64,
}

impl Goal for ValidateFlowerGoal {
    goal_basics!("ValidateFlowerGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.game_time() as i64 > self.last_validate_tick + self.cooldown as i64 && calm(sim, me)
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(f) = ext(sim, me).saved_flower
            && sim.has_chunk_at(f)
            && !attracts_bees(sim, f)
        {
            sim.bee_drop_flower(me);
        }
        self.last_validate_tick = sim.game_time() as i64;
    }
}
