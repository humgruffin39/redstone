//! `Pillager` and `Vindicator`: the illagers that fight with a crossbow and an axe.

use super::raider::{
    HoldGroundAttackGoal, RaidOnlyGoal, RaiderOpenDoorGoal, drop_preserved_equipment, illager_can_attack,
    perform_crossbow_attack, populate_default_equipment_enchantments, raider_finalize_spawn, raider_hurt,
    raider_no_action_time, raider_removes_when_far_away, register_raider_goals,
};
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    RandomStrollGoal, RangedCrossbowAttackGoal,
};
use crate::mob::{EntityFilter, MobExt, MobKind, SpawnReason};
use rdk_core::Pos;

/// `minecraft:pillager`.
#[derive(Debug)]
pub struct Pillager;

/// `minecraft:vindicator`.
#[derive(Debug)]
pub struct Vindicator;

/// `AbstractIllager.considersEntityAsAlly`: with no teams, any `#illager_friends`.
pub(super) fn illager_ally(sim: &Sim, other: usize) -> bool {
    sim.is_living(other) && crate::living::type_in_tag(&sim.living(other).id, "minecraft:illager_friends")
}

/// `Raider.registerGoals`, then the illagers' first goals: `FloatGoal` and fleeing creakings.
fn illager_start_goals(sim: &mut Sim, i: usize, avoid_walk: f64, avoid_sprint: f64) {
    register_raider_goals(sim, i);
    let float = FloatGoal::new(sim, i);
    let m = sim.mob_mut(i);
    m.goals.add(0, float);
    m.goals.add(1, AvoidEntityGoal::new(EntityFilter::Type("minecraft:creaking"), 8.0, avoid_walk, avoid_sprint));
}

impl MobKind for Pillager {
    /// `Pillager.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        illager_start_goals(sim, i, 1.0, 1.2);
        let m = sim.mob_mut(i);
        m.goals.add(2, HoldGroundAttackGoal::new(10.0));
        m.goals.add(3, RangedCrossbowAttackGoal::new(1.0, 8.0));
        m.goals.add(8, RandomStrollGoal::new(0.6));
        m.goals.add(9, LookAtPlayerGoal::with(EntityFilter::Player, 15.0, 1.0, false));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 15.0));
        m.targets.add(1, HurtByTargetGoal::new(vec!["Raider"]).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), false));
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), true));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    /// `Pillager.finalizeSpawn`: a crossbow, its enchanting draws, then `Raider`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let crossbow = sim.stack_of("minecraft:crossbow");
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(crossbow);
        populate_default_equipment_enchantments(sim, i, true);
        raider_finalize_spawn(sim, i, reason, true);
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        raider_no_action_time(sim, i);
    }

    /// `Pillager.getWalkTargetValue`: anywhere is as good.
    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }

    fn can_attack(&self, sim: &Sim, _i: usize, target: usize) -> bool {
        illager_can_attack(sim, target)
    }

    fn considers_entity_as_ally(&self, sim: &Sim, _i: usize, other: usize) -> bool {
        illager_ally(sim, other)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }

    /// `Pillager.performRangedAttack`: `performCrossbowAttack(this, 1.6F)`.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, _target: usize, _power: f32) {
        perform_crossbow_attack(sim, i, 1.6);
    }

    fn set_charging_crossbow(&self, sim: &mut Sim, i: usize, charging: bool) {
        if let Some(r) = sim.raider_mut(i) {
            r.charging_crossbow = charging;
        }
    }

    fn drop_custom_death_loot(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        drop_preserved_equipment(sim, i);
        let p = sim.entities[i].block_pos();
        sim.note(p, "a pillager's inventory (`pickUpItem` for a raid's banners) is not copied");
    }
}

/// `Vindicator.VindicatorJohnnyAttackGoal`: a vindicator named Johnny goes for any living thing
/// it can see and reach (bar armor stands, which are not `attackable`).
#[derive(Clone, Debug)]
pub struct VindicatorJohnnyAttackGoal {
    pub base: NearestAttackableTargetGoal,
}

impl VindicatorJohnnyAttackGoal {
    fn new() -> VindicatorJohnnyAttackGoal {
        let attackable: crate::mob::sensing::TargetSelector = |sim, _, j| sim.living(j).id != "minecraft:armor_stand";
        VindicatorJohnnyAttackGoal {
            base: NearestAttackableTargetGoal::with(EntityFilter::Living, 0, true, true, Some(attackable)),
        }
    }
}

impl Goal for VindicatorJohnnyAttackGoal {
    goal_basics!("VindicatorJohnnyAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.raider(me).is_some_and(|r| r.johnny) && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.living_mut(me).no_action_time = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

impl Sim {
    /// `Vindicator.setCustomName(Component.literal("Johnny"))`: the vindicator turns on anyone.
    /// The simulator keeps no names, so this is the one name it copies.
    pub fn vindicator_name_johnny(&mut self, uid: u64) {
        let Some(i) = self.index_of(uid) else { return };
        if self.living(i).id != "minecraft:vindicator" {
            return;
        }
        if let Some(r) = self.raider_mut(i) {
            r.johnny = true;
        }
    }
}

impl MobKind for Vindicator {
    /// `Vindicator.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        illager_start_goals(sim, i, 1.0, 1.2);
        let m = sim.mob_mut(i);
        // `VindicatorBreakDoorGoal.canUse` asks for a raid first (its `nextInt` comes after).
        m.goals.add(2, RaidOnlyGoal::new("VindicatorBreakDoorGoal", Flags::MOVE));
        m.goals.add(3, RaiderOpenDoorGoal::new());
        m.goals.add(4, HoldGroundAttackGoal::new(10.0));
        m.goals.add(5, MeleeAttackGoal::new(1.0, false));
        m.targets.add(1, HurtByTargetGoal::new(vec!["Raider"]).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), true));
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), true));
        m.targets.add(4, VindicatorJohnnyAttackGoal::new());
        m.goals.add(8, RandomStrollGoal::new(0.6));
        m.goals.add(9, LookAtPlayerGoal::with(EntityFilter::Player, 3.0, 1.0, false));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    /// `Vindicator.finalizeSpawn`: `Raider`'s first, then doors, the iron axe (with no raid) and
    /// its enchanting draws.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        raider_finalize_spawn(sim, i, reason, true);
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_open_doors(true);
        }
        let axe = sim.stack_of("minecraft:iron_axe");
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(axe);
        populate_default_equipment_enchantments(sim, i, false);
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        raider_no_action_time(sim, i);
    }

    /// `Vindicator.customServerAiStep`: doors open only in a raid.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        if !sim.mob(i).no_ai
            && let Some(n) = sim.mob_mut(i).nav.as_mut()
        {
            // `setCanOpenDoors(this.isRaided())`: never raided here.
            n.set_can_open_doors(false);
        }
    }

    fn can_attack(&self, sim: &Sim, _i: usize, target: usize) -> bool {
        illager_can_attack(sim, target)
    }

    fn considers_entity_as_ally(&self, sim: &Sim, _i: usize, other: usize) -> bool {
        illager_ally(sim, other)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }

    fn drop_custom_death_loot(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        drop_preserved_equipment(sim, i);
    }
}
