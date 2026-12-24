use crate::Sim;
use crate::enchant::Rng;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::container::SimpleContainer;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{BreakDoorGoal, OpenDoorGoal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, cos, sin};
use crate::mob::{MobExt, SpawnReason};
use crate::path::{Path, closer_to_center_than};
use crate::poi::{Occupancy, PoiRandom, PoiType};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

#[derive(Clone, Debug, Default)]
pub struct RaiderExt {
    pub patrol_target: Option<Pos>,
    pub patrol_leader: bool,
    pub patrolling: bool,
    pub can_join_raid: bool,
    pub wave: i32,
    pub celebrating: bool,
    /// The simulator's key of the raid. A stopped raid stays its raiders' raid.
    pub raid: Option<usize>,
    pub ticks_outside_raid: i32,
    pub charging_crossbow: bool,
    pub johnny: bool,
    /// Only saved data fills it.
    pub inventory: SimpleContainer,
    /// `spell` is an `IllagerSpell` id.
    pub spell_ticks: i32,
    pub spell: i32,
    /// An entity id.
    pub wololo_target: Option<u64>,
    pub using_time: i32,
    pub drinking: bool,
    pub attack_tick: i32,
    pub stunned_tick: i32,
    pub roar_tick: i32,
}

impl MobExt for RaiderExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(super) fn new_raider_ext() -> Option<Box<dyn MobExt>> {
    Some(Box::new(RaiderExt::default()))
}

impl Sim {
    pub fn raider(&self, i: usize) -> Option<&RaiderExt> {
        self.mob_ext::<RaiderExt>(i)
    }

    pub fn raider_by_id(&self, uid: u64) -> Option<&RaiderExt> {
        self.raider(self.index_of(uid)?)
    }

    pub fn raider_mut(&mut self, i: usize) -> Option<&mut RaiderExt> {
        self.mob_ext_mut::<RaiderExt>(i)
    }

    pub fn raider_set_patrol_target(&mut self, i: usize, target: Pos) {
        if let Some(r) = self.raider_mut(i) {
            r.patrol_target = Some(target);
            r.patrolling = true;
        }
    }

    pub fn raider_set_patrol_leader(&mut self, i: usize, leader: bool) {
        if let Some(r) = self.raider_mut(i) {
            r.patrol_leader = leader;
            r.patrolling = true;
        }
    }

    pub fn raider_find_patrol_target(&mut self, i: usize) {
        let r = &mut self.entities[i].random;
        let dx = -500 + r.next_int(1000);
        let dz = -500 + r.next_int(1000);
        let p = self.entities[i].block_pos();
        self.raider_set_patrol_target(i, Pos::new(p.x + dx, p.y, p.z + dz));
    }
}

fn enchant_spawned_equipment(sim: &mut Sim, i: usize, slot: Slot, chance: f32, special: f32) {
    if sim.living(i).item(slot).is_none() {
        return;
    }
    if sim.random.next_float() < chance * special {
        sim.mob_enchant_from_provider(i, slot, "minecraft:mob_spawn_equipment", special, Rng::Level);
    }
}

pub(super) fn populate_default_equipment_enchantments(sim: &mut Sim, i: usize, pillager: bool) {
    let p = sim.entities[i].block_pos();
    let special = sim.special_multiplier(p);
    enchant_spawned_equipment(sim, i, Slot::MainHand, 0.25, special);
    if pillager {
        if sim.random.next_int(300) == 0 && sim.living(i).item(Slot::MainHand).is_some_and(|s| s.item == "minecraft:crossbow")
        {
            sim.mob_enchant_from_provider(i, Slot::MainHand, "minecraft:pillager_spawn_crossbow", special, Rng::Level);
        }
    }
    for slot in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head] {
        enchant_spawned_equipment(sim, i, slot, 0.5, special);
    }
}

pub(crate) fn ominous_banner(sim: &Sim) -> Stack {
    let mut st = sim.stack_of("minecraft:white_banner");
    // `Raid.getOminousBannerTemplate`, written out by hand.
    st.components = Some(
        "{\"minecraft:banner_patterns\":[{color:\"cyan\",pattern:\"minecraft:rhombus\"},{color:\"light_gray\",pattern:\"minecraft:stripe_bottom\"},{color:\"gray\",pattern:\"minecraft:stripe_center\"},{color:\"light_gray\",pattern:\"minecraft:border\"},{color:\"black\",pattern:\"minecraft:stripe_middle\"},{color:\"light_gray\",pattern:\"minecraft:half_horizontal\"},{color:\"light_gray\",pattern:\"minecraft:circle\"},{color:\"black\",pattern:\"minecraft:border\"}],\"minecraft:item_name\":{translate:\"block.minecraft.ominous_banner\"},\"minecraft:rarity\":\"uncommon\",\"minecraft:tooltip_display\":{hidden_components:[\"minecraft:banner_patterns\"]}}"
            .to_string(),
    );
    st
}

