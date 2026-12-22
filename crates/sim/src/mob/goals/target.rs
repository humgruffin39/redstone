//! The target selector's goals: `TargetGoal`, `NearestAttackableTargetGoal`, `HurtByTargetGoal`,
//! `ResetUniversalAngerTargetGoal`.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, TargetSelector, Targeting, inflate};
use crate::mob::util::reduced_tick_delay;

/// `TargetGoal`'s state, which the target goals keep and share.
#[derive(Clone, Debug)]
pub struct TargetGoal {
    pub must_see: bool,
    pub must_reach: bool,
    reach_cache: i32,
    reach_cache_time: i32,
    unseen_ticks: i32,
    /// `targetMob`.
    pub target_mob: Option<u64>,
    pub unseen_memory_ticks: i32,
}

impl TargetGoal {
    pub fn new(must_see: bool, must_reach: bool) -> TargetGoal {
        TargetGoal {
            must_see,
            must_reach,
            reach_cache: 0,
            reach_cache_time: 0,
            unseen_ticks: 0,
            target_mob: None,
            unseen_memory_ticks: 60,
        }
    }

    /// `getFollowDistance`.
    pub fn follow_distance(sim: &Sim, me: usize) -> f64 {
        sim.living(me).attributes.value("minecraft:follow_range")
    }

    /// `TargetGoal.canContinueToUse`.
    pub fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let target = sim.mob_target(me).or_else(|| self.target_mob.and_then(|u| sim.index_of(u)));
        let Some(t) = target else { return false };
        if !sim.can_attack(me, t) {
            return false;
        }
        if sim.same_team(me, t) {
            return false;
        }
        let within = TargetGoal::follow_distance(sim, me);
        if sim.dist_sqr_between(me, t) > within * within {
            return false;
        }
        if self.must_see {
            if sim.mob_has_line_of_sight(me, t) {
                self.unseen_ticks = 0;
            } else {
                self.unseen_ticks += 1;
                if self.unseen_ticks > reduced_tick_delay(self.unseen_memory_ticks) {
                    return false;
                }
            }
        }
        sim.mob_set_target(me, Some(t));
        true
    }

    /// `TargetGoal.start`.
    pub fn start(&mut self) {
        self.reach_cache = 0;
        self.reach_cache_time = 0;
        self.unseen_ticks = 0;
    }

    /// `TargetGoal.stop`.
    pub fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_set_target(me, None);
        self.target_mob = None;
    }

    /// `TargetGoal.canAttack(target, conditions)`.
    pub fn can_attack(&mut self, sim: &mut Sim, me: usize, target: Option<usize>, t: &Targeting) -> bool {
        let Some(target) = target else { return false };
        if !sim.targeting_test(t, Some(me), target) {
            return false;
        }
        if !sim.mob_within_home(me, sim.entities[target].block_pos()) {
            return false;
        }
        if self.must_reach {
            self.reach_cache_time -= 1;
            if self.reach_cache_time <= 0 {
                self.reach_cache = 0;
            }
            if self.reach_cache == 0 {
                self.reach_cache = if self.can_reach(sim, me, target) { 1 } else { 2 };
            }
            if self.reach_cache == 2 {
                return false;
            }
        }
        true
    }

    /// `canReach`.
    fn can_reach(&mut self, sim: &mut Sim, me: usize, target: usize) -> bool {
        // RANDOM: `reducedTickDelay(10 + this.mob.getRandom().nextInt(5))`.
        self.reach_cache_time = reduced_tick_delay(10 + sim.entities[me].random.next_int(5));
        let Some(path) = sim.mob_create_path_to(me, target, 0) else { return false };
        let Some(last) = path.end_node() else { return false };
        let tb = sim.entities[target].block_pos();
        let (xx, zz) = (last.x - tb.x, last.z - tb.z);
        (xx * xx + zz * zz) as f64 <= 2.25
    }
}

/// `NearestAttackableTargetGoal`: now and then, the nearest entity of a class (or player) it
/// may attack within its follow range.
#[derive(Clone, Debug)]
pub struct NearestAttackableTargetGoal {
    pub base: TargetGoal,
    pub target_type: EntityFilter,
    pub random_interval: i32,
    pub target: Option<u64>,
    pub selector: Option<TargetSelector>,
    /// `getTargetSearchArea` where it is not the follow range every way: how far on each axis.
    pub search_area: Option<fn(&Sim, usize, f64) -> [f64; 3]>,
}

