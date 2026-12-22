//! Goals of villages: where `MoveBackToVillageGoal` and `GolemRandomStrollInVillageGoal` go (both
//! are [`RandomStrollGoal`](super::RandomStrollGoal)s), `MoveThroughVillageGoal`,
//! `StrollThroughVillageGoal`, `OfferFlowerGoal`, `DefendVillageTargetGoal`,
//! `TradeWithPlayerGoal`.
//!
//! Villages come from the points of interest the simulator keeps ([`crate::poi`]):
//! [`sections_to_village`] is `PoiManager.sectionsToVillage`, 0 to 7.

use super::TargetGoal;
use crate::Sim;
use rdk_core::data::flags;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::path::{Path, closer_to_center_than, containing};
use crate::world::{MAX_Y, MIN_Y};
use rdk_core::Pos;

/// `ServerLevel.sectionsToVillage(section)`: how many sections (Chebyshev) away the nearest
/// section with an occupied village point of interest is, 7 for none within 6.
pub fn sections_to_village(sim: &Sim, section: Pos) -> i32 {
    sim.poi_section_distance_to_village((section.x, section.y, section.z))
}

/// `ServerLevel.isVillage(pos)`: `isCloseToVillage(pos, 1)`.
pub fn is_village(sim: &Sim, pos: Pos) -> bool {
    is_close_to_village(sim, pos, 1)
}

/// `ServerLevel.isCloseToVillage(pos, sections)`.
pub fn is_close_to_village(sim: &Sim, pos: Pos, sections: i32) -> bool {
    sections <= 6 && sections_to_village(sim, section_of(pos)) <= sections
}

/// `SectionPos.center()` as `Vec3.atBottomCenterOf`.
fn section_bottom_center(s: (i32, i32, i32)) -> [f64; 3] {
    [(s.0 * 16 + 8) as f64 + 0.5, (s.1 * 16 + 8) as f64, (s.2 * 16 + 8) as f64 + 0.5]
}

/// `SectionPos.of(pos)`.
fn section_of(pos: Pos) -> Pos {
    Pos::new(pos.x >> 4, pos.y >> 4, pos.z >> 4)
}

/// `Level.getHeightmapPos(MOTION_BLOCKING_NO_LEAVES, pos)`: the block above the highest one in
/// the column that blocks motion (not cobwebs or bamboo saplings) or holds a fluid, and is not
/// leaves.
pub fn motion_blocking_no_leaves(sim: &Sim, pos: Pos) -> Pos {
    let mut y = MAX_Y;
    while y >= MIN_Y {
        let p = Pos::new(pos.x, y, pos.z);
        let s = sim.get(p);
        let blocks = sim.p.has_flag(s, flags::SOLID)
            && !sim.id_is(s, "minecraft:cobweb")
            && !sim.id_is(s, "minecraft:bamboo_sapling");
        let leaves = sim.p.info(s).has_tag("minecraft:leaves");
        if (blocks || sim.fluid_at(p).is_some()) && !leaves {
            return Pos::new(pos.x, y + 1, pos.z);
        }
        y -= 1;
    }
    Pos::new(pos.x, MIN_Y, pos.z)
}

/// `MoveBackToVillageGoal.getPosition`: toward the section nearest a village within 2, if it is
/// not this one.
pub fn back_to_village_position(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    let b = sim.entities[me].block_pos();
    let section = (b.x >> 4, b.y >> 4, b.z >> 4);
    let best = sim.find_section_closest_to_village(section, 2);
    if best == section {
        return None;
    }
    // RANDOM: `DefaultRandomPos.getPosTowards(this.mob, 10, 7, center, PI / 2)`, from the mob's
    // generator.
    sim.mob_default_random_pos_towards(me, 10, 7, section_bottom_center(best), std::f32::consts::FRAC_PI_2 as f64)
}