pub(super) fn raider_finalize_spawn(sim: &mut Sim, i: usize, reason: SpawnReason, can_be_leader: bool) {
    let witch = sim.living(i).id == "minecraft:witch";
    let can_join = !witch || reason != SpawnReason::Natural;
    if let Some(r) = sim.raider_mut(i) {
        r.can_join_raid = can_join;
    }
    // As in the game, `can_be_leader` is tested after the draw.
    if !matches!(reason, SpawnReason::Patrol | SpawnReason::Event | SpawnReason::Structure)
        && sim.random.next_float() < 0.06
        && can_be_leader
        && let Some(r) = sim.raider_mut(i)
    {
        r.patrol_leader = true;
    }
    if sim.raider(i).is_some_and(|r| r.patrol_leader) {
        let banner = ominous_banner(sim);
        sim.living_mut(i).equipment[Slot::Head as usize] = Some(banner);
        sim.mob_mut(i).drop_chances[Slot::Head as usize] = 2.0;
    }
    if reason == SpawnReason::Patrol
        && let Some(r) = sim.raider_mut(i)
    {
        r.patrolling = true;
    }
    sim.mob_finalize_spawn(i, reason);
}

pub(super) fn raider_ai_step(sim: &mut Sim, i: usize) {
    if sim.is_alive(i)
        && let Some(r) = sim.raider(i).filter(|r| r.can_join_raid)
    {
        if r.raid.is_none() {
            if sim.game_time().is_multiple_of(20)
                && let Some(k) = sim.raid_key_at(sim.entities[i].block_pos())
                && sim.can_join_raid(i)
            {
                let wave = sim.raid(k).groups_spawned;
                sim.raid_join(k, wave, i);
            }
        } else if sim.mob_target(i).is_some_and(|t| sim.is_player(t) || sim.living(t).id == "minecraft:iron_golem") {
            sim.living_mut(i).no_action_time = 0;
        }
    }
    sim.living_mut(i).no_action_time += 2;
}

pub(super) fn raider_removes_when_far_away(sim: &Sim, i: usize, dist_sqr: f64) -> bool {
    sim.raider(i).is_none_or(|r| r.raid.is_none() && (!r.patrolling || dist_sqr > 16384.0))
}

pub(super) fn raider_requires_custom_persistence(sim: &Sim, i: usize) -> bool {
    sim.raider(i).is_some_and(|r| r.raid.is_some())
}

fn is_ominous_banner(sim: &Sim, stack: Option<&Stack>) -> bool {
    stack.is_some_and(|s| {
        s.item == "minecraft:white_banner"
            && s.count == 1
            && crate::mob::inventory::same_item_same_components(s, &ominous_banner(sim))
    })
}

pub(super) fn raider_pick_up_item(sim: &mut Sim, i: usize, item: usize) {
    let crate::EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
    let stack = stack.clone();
    let raid = sim.raider(i).and_then(|r| Some((r.raid?, r.wave)));
    let leaderless = raid.filter(|&(k, wave)| sim.raid(k).active && sim.raid(k).leader(wave).is_none());
    let Some((k, wave)) = leaderless.filter(|_| is_ominous_banner(sim, Some(&stack))) else {
        sim.mob_pick_up_item_default(i, item);
        return;
    };
    let uid = sim.entities[item].uid;
    if let Some(current) = sim.living(i).item(Slot::Head).cloned() {
        let chance = sim.mob(i).drop_chances[Slot::Head as usize];
        if (sim.entities[i].random.next_float() - 0.1).max(0.0) < chance {
            sim.mob_spawn_at_location(i, current, 0.0);
        }
    }
    sim.mob_set_item_slot(i, Slot::Head, Some(stack));
    if let Some(j) = sim.index_of(uid) {
        sim.entities[j].alive = false;
    }
    sim.raid_set_leader(k, wave, i);
    sim.raider_set_patrol_leader(i, true);
}