impl NearestAttackableTargetGoal {
    /// `new NearestAttackableTargetGoal(mob, type, mustSee)`.
    pub fn new(target_type: EntityFilter, must_see: bool) -> NearestAttackableTargetGoal {
        NearestAttackableTargetGoal::with(target_type, 10, must_see, false, None)
    }

    /// `new NearestAttackableTargetGoal(mob, type, randomInterval, mustSee, mustReach, selector)`.
    pub fn with(
        target_type: EntityFilter,
        random_interval: i32,
        must_see: bool,
        must_reach: bool,
        selector: Option<TargetSelector>,
    ) -> NearestAttackableTargetGoal {
        NearestAttackableTargetGoal {
            base: TargetGoal::new(must_see, must_reach),
            target_type,
            random_interval: reduced_tick_delay(random_interval),
            target: None,
            selector,
            search_area: None,
        }
    }

    /// `getTargetConditions`: for combat, within the follow range.
    pub(crate) fn conditions(&self, sim: &Sim, me: usize) -> Targeting {
        let mut t = Targeting::combat().range(TargetGoal::follow_distance(sim, me));
        t.selector = self.selector;
        t
    }

    /// `findTarget`.
    pub(crate) fn find_target(&mut self, sim: &mut Sim, me: usize) {
        let t = self.conditions(sim, me);
        let p = sim.entities[me].pos;
        let at = [p[0], sim.eye_y(me), p[2]];
        let found = if self.target_type == EntityFilter::Player {
            sim.nearest_player_targeted(&t, Some(me), at)
        } else {
            let d = TargetGoal::follow_distance(sim, me);
            let [x, y, z] = self.search_area.map_or([d; 3], |area| area(sim, me, d));
            let area = inflate(&sim.entities[me].aabb(), x, y, z);
            let list = sim.living_in(&area, self.target_type);
            sim.nearest_of(list, &t, Some(me), at)
        };
        self.target = found.map(|j| sim.entities[j].uid);
    }
}