/// `GolemRandomStrollInVillageGoal.getPosition`, drawing from the level's generator.
pub fn golem_position(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    // RANDOM: `random.nextFloat() < 0.3F` (`this.mob.level().getRandom()`).
    if sim.random.next_float() < 0.3 {
        return sim.mob_land_random_pos(me, 10, 7);
    }
    // RANDOM: `random.nextFloat() < 0.7F` (`this.mob.level().getRandom()`).
    let target = if sim.random.next_float() < 0.7 {
        golem_towards_villager(sim, me).or_else(|| golem_towards_poi(sim, me))
    } else {
        golem_towards_poi(sim, me).or_else(|| golem_towards_villager(sim, me))
    };
    target.or_else(|| sim.mob_land_random_pos(me, 10, 7))
}

/// `getPositionTowardsVillagerWhoWantsGolem`: toward a random villager within 32 that
/// [`wants_to_spawn_golem`](crate::mob::MobKind::wants_to_spawn_golem).
fn golem_towards_villager(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    let area = inflate(&sim.entities[me].aabb(), 32.0, 32.0, 32.0);
    let time = sim.time;
    let mut villagers = sim.living_in(&area, EntityFilter::Type("minecraft:villager"));
    villagers.retain(|&j| sim.is_mob(j) && sim.mob_kind(j).wants_to_spawn_golem(sim, j, time));
    if villagers.is_empty() {
        return None;
    }
    // RANDOM: `this.mob.level().getRandom().nextInt(villagers.size())`.
    let j = villagers[sim.random.next_int(villagers.len() as i32) as usize];
    let at = sim.entities[j].pos;
    sim.mob_land_random_pos_towards(me, 10, 7, at)
}

/// `getPositionTowardsPoi`: toward a random occupied point of interest near the center of a
/// random village section within 2.
fn golem_towards_poi(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    // `getRandomVillageSection`: `SectionPos.cube`, x fastest, then y, then z.
    let b = sim.entities[me].block_pos();
    let c = (b.x >> 4, b.y >> 4, b.z >> 4);
    let mut sections = Vec::new();
    for z in c.2 - 2..=c.2 + 2 {
        for y in c.1 - 2..=c.1 + 2 {
            for x in c.0 - 2..=c.0 + 2 {
                if sim.poi_section_distance_to_village((x, y, z)) == 0 {
                    sections.push((x, y, z));
                }
            }
        }
    }
    if sections.is_empty() {
        return None;
    }
    // RANDOM: `level.getRandom().nextInt(villageSections.size())`.
    let s = sections[sim.random.next_int(sections.len() as i32) as usize];
    // `getRandomPoiWithinSection`.
    let center = Pos::new(s.0 * 16 + 8, s.1 * 16 + 8, s.2 * 16 + 8);
    let pois: Vec<Pos> =
        sim.poi_in_range(|_| true, center, 8, crate::poi::Occupancy::IsOccupied).into_iter().map(|r| r.pos).collect();
    if pois.is_empty() {
        return None;
    }
    // RANDOM: `level.getRandom().nextInt(pois.size())`.
    let t = pois[sim.random.next_int(pois.len() as i32) as usize];
    // RANDOM: `LandRandomPos.getPosTowards(this.mob, 10, 7, atBottomCenterOf(targetPos))`.
    sim.mob_land_random_pos_towards(me, 10, 7, [t.x as f64 + 0.5, t.y as f64, t.z as f64 + 0.5])
}

/// `MoveThroughVillageGoal`: at night if asked, near a village, walks to a village point of
/// interest it has not been to lately.
#[derive(Clone, Debug)]
pub struct MoveThroughVillageGoal {
    pub speed_modifier: f64,
    path: Option<Path>,
    poi_pos: Pos,
    pub only_at_night: bool,
    visited: Vec<Pos>,
    pub distance_to_poi: i32,
    /// `canDealWithDoors`.
    pub can_deal_with_doors: fn(&Sim, usize) -> bool,
}

impl MoveThroughVillageGoal {
    /// `new MoveThroughVillageGoal(mob, speedModifier, onlyAtNight, distanceToPoi,
    /// canDealWithDoors)`; the game refuses mobs without a ground navigation.
    pub fn new(
        speed_modifier: f64,
        only_at_night: bool,
        distance_to_poi: i32,
        can_deal_with_doors: fn(&Sim, usize) -> bool,
    ) -> MoveThroughVillageGoal {
        MoveThroughVillageGoal {
            speed_modifier,
            path: None,
            poi_pos: Pos::ZERO,
            only_at_night,
            visited: Vec::new(),
            distance_to_poi,
            can_deal_with_doors,
        }
    }
}