pub(super) fn raider_loot_data(sim: &Sim, i: usize) -> Option<serde_json::Value> {
    let r = sim.raider(i)?;
    let captain = r.patrol_leader && is_ominous_banner(sim, sim.living(i).item(Slot::Head));
    let has_raid = r.raid.is_some() || sim.is_raided(sim.entities[i].block_pos());
    Some(serde_json::json!({
        "minecraft:type_specific/raider": { "has_raid": has_raid, "is_captain": captain }
    }))
}

impl Sim {
    pub(crate) fn raider_apply_raid_buffs(&mut self, i: usize, k: usize, wave: i32) {
        let vindicator = match self.living(i).id.as_str() {
            "minecraft:vindicator" => true,
            "minecraft:pillager" => false,
            _ => return,
        };
        let enchant = self.entities[i].random.next_float() <= self.raid(k).enchant_odds();
        let normal = crate::raid::num_groups(2);
        let provider = match (vindicator, enchant) {
            (true, true) if wave > normal => Some("minecraft:raid/vindicator_post_wave_5"),
            (true, true) => Some("minecraft:raid/vindicator"),
            (false, true) if wave > normal => Some("minecraft:raid/pillager_post_wave_5"),
            (false, true) if wave > crate::raid::num_groups(1) => Some("minecraft:raid/pillager_post_wave_3"),
            _ => None,
        };
        if !vindicator && provider.is_none() {
            return;
        }
        let mut weapon = self.stack_of(if vindicator { "minecraft:iron_axe" } else { "minecraft:crossbow" });
        if let Some(provider) = provider {
            let p = self.entities[i].block_pos();
            let special = self.special_multiplier(p);
            self.ench_from_provider(&mut weapon, provider, special, Rng::Entity(i), p);
        }
        self.mob_set_item_slot(i, Slot::MainHand, Some(weapon));
    }
}

/// The classes that implement `Enemy`.
pub(crate) fn is_enemy(sim: &Sim, j: usize) -> bool {
    ["Monster", "Slime", "MagmaCube", "Ghast", "Phantom", "Shulker", "Hoglin", "EnderDragon"]
        .iter()
        .any(|c| sim.entity_is_class(j, c))
}

#[derive(Clone, Debug)]
pub struct LongDistancePatrolGoal {
    pub speed_modifier: f64,
    pub leader_speed_modifier: f64,
    /// A game time.
    pub cooldown_until: i64,
}

impl LongDistancePatrolGoal {
    pub fn new(speed_modifier: f64, leader_speed_modifier: f64) -> LongDistancePatrolGoal {
        LongDistancePatrolGoal { speed_modifier, leader_speed_modifier, cooldown_until: -1 }
    }

    fn companions(sim: &Sim, me: usize) -> Vec<usize> {
        let area = inflate(&sim.entities[me].aabb(), 16.0, 16.0, 16.0);
        let mut found = sim.living_in(&area, EntityFilter::Class("PatrollingMonster"));
        found.retain(|&j| j != me && !sim.mob_kind(j).has_active_raid(sim, j));
        found
    }

    fn move_randomly(&self, sim: &mut Sim, me: usize) -> bool {
        let r = &mut sim.entities[me].random;
        let dx = -8 + r.next_int(16);
        let dz = -8 + r.next_int(16);
        let p = sim.entities[me].block_pos();
        let to = motion_blocking_no_leaves(sim, Pos::new(p.x + dx, p.y, p.z + dz));
        sim.mob_move_to(me, [to.x as f64, to.y as f64, to.z as f64], self.speed_modifier)
    }
}