impl Goal for NearestAttackableTargetGoal {
    goal_basics!("NearestAttackableTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `this.mob.getRandom().nextInt(this.randomInterval) != 0`.
        if self.random_interval > 0 && sim.entities[me].random.next_int(self.random_interval) != 0 {
            return false;
        }
        self.find_target(sim, me);
        self.target.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.target.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `HurtByTargetGoal`: targets whoever hurt it last, and may alert others of its class.
#[derive(Clone, Debug)]
pub struct HurtByTargetGoal {
    pub base: TargetGoal,
    alert_same_type: bool,
    timestamp: u32,
    /// `toIgnoreDamage`: classes whose damage it ignores.
    pub to_ignore_damage: Vec<&'static str>,
    /// `toIgnoreAlert`: types it does not alert.
    pub to_ignore_alert: Option<Vec<&'static str>>,
}

impl HurtByTargetGoal {
    pub fn new(to_ignore_damage: Vec<&'static str>) -> HurtByTargetGoal {
        HurtByTargetGoal {
            base: TargetGoal::new(true, false),
            alert_same_type: false,
            timestamp: 0,
            to_ignore_damage,
            to_ignore_alert: None,
        }
    }

    /// `setAlertOthers(exceptTheseTypes)`.
    pub fn set_alert_others(mut self, except: Vec<&'static str>) -> HurtByTargetGoal {
        self.alert_same_type = true;
        self.to_ignore_alert = Some(except);
        self
    }

    /// `alertOthers`.
    fn alert_others(&self, sim: &mut Sim, me: usize) {
        let within = TargetGoal::follow_distance(sim, me);
        let p = sim.entities[me].pos;
        let unit = [p[0], p[1], p[2], p[0] + 1.0, p[1] + 1.0, p[2] + 1.0];
        let area = inflate(&unit, within, 10.0, within);
        // `getEntitiesOfClass(this.mob.getClass(), ...)`: subclasses too.
        let own_class = sim.type_classes(sim.living(me).info.id).first().cloned();
        let nearby: Vec<usize> = sim
            .living_in(&area, EntityFilter::Living)
            .into_iter()
            .filter(|&o| match &own_class {
                Some(c) => sim.type_classes(sim.living(o).info.id).contains(c),
                None => sim.living(o).info.id == sim.living(me).info.id,
            })
            .collect();
        let hurt_by = sim.living(me).last_hurt_by_mob;
        for other in nearby {
            if other == me || sim.is_spectator(other) || sim.mob_target(other).is_some() {
                continue;
            }
            if sim.entity_is_class(me, "TamableAnimal") && sim.mob(me).owner != sim.mob(other).owner {
                continue;
            }
            if let Some(ignore) = &self.to_ignore_alert
                && ignore.contains(&sim.living(other).info.id)
            {
                continue;
            }
            let t = hurt_by.and_then(|u| sim.index_of(u));
            if t.is_some_and(|t| sim.is_allied_to(other, t)) {
                continue;
            }
            // `alertOther`, which a type's goal may override.
            let kind = sim.mob_kind(me);
            kind.alert_other(sim, me, other, t);
        }
    }
}

impl Goal for HurtByTargetGoal {
    goal_basics!("HurtByTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let l = sim.living(me);
        let timestamp = l.last_hurt_by_mob_time;
        let Some(by) = l.last_hurt_by_mob.and_then(|u| sim.index_of(u)) else { return false };
        if timestamp == self.timestamp {
            return false;
        }
        if sim.is_player(by) && sim.rule_on("universal_anger", false) {
            return false;
        }
        if self.to_ignore_damage.iter().any(|c| sim.entity_is_class(by, c)) {
            return false;
        }
        // `HURT_BY_TARGETING`: for combat, ignoring line of sight and invisibility.
        let t = Targeting::combat().ignore_line_of_sight().ignore_invisibility_testing();
        self.base.can_attack(sim, me, Some(by), &t)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let by = sim.living(me).last_hurt_by_mob.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, by);
        self.base.target_mob = sim.mob_target(me).map(|t| sim.entities[t].uid);
        self.timestamp = sim.living(me).last_hurt_by_mob_time;
        self.base.unseen_memory_ticks = 300;
        if self.alert_same_type {
            self.alert_others(sim, me);
        }
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `ResetUniversalAngerTargetGoal`: with universal anger on, a neutral mob hurt by a player
/// since it last looked forgets its target and is angry at everyone, and so may the others of
/// its class within its follow range.
#[derive(Clone, Debug)]
pub struct ResetUniversalAngerTargetGoal {
    pub alert_others_of_same_type: bool,
    last_hurt_by_player_timestamp: u32,
}

impl ResetUniversalAngerTargetGoal {
    /// `new ResetUniversalAngerTargetGoal(mob, alertOthersOfSameType)`.
    pub fn new(alert_others_of_same_type: bool) -> ResetUniversalAngerTargetGoal {
        ResetUniversalAngerTargetGoal { alert_others_of_same_type, last_hurt_by_player_timestamp: 0 }
    }

    /// `NeutralMob.forgetCurrentTargetAndRefreshUniversalAnger`.
    fn forget(sim: &mut Sim, j: usize) {
        sim.neutral_stop_being_angry(j);
        let kind = sim.mob_kind(j);
        kind.start_persistent_anger_timer(sim, j);
    }
}

impl Goal for ResetUniversalAngerTargetGoal {
    goal_basics!("ResetUniversalAngerTargetGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.rule_on("universal_anger", false) {
            return false;
        }
        // `wasHurtByPlayer`.
        let l = sim.living(me);
        let by_player = l.last_hurt_by_mob.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_player(j));
        by_player && l.last_hurt_by_mob_time > self.last_hurt_by_player_timestamp
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.last_hurt_by_player_timestamp = sim.living(me).last_hurt_by_mob_time;
        ResetUniversalAngerTargetGoal::forget(sim, me);
        if self.alert_others_of_same_type {
            let within = TargetGoal::follow_distance(sim, me);
            let p = sim.entities[me].pos;
            let cube = [p[0], p[1], p[2], p[0] + 1.0, p[1] + 1.0, p[2] + 1.0];
            let area = inflate(&cube, within, 10.0, within);
            let mut others = sim.living_in(&area, EntityFilter::Living);
            others.retain(|&j| j != me && sim.is_mob(j) && sim.same_class(me, j) && !sim.is_spectator(j));
            for j in others {
                ResetUniversalAngerTargetGoal::forget(sim, j);
            }
        }
    }
}