impl Goal for MoveThroughVillageGoal {
    goal_basics!("MoveThroughVillageGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.mob_has_ground_nav(me) {
            return false;
        }
        // `updateVisited`.
        if self.visited.len() > 15 {
            self.visited.remove(0);
        }
        if self.only_at_night && super::bright_outside(sim) {
            return false;
        }
        let pos = sim.entities[me].block_pos();
        if !is_close_to_village(sim, pos, 6) {
            return false;
        }
        // The weight is minus infinity outside a village, and minus the squared distance to the
        // first unvisited occupied village point of interest within 10 of the spot inside one.
        let visited = self.visited.clone();
        let find = |s: &Sim, at: Pos| -> Option<Pos> {
            s.poi_in_range(|t| t.is_village(), at, 10, crate::poi::Occupancy::IsOccupied)
                .into_iter()
                .map(|r| r.pos)
                .find(|p| !visited.contains(p))
        };
        let land = sim.with_nav(me, |s, nav, pm, r| {
            crate::path::land_pos(s, pm, nav, r, 15, 7, &mut |p| {
                if !is_village(s, p) {
                    return f64::NEG_INFINITY;
                }
                find(s, p).map_or(f64::NEG_INFINITY, |q| {
                    let d = [(q.x - pos.x) as f64, (q.y - pos.y) as f64, (q.z - pos.z) as f64];
                    -(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
                })
            })
        });
        let Some(land) = land else { return false };
        let Some(target) = find(sim, containing(land[0], land[1], land[2])) else { return false };
        self.poi_pos = target;
        let doors = (self.can_deal_with_doors)(sim, me);
        let steered = sim.mob_steered(me);
        let mut path = sim.with_nav(steered, |s, nav, pm, r| {
            nav.set_can_open_doors(doors);
            let p = nav.create_path(s, pm, r, target, 0);
            nav.set_can_open_doors(true);
            p
        });
        if path.is_none() {
            let towards = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
            // RANDOM: `DefaultRandomPos.getPosTowards(this.mob, 10, 7, poi, PI / 2)`.
            let Some(step) = sim.mob_default_random_pos_towards(me, 10, 7, towards, std::f32::consts::FRAC_PI_2 as f64)
            else {
                return false;
            };
            path = sim.with_nav(steered, |s, nav, pm, r| {
                nav.set_can_open_doors(doors);
                let p = nav.create_path_xyz(s, pm, r, step, 0);
                nav.set_can_open_doors(true);
                p
            });
            if path.is_none() {
                return false;
            }
        }
        let nodes: Vec<(i32, i32, i32)> = path
            .as_ref()
            .map(|p| (0..p.node_count()).map(|k| (p.node(k).x, p.node(k).y, p.node(k).z)).collect())
            .unwrap_or_default();
        for (x, y, z) in nodes {
            if super::door::is_wooden_door(sim, Pos::new(x, y + 1, z)) {
                path = sim.with_nav(steered, |s, nav, pm, r| nav.create_path(s, pm, r, Pos::new(x, y, z), 0));
                break;
            }
        }
        self.path = path;
        self.path.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_nav_done(me) {
            return false;
        }
        let w = sim.entities[me].size().0 as f64;
        !closer_to_center_than(self.poi_pos, sim.entities[me].pos, w + self.distance_to_poi as f64)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let path = self.path.clone();
        sim.mob_move_to_path(me, path, self.speed_modifier);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if sim.mob_nav_done(me)
            || closer_to_center_than(self.poi_pos, sim.entities[me].pos, self.distance_to_poi as f64)
        {
            self.visited.push(self.poi_pos);
        }
    }
}

/// `StrollThroughVillageGoal`: at night, near a village, now and then heads for a place nearer
/// its middle, 10 blocks at a time.
#[derive(Clone, Debug)]
pub struct StrollThroughVillageGoal {
    pub interval: i32,
    wanted_pos: Option<Pos>,
}