impl Goal for LongDistancePatrolGoal {
    goal_basics!("LongDistancePatrolGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let cooling = (sim.game_time() as i64) < self.cooldown_until;
        let Some(r) = sim.raider(me) else { return false };
        r.patrolling
            && sim.mob_target(me).is_none()
            && !sim.mob_has_controlling_passenger(me)
            && r.patrol_target.is_some()
            && !cooling
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(r) = sim.raider(me).cloned() else { return };
        let leader = r.patrol_leader;
        if !sim.mob_nav_done(me) {
            return;
        }
        let companions = LongDistancePatrolGoal::companions(sim, me);
        let Some(target) = r.patrol_target else { return };
        let pos = sim.entities[me].pos;
        let center = [target.x as f64 + 0.5, target.y as f64 + 0.5, target.z as f64 + 0.5];
        let close = crate::mob::util::dist_sqr(center, pos) < 100.0;
        if r.patrolling && companions.is_empty() {
            if let Some(r) = sim.raider_mut(me) {
                r.patrolling = false;
            }
        } else if leader && close {
            sim.raider_find_patrol_target(me);
        } else {
            let t = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
            // `Vec3.yRot(90)`: the angle is in radians, as in the game, and the turn is computed in floats.
            let d = [pos[0] - t[0], pos[1] - t[1], pos[2] - t[2]];
            let (c, s) = (cos(90.0) as f64, sin(90.0) as f64);
            let rot = [d[0] * c + d[2] * s, d[1], d[2] * c - d[0] * s];
            let lt = [rot[0] * 0.4 + t[0], rot[1] * 0.4 + t[1], rot[2] * 0.4 + t[2]];
            let v = [lt[0] - pos[0], lt[1] - pos[1], lt[2] - pos[2]];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let n = if len < 1.0e-5 { [0.0; 3] } else { [v[0] / len, v[1] / len, v[2] / len] };
            let mt = [n[0] * 10.0 + pos[0], n[1] * 10.0 + pos[1], n[2] * 10.0 + pos[2]];
            let path_target = motion_blocking_no_leaves(sim, crate::path::containing(mt[0], mt[1], mt[2]));
            let speed = if leader { self.leader_speed_modifier } else { self.speed_modifier };
            let at = [path_target.x as f64, path_target.y as f64, path_target.z as f64];
            if !sim.mob_move_to(me, at, speed) {
                self.move_randomly(sim, me);
                self.cooldown_until = sim.game_time() as i64 + 200;
            } else if leader {
                for c in companions {
                    sim.raider_set_patrol_target(c, path_target);
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct HoldGroundAttackGoal {
    pub hostile_radius_sqr: f32,
}

impl HoldGroundAttackGoal {
    pub fn new(hostile_radius: f32) -> HoldGroundAttackGoal {
        HoldGroundAttackGoal { hostile_radius_sqr: hostile_radius * hostile_radius }
    }

    fn nearby_raiders(sim: &mut Sim, me: usize) -> Vec<usize> {
        let t = Targeting::non_combat().range(8.0).ignore_line_of_sight().ignore_invisibility_testing();
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        sim.nearby_targeted(EntityFilter::Class("Raider"), &t, me, &area)
    }
}

impl Goal for HoldGroundAttackGoal {
    goal_basics!("HoldGroundAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let by_player = sim.living(me).last_hurt_by_mob.and_then(|u| sim.met(u)).is_some_and(|j| sim.is_player(j));
        sim.raider(me).is_some_and(|r| r.raid.is_none() && r.patrolling)
            && sim.mob_target(me).is_some()
            && !sim.mob(me).aggressive
            && !by_player
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        let target = sim.mob_target(me);
        for j in HoldGroundAttackGoal::nearby_raiders(sim, me) {
            sim.mob_set_target(j, target);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = sim.mob_target(me) {
            for j in HoldGroundAttackGoal::nearby_raiders(sim, me) {
                sim.mob_set_target(j, Some(t));
                sim.mob_mut(j).aggressive = true;
            }
            sim.mob_mut(me).aggressive = true;
        }
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        if sim.dist_sqr_between(me, t) > self.hostile_radius_sqr as f64 {
            sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
            if sim.entities[me].random.next_int(50) == 0 {
                let kind = sim.mob_kind(me);
                if kind.has_ambient_sound(sim, me) {
                    sim.voice_pitch(me);
                }
            }
        } else {
            sim.mob_mut(me).aggressive = true;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ObtainRaidLeaderBannerGoal {
    /// The game time until which each item is not tried again.
    unreachable: Vec<(u64, i64)>,
    /// While `shared`, the same object as the path the navigation walks.
    path: Option<Path>,
    shared: bool,
    banner: Option<u64>,
}

impl ObtainRaidLeaderBannerGoal {
    fn cannot_pick_up(sim: &Sim, me: usize) -> bool {
        let Some((k, wave)) = sim.raider(me).and_then(|r| Some((r.raid?, r.wave))) else { return true };
        let raid = sim.raid(k);
        !raid.active
            || raid.is_over()
            || matches!(sim.living(me).id.as_str(), "minecraft:witch" | "minecraft:ravager")
            || is_ominous_banner(sim, sim.living(me).item(Slot::Head))
            || raid.leader(wave).and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_alive(j))
    }

    /// Copies how far the navigation has walked the shared path.
    fn follow(&mut self, sim: &Sim, me: usize) {
        let walked = sim.mob(me).nav.as_ref().and_then(|n| n.path());
        if self.shared
            && let (Some(mine), Some(walked)) = (&self.path, walked)
            && walked.same_as(Some(mine))
        {
            self.path = Some(walked.clone());
        }
    }
}

impl Goal for ObtainRaidLeaderBannerGoal {
    goal_basics!("ObtainRaidLeaderBannerGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ObtainRaidLeaderBannerGoal::cannot_pick_up(sim, me) {
            return false;
        }
        let range = sim.living(me).attributes.value("minecraft:follow_range");
        let area = inflate(&sim.entities[me].aabb(), range, 8.0, range);
        let now = sim.game_time() as i64;
        let mut cache = Vec::new();
        for j in sim.entities_in(&area, |e| {
            e.alive && matches!(&e.kind, crate::EntityKind::Item { pickup_delay, .. } if *pickup_delay <= 0)
        }) {
            let crate::EntityKind::Item { stack, .. } = &sim.entities[j].kind else { continue };
            if !is_ominous_banner(sim, Some(stack)) {
                continue;
            }
            let uid = sim.entities[j].uid;
            let until = self.unreachable.iter().find(|(u, _)| *u == uid).map_or(i64::MIN, |c| c.1);
            if now < until {
                cache.push((uid, until));
                continue;
            }
            if let Some(path) = sim.mob_create_path_to(me, j, 1).filter(|p| p.can_reach()) {
                self.path = Some(path);
                self.banner = Some(uid);
                return true;
            }
            cache.push((uid, now + 600));
        }
        self.unreachable = cache;
        false
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.follow(sim, me);
        self.path.as_ref().is_some_and(|p| !p.is_done())
            && self.banner.is_some_and(|u| sim.index_of(u).is_some())
            && !ObtainRaidLeaderBannerGoal::cannot_pick_up(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        // `moveTo` keeps its own path when the new one is the same.
        let walked = sim.mob(me).nav.as_ref().and_then(|n| n.path());
        self.shared = !self.path.as_ref().is_some_and(|p| p.same_as(walked));
        sim.mob_move_to_path(me, self.path.clone(), 1.15f32 as f64);
        if self.shared
            && let Some(walked) = sim.mob(me).nav.as_ref().and_then(|n| n.path())
        {
            self.path = Some(walked.clone());
        }
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.path = None;
        self.banner = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.follow(sim, me);
        if let Some(j) = self.banner.and_then(|u| sim.index_of(u))
            && sim.closer_than(j, me, 1.414)
        {
            sim.mob_kind(me).pick_up_item(sim, me, j);
        }
    }
}

#[derive(Clone, Debug)]
pub struct RaiderCelebration;

impl Goal for RaiderCelebration {
    goal_basics!("RaiderCelebration");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.is_alive(me)
            && sim.mob_target(me).is_none()
            && sim.raider(me).and_then(|r| r.raid).is_some_and(|k| sim.raid(k).is_loss())
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(r) = sim.raider_mut(me) {
            r.celebrating = true;
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(r) = sim.raider_mut(me) {
            r.celebrating = false;
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !sim.living(me).silent && sim.entities[me].random.next_int(adjusted_tick_delay(false, 100)) == 0 {
            sim.voice_pitch(me);
        }
        if sim.entities[me].vehicle.is_none()
            && sim.entities[me].random.next_int(adjusted_tick_delay(false, 50)) == 0
        {
            sim.mob_jump(me);
        }
    }
}

#[derive(Clone, Debug)]
pub struct RaiderMoveThroughVillageGoal {
    speed_modifier: f64,
    poi: Pos,
    visited: Vec<Pos>,
    distance_to_poi: i32,
    stuck: bool,
}

impl RaiderMoveThroughVillageGoal {
    pub fn new(speed_modifier: f64, distance_to_poi: i32) -> RaiderMoveThroughVillageGoal {
        RaiderMoveThroughVillageGoal {
            speed_modifier,
            poi: Pos::new(0, 0, 0),
            visited: Vec::new(),
            distance_to_poi,
            stuck: false,
        }
    }
}

impl Goal for RaiderMoveThroughVillageGoal {
    goal_basics!("RaiderMoveThroughVillageGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.visited.len() > 2 {
            self.visited.remove(0);
        }
        let raid = sim.raider(me).and_then(|r| r.raid);
        if !raid.is_some_and(|k| sim.raid(k).active && !sim.raid(k).is_over()) {
            return false;
        }
        let at = sim.entities[me].block_pos();
        let visited = &self.visited;
        let home = sim.poi_get_random(
            |t| t == PoiType::Home,
            |_, p| !visited.contains(&p),
            Occupancy::Any,
            at,
            48,
            PoiRandom::Entity(me),
        );
        let Some(home) = home else { return false };
        self.poi = home;
        sim.mob_target(me).is_none()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = &sim.entities[me];
        let reach = (e.size().0 + self.distance_to_poi as f32) as f64;
        !sim.mob_nav_done(me)
            && sim.mob_target(me).is_none()
            && !closer_to_center_than(self.poi, e.pos, reach)
            && !self.stuck
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.living_mut(me).no_action_time = 0;
        let to = [self.poi.x as f64, self.poi.y as f64, self.poi.z as f64];
        sim.mob_move_to(me, to, self.speed_modifier);
        self.stuck = false;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if closer_to_center_than(self.poi, sim.entities[me].pos, self.distance_to_poi as f64) {
            self.visited.push(self.poi);
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !sim.mob_nav_done(me) {
            return;
        }
        let to = [self.poi.x as f64 + 0.5, self.poi.y as f64, self.poi.z as f64 + 0.5];
        let tenth = (std::f64::consts::PI / 10.0) as f32 as f64;
        let next = sim
            .mob_default_random_pos_towards(me, 16, 7, to, tenth)
            .or_else(|| sim.mob_default_random_pos_towards(me, 8, 7, to, std::f32::consts::FRAC_PI_2 as f64));
        match next {
            Some(p) => {
                sim.mob_move_to(me, p, self.speed_modifier);
            }
            None => self.stuck = true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VindicatorBreakDoorGoal {
    pub base: BreakDoorGoal,
}

impl VindicatorBreakDoorGoal {
    pub fn new() -> VindicatorBreakDoorGoal {
        VindicatorBreakDoorGoal { base: BreakDoorGoal::with_time(6, |d| d == 2 || d == 3) }
    }
}

impl Goal for VindicatorBreakDoorGoal {
    goal_basics!("VindicatorBreakDoorGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_kind(me).has_active_raid(sim, me)
            && sim.entities[me].random.next_int(crate::mob::util::reduced_tick_delay(10)) == 0
            && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_kind(me).has_active_raid(sim, me) && self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.living_mut(me).no_action_time = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

#[derive(Clone, Debug)]
pub struct RaiderOpenDoorGoal {
    pub base: OpenDoorGoal,
}

impl RaiderOpenDoorGoal {
    pub fn new() -> RaiderOpenDoorGoal {
        RaiderOpenDoorGoal { base: OpenDoorGoal::new(false) }
    }
}

impl Goal for RaiderOpenDoorGoal {
    goal_basics!("RaiderOpenDoorGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && sim.mob_kind(me).has_active_raid(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

pub(super) fn register_raider_goals(sim: &mut Sim, i: usize) {
    let g = &mut sim.mob_mut(i).goals;
    g.add(4, LongDistancePatrolGoal::new(0.7, 0.595));
    g.add(1, ObtainRaidLeaderBannerGoal::default());
    g.add(3, crate::mob::goals::PathfindToRaidGoal::new());
    g.add(4, RaiderMoveThroughVillageGoal::new(1.05f32 as f64, 1));
    g.add(5, RaiderCelebration);
}

pub(super) fn illager_can_attack(sim: &Sim, target: usize) -> bool {
    !(sim.entity_is_class(target, "AbstractVillager") && sim.living(target).is_baby())
}

/// `Level.getHeightmapPos` for `MOTION_BLOCKING_NO_LEAVES`.
pub(super) fn motion_blocking_no_leaves(sim: &Sim, pos: Pos) -> Pos {
    let mut y = sim.max_y();
    while y >= sim.min_y() {
        let p = Pos::new(pos.x, y, pos.z);
        let s = sim.get(p);
        let blocks = sim.p.has_flag(s, rdk_core::data::flags::SOLID)
            && !sim.id_is(s, "minecraft:cobweb")
            && !sim.id_is(s, "minecraft:bamboo_sapling");
        let leaves = sim.p.info(s).has_tag("minecraft:leaves");
        if (blocks || sim.fluid_at(p).is_some()) && !leaves {
            return Pos::new(pos.x, y + 1, pos.z);
        }
        y -= 1;
    }
    Pos::new(pos.x, sim.min_y(), pos.z)
}

/// `Raider.hurtServer` also updates the raid's boss bar, which the simulator does not keep.
pub(super) fn raider_hurt(sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
    sim.living_hurt_server(i, src, amount)
}