impl StrollThroughVillageGoal {
    /// `new StrollThroughVillageGoal(mob, interval)`.
    pub fn new(interval: i32) -> StrollThroughVillageGoal {
        StrollThroughVillageGoal { interval: reduced_tick_delay(interval), wanted_pos: None }
    }

    /// `moveRandomly`.
    fn move_randomly(sim: &mut Sim, me: usize) {
        let r = &mut sim.entities[me].random;
        // RANDOM: `-8 + random.nextInt(16)` for x, then for z.
        let dx = -8 + r.next_int(16);
        let dz = -8 + r.next_int(16);
        let b = sim.entities[me].block_pos();
        let t = motion_blocking_no_leaves(sim, Pos::new(b.x + dx, b.y, b.z + dz));
        sim.mob_move_to(me, [t.x as f64, t.y as f64, t.z as f64], 1.0);
    }
}

impl Goal for StrollThroughVillageGoal {
    goal_basics!("StrollThroughVillageGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_has_controlling_passenger(me) || super::bright_outside(sim) {
            return false;
        }
        // RANDOM: `this.mob.getRandom().nextInt(this.interval) != 0`.
        if sim.entities[me].random.next_int(self.interval) != 0 {
            return false;
        }
        let pos = sim.entities[me].block_pos();
        if !is_close_to_village(sim, pos, 6) {
            return false;
        }
        let land = sim.with_nav(me, |s, nav, pm, r| {
            crate::path::land_pos(s, pm, nav, r, 15, 7, &mut |p| -(sections_to_village(s, section_of(p)) as f64))
        });
        self.wanted_pos = land.map(|l| containing(l[0], l[1], l[2]));
        self.wanted_pos.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(w) = self.wanted_pos else { return false };
        !sim.mob_nav_done(me) && sim.mob(sim.mob_steered(me)).nav.as_ref().and_then(|n| n.target_pos()) == Some(w)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(w) = self.wanted_pos else { return };
        let me_pos = sim.entities[me].pos;
        if sim.mob_nav_done(me) && !closer_to_center_than(w, me_pos, 10.0) {
            let mut long = [w.x as f64 + 0.5, w.y as f64, w.z as f64 + 0.5];
            for k in 0..3 {
                long[k] += (me_pos[k] - long[k]) * 0.4;
            }
            let d = [long[0] - me_pos[0], long[1] - me_pos[1], long[2] - me_pos[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
            let target = containing(me_pos[0] + n[0] * 10.0, me_pos[1] + n[1] * 10.0, me_pos[2] + n[2] * 10.0);
            let t = motion_blocking_no_leaves(sim, target);
            if !sim.mob_move_to(me, [t.x as f64, t.y as f64, t.z as f64], 1.0) {
                StrollThroughVillageGoal::move_randomly(sim, me);
            }
        }
    }
}

/// `OfferFlowerGoal`: an iron golem, by day and very rarely, holds out a poppy to the nearest
/// villager or copper golem within 6 for 400 ticks; a copper golem without an antenna item
/// still in reach gets it.
#[derive(Clone, Debug, Default)]
pub struct OfferFlowerGoal {
    entity: Option<u64>,
    tick: i32,
}

impl OfferFlowerGoal {
    pub fn new() -> OfferFlowerGoal {
        OfferFlowerGoal::default()
    }

    /// `getGolemBoundingBox`.
    fn golem_box(sim: &Sim, me: usize) -> crate::entity::Aabb {
        inflate(&sim.entities[me].aabb(), 6.0, 2.0, 6.0)
    }
}

impl Goal for OfferFlowerGoal {
    goal_basics!("OfferFlowerGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !super::bright_outside(sim) {
            return false;
        }
        // RANDOM: `this.golem.getRandom().nextInt(8000) != 0`.
        if sim.entities[me].random.next_int(8000) != 0 {
            return false;
        }
        // `getNearestEntity(tag, conditions, golem, x, y, z, box)`, by the golem's feet.
        let area = OfferFlowerGoal::golem_box(sim, me);
        let list = sim.living_in(&area, EntityFilter::Tag("minecraft:candidate_for_iron_golem_gift"));
        let t = Targeting::non_combat().range(6.0);
        let at = sim.entities[me].pos;
        let found = sim.nearest_of(list, &t, Some(me), at);
        self.entity = found.map(|j| sim.entities[j].uid);
        self.entity.is_some()
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.tick > 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.tick = adjusted_tick_delay(false, 400);
        let kind = sim.mob_kind(me);
        kind.offer_flower(sim, me, true);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.offer_flower(sim, me, false);
        if let Some(j) = self.entity.and_then(|u| sim.index_of(u))
            && self.tick == 0
            && sim.is_mob(j)
            && crate::living::type_in_tag(&sim.living(j).id, "minecraft:accepts_iron_golem_gift")
            && sim.living(j).equipment[Slot::Saddle as usize].is_none()
            && crate::entity::intersects(&OfferFlowerGoal::golem_box(sim, me), &sim.entities[j].aabb())
        {
            // `setItemSlot(EQUIPMENT_SLOT_ANTENNA, poppy)` and `setGuaranteedDrop`.
            sim.living_mut(j).equipment[Slot::Saddle as usize] = Some(sim.stack_of("minecraft:poppy"));
            sim.mob_mut(j).drop_chances[Slot::Saddle as usize] = 2.0;
        }
        self.entity = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(j) = self.entity.and_then(|u| sim.index_of(u)) {
            sim.mob_look_at_entity_with(me, j, 30.0, 30.0);
        }
        self.tick -= 1;
    }
}

/// `DefendVillageTargetGoal`: an iron golem targets a player within reach whom a villager near
/// it holds in very low regard (reputation -100 or less).
#[derive(Clone, Debug)]
pub struct DefendVillageTargetGoal {
    pub base: TargetGoal,
    potential_target: Option<u64>,
}

impl DefendVillageTargetGoal {
    pub fn new() -> DefendVillageTargetGoal {
        DefendVillageTargetGoal { base: TargetGoal::new(false, true), potential_target: None }
    }
}

impl Default for DefendVillageTargetGoal {
    fn default() -> Self {
        DefendVillageTargetGoal::new()
    }
}

impl Goal for DefendVillageTargetGoal {
    goal_basics!("DefendVillageTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let grow = inflate(&sim.entities[me].aabb(), 10.0, 8.0, 10.0);
        let t = Targeting::combat().range(64.0);
        let villagers = sim.nearby_targeted(EntityFilter::Type("minecraft:villager"), &t, me, &grow);
        // `getNearbyPlayers`: players whose feet are in the box.
        let players: Vec<usize> = sim
            .player_indices()
            .into_iter()
            .filter(|&p| {
                let q = sim.entities[p].pos;
                q[0] >= grow[0] && q[0] < grow[3] && q[1] >= grow[1] && q[1] < grow[4] && q[2] >= grow[2] && q[2] < grow[5]
            })
            .collect();
        let players: Vec<usize> = players.into_iter().filter(|&p| sim.targeting_test(&t, Some(me), p)).collect();
        for &v in &villagers {
            for &p in &players {
                if sim.is_mob(v) && sim.mob_kind(v).player_reputation(sim, v, p) <= -100 {
                    self.potential_target = Some(sim.entities[p].uid);
                }
            }
        }
        let Some(j) = self.potential_target.and_then(|u| sim.index_of(u)) else { return false };
        !(sim.is_player(j) && (sim.is_spectator(j) || sim.is_creative(j)))
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.potential_target.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `TradeWithPlayerGoal`: a villager on the ground, out of water and not just hurt, keeps still
/// while a player within 4 trades with it.
#[derive(Clone, Debug, Default)]
pub struct TradeWithPlayerGoal;

impl TradeWithPlayerGoal {
    pub fn new() -> TradeWithPlayerGoal {
        TradeWithPlayerGoal
    }
}

impl Goal for TradeWithPlayerGoal {
    goal_basics!("TradeWithPlayerGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.is_alive(me) || sim.is_in_water(me) || !sim.entities[me].on_ground || sim.living(me).hurt_time > 0 {
            return false;
        }
        let kind = sim.mob_kind(me);
        let Some(p) = kind.trading_player(sim, me).and_then(|u| sim.index_of(u)) else { return false };
        !(sim.dist_sqr_between(me, p) > 16.0)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.clear_trading_player(sim, me);
    }
}
