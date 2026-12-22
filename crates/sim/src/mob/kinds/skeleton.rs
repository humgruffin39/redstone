//! `AbstractSkeleton` and its types `Skeleton`, `Stray`, `Bogged`, `Parched` and
//! `WitherSkeleton`: the bow or the sword by what is in hand, the arrows each type tips, a
//! skeleton freezing into a stray in powder snow, and shearing a bogged.

use super::zombie::turtle_baby_on_land;
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, EffectInstance, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FleeSunGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    RandomLookAroundGoal, RandomStrollGoal, RangedBowAttackGoal, RestrictSunGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, Selector, SpawnReason};
use crate::path::PathType;
use crate::world::Stack;
use std::any::Any;

/// Which skeleton a mob is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    Skeleton,
    Stray,
    Bogged,
    Parched,
    WitherSkeleton,
}

/// `minecraft:skeleton`.
#[derive(Debug)]
pub struct Skeleton;
/// `minecraft:stray`.
#[derive(Debug)]
pub struct Stray;
/// `minecraft:bogged`.
#[derive(Debug)]
pub struct Bogged;
/// `minecraft:parched`.
#[derive(Debug)]
pub struct Parched;
/// `minecraft:wither_skeleton`.
#[derive(Debug)]
pub struct WitherSkeleton;

/// What a skeleton keeps: a skeleton's freezing `ConversionTracker` (`FreezingTime`, whether
/// it is converting, `StrayConversionTime`) and whether a bogged is sheared.
#[derive(Clone, Debug, Default)]
pub struct SkeletonExt {
    pub freezing_time: i32,
    pub stray_converting: bool,
    pub stray_conversion_time: i32,
    pub sheared: bool,
}

impl MobExt for SkeletonExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &SkeletonExt {
    sim.mob_ext::<SkeletonExt>(i).expect("a skeleton")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut SkeletonExt {
    sim.mob_ext_mut::<SkeletonExt>(i).expect("a skeleton")
}

fn variant(sim: &Sim, i: usize) -> Variant {
    match sim.living(i).info.id {
        "minecraft:stray" => Variant::Stray,
        "minecraft:bogged" => Variant::Bogged,
        "minecraft:parched" => Variant::Parched,
        "minecraft:wither_skeleton" => Variant::WitherSkeleton,
        _ => Variant::Skeleton,
    }
}

/// `getHardAttackInterval` and `getAttackInterval`.
fn attack_intervals(v: Variant) -> (i32, i32) {
    match v {
        Variant::Bogged | Variant::Parched => (50, 70),
        _ => (20, 40),
    }
}

/// `AbstractSkeleton.meleeGoal`: a [`MeleeAttackGoal`] at 1.2 that raises the arms while it
/// runs.
#[derive(Clone, Debug)]
pub struct SkeletonMeleeGoal {
    pub base: MeleeAttackGoal,
}

impl Goal for SkeletonMeleeGoal {
    goal_basics!("MeleeAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.mob_mut(me).aggressive = true;
    }
    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
        sim.mob_mut(me).aggressive = false;
    }
    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me)
    }
}

/// Takes goal `T` out of the goal selector as it is after `removeGoal` (stopped if it ran),
/// to be put back later as the same object.
fn take_goal<T: Goal + Clone>(sim: &mut Sim, i: usize, name: &str) -> Option<T> {
    let found = sim.mob(i).goals.goals.iter().find(|g| g.goal.name() == name && g.goal.as_any().is::<T>());
    let (mut goal, running) = found.map(|g| (g.goal.as_any().downcast_ref::<T>().cloned(), g.running))?;
    sim.remove_goals(i, Selector::Goals, |g| g.name() == name && g.as_any().is::<T>());
    if running && let Some(g) = goal.as_mut() {
        // `removeGoal` stopped it; this copy was taken before.
        g.stop(sim, i);
    }
    goal
}

impl Sim {
    /// `AbstractSkeleton.reassessWeaponGoal`: the bow goal at priority 4 with the type's
    /// interval for a skeleton with a bow in its weapon hand, the melee goal otherwise.
    pub fn skeleton_reassess_weapon_goal(&mut self, i: usize) {
        let melee = take_goal::<SkeletonMeleeGoal>(self, i, "MeleeAttackGoal")
            .unwrap_or(SkeletonMeleeGoal { base: MeleeAttackGoal::new(1.2, false) });
        let bow = take_goal::<RangedBowAttackGoal>(self, i, "RangedBowAttackGoal")
            .unwrap_or_else(|| RangedBowAttackGoal::new(1.0, 20, 15.0));
        // `ProjectileUtil.getWeaponHoldingHand(this, Items.BOW)`.
        let l = self.living(i);
        let hand = if l.item(Slot::MainHand).is_some_and(|s| s.item == "minecraft:bow") { Slot::MainHand } else { Slot::OffHand };
        if l.item(hand).is_some_and(|s| s.item == "minecraft:bow") {
            let (hard, normal) = attack_intervals(variant(self, i));
            let mut bow = bow;
            bow.set_min_attack_interval(if self.difficulty_id() != 3 { normal } else { hard });
            self.mob_mut(i).goals.add(4, bow);
        } else {
            self.mob_mut(i).goals.add(4, melee);
        }
    }

    /// `Bogged.shear` of a bogged `readyForShearing` (not sheared, alive): the mushrooms from
    /// the `shearing/bogged` table drop at its height, and it is sheared.
    fn shear_bogged(&mut self, i: usize, tool: Option<Stack>) -> bool {
        if variant(self, i) != Variant::Bogged || ext(self, i).sheared {
            return false;
        }
        let params = crate::loot::LootParams {
            entity: true,
            this: Some(i),
            at: Some(self.entities[i].pos),
            tool: tool.filter(|t| t.count > 0),
            ..crate::loot::LootParams::block(self.entities[i].block_pos(), self.air())
        };
        let params = crate::loot::LootParams { state: None, ..params };
        let height = self.entities[i].size().1;
        for st in self.loot_table("minecraft:shearing/bogged", &params) {
            if st.count > 0 {
                self.mob_spawn_at_location(i, st, height);
            }
        }
        ext_mut(self, i).sheared = true;
        true
    }

    /// The skeleton's freezing `ConversionTracker.tick`: in powder snow 140 ticks, then 300
    /// more, and it turns into a stray.
    fn skeleton_freezing_tick(&mut self, i: usize) {
        if !self.is_alive(i) || self.mob(i).no_ai {
            return;
        }
        if self.living(i).in_powder_snow {
            let e = ext_mut(self, i);
            if e.stray_converting {
                e.stray_conversion_time -= 1;
                if e.stray_conversion_time < 0 {
                    let from = self.entities[i].uid;
                    if let Some(t) = self.mob_convert_to(i, "minecraft:stray", true, true) {
                        let to = self.entities[t].uid;
                        self.mob_finish_conversion(from, to);
                    }
                }
            } else {
                e.freezing_time += 1;
                if e.freezing_time >= 140 {
                    e.stray_conversion_time = 300;
                    e.stray_converting = true;
                }
            }
        } else {
            let e = ext_mut(self, i);
            e.freezing_time = -1;
            e.stray_converting = false;
        }
    }

    /// `startFreezeConversion(time)`.
    pub fn skeleton_start_freeze_conversion(&mut self, i: usize, time: i32) {
        let e = ext_mut(self, i);
        e.stray_conversion_time = time;
        e.stray_converting = true;
    }
}

/// `AbstractSkeleton.registerGoals`, with `WitherSkeleton`'s piglin target first.
fn register_goals(v: Variant, sim: &mut Sim, i: usize) {
    let m = sim.mob_mut(i);
    if v == Variant::WitherSkeleton {
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractPiglin"), true));
    }
    m.goals.add(2, RestrictSunGoal::new());
    m.goals.add(3, FleeSunGoal::new(1.0));
    m.goals.add(3, AvoidEntityGoal::new(EntityFilter::Class("Wolf"), 6.0, 1.0, 1.2));
    m.goals.add(5, RandomStrollGoal::water_avoiding(1.0));
    m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
    m.goals.add(6, RandomLookAroundGoal::new());
    m.targets.add(1, HurtByTargetGoal::new(Vec::new()));
    m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
    m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Class("IronGolem"), true));
    m.targets.add(
        3,
        NearestAttackableTargetGoal::with(EntityFilter::Class("Turtle"), 10, true, false, Some(turtle_baby_on_land)),
    );
}

/// `AbstractSkeleton.finalizeSpawn` with the type's parts.
fn finalize_spawn(v: Variant, sim: &mut Sim, i: usize, reason: SpawnReason) {
    let pos = sim.entities[i].block_pos();
    let diff = sim.current_difficulty_at(pos);
    sim.mob_finalize_spawn(i, reason);
    // `populateDefaultEquipmentSlots`.
    if v == Variant::WitherSkeleton {
        let st = sim.stack_of("minecraft:stone_sword");
        sim.mob_set_item_slot(i, Slot::MainHand, Some(st));
    } else {
        sim.mob_populate_default_armor(i, &diff);
        let st = sim.stack_of("minecraft:bow");
        sim.mob_set_item_slot(i, Slot::MainHand, Some(st));
        sim.mob_populate_default_enchantments(i, &diff);
    }
    sim.skeleton_reassess_weapon_goal(i);
    // RANDOM: `random.nextFloat() < 0.55F * difficulty.getSpecialMultiplier()`.
    let loot = sim.random.next_float() < 0.55 * diff.special_multiplier();
    sim.mob_mut(i).can_pick_up_loot = loot;
    if sim.living(i).item(Slot::Head).is_none() {
        // `SpecialDates.isHalloween()` reads the computer's clock.
        sim.note(pos, "a skeleton may get a pumpkin on Halloween; the simulator takes it to be another day");
    }
    if v == Variant::WitherSkeleton {
        sim.living_mut(i).attributes.set_base("minecraft:attack_damage", 4.0);
        sim.skeleton_reassess_weapon_goal(i);
    }
}

/// `AbstractSkeleton.performRangedAttack` with the type's `getArrow`: the shared bow shot,
/// where a stray, bogged or parched adds its effect to a plain `Arrow` and a wither skeleton
/// sets the arrow alight.
fn perform_ranged_attack(v: Variant, sim: &mut Sim, i: usize, target: usize, power: f32) {
    sim.mob_bow_attack_with(i, target, power, |sim, k| {
        let effect = match v {
            Variant::Stray => Some(("minecraft:slowness", 600)),
            Variant::Bogged => Some(("minecraft:poison", 100)),
            Variant::Parched => Some(("minecraft:weakness", 600)),
            _ => None,
        };
        if let Some((id, duration)) = effect {
            sim.arrow_add_effect(k, id, duration);
        }
        if v == Variant::WitherSkeleton {
            // `igniteForSeconds(100.0F)`.
            sim.ignite(k, 2000);
        }
    });
}

macro_rules! skeleton_kind {
    ($t:ty, $v:expr) => {
        impl MobKind for $t {
            /// `Bogged.mobInteract`: shears take its mushrooms.
            fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
                $v == Variant::Bogged && sim.player_shears_mob(i, player, hand)
            }

            fn shear(&self, sim: &mut Sim, i: usize, tool: Option<&Stack>) -> bool {
                sim.shear_bogged(i, tool.cloned())
            }

            fn register_goals(&self, sim: &mut Sim, i: usize) {
                register_goals($v, sim, i);
            }

            /// `AbstractSkeleton`'s constructor reassesses the weapon goal after
            /// `registerGoals`; `WitherSkeleton`'s keeps off lava.
            fn construct(&self, sim: &mut Sim, i: usize) {
                sim.skeleton_reassess_weapon_goal(i);
                if $v == Variant::WitherSkeleton {
                    sim.mob_mut(i).set_malus(PathType::Lava, 8.0);
                }
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(SkeletonExt::default()))
            }

            fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
                finalize_spawn($v, sim, i, reason);
            }

            fn tick_pre(&self, sim: &mut Sim, i: usize) {
                if $v == Variant::Skeleton {
                    sim.skeleton_freezing_tick(i);
                }
            }

            fn can_freeze(&self, _sim: &Sim, _i: usize) -> bool {
                $v != Variant::Skeleton
            }

            fn can_be_affected(&self, _sim: &Sim, _i: usize, effect: &str) -> bool {
                match $v {
                    Variant::WitherSkeleton => effect != "minecraft:wither",
                    Variant::Parched => effect != "minecraft:weakness",
                    _ => true,
                }
            }

            fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
                let tuid = sim.entities[target].uid;
                if !sim.mob_do_hurt_target_default(i, target) {
                    return false;
                }
                if $v == Variant::WitherSkeleton
                    && let Some(t) = sim.index_of(tuid)
                    && sim.is_living(t)
                {
                    sim.living_add_effect(t, EffectInstance::new("minecraft:wither", 200, 0));
                }
                true
            }

            fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, power: f32) {
                perform_ranged_attack($v, sim, i, target, power);
            }

            fn on_equip_item(&self, sim: &mut Sim, i: usize, _slot: Slot) {
                sim.skeleton_reassess_weapon_goal(i);
            }

            fn can_hold_item(&self, sim: &Sim, _i: usize, stack: &Stack) -> bool {
                $v != Variant::WitherSkeleton || !item_in_tag(sim, stack, "minecraft:wither_skeleton_disliked_weapons")
            }

            fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
                !item_in_tag(sim, stack, "minecraft:spears") && self.can_hold_item(sim, i, stack)
            }

            fn preferred_weapon_tag(&self, _sim: &Sim, _i: usize) -> Option<&'static str> {
                if $v == Variant::WitherSkeleton { None } else { Some("minecraft:skeleton_preferred_weapons") }
            }

            fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
                sim.living_hurt_server(i, src, amount)
            }
        }
    };
}

skeleton_kind!(Skeleton, Variant::Skeleton);
skeleton_kind!(Stray, Variant::Stray);
skeleton_kind!(Bogged, Variant::Bogged);
skeleton_kind!(Parched, Variant::Parched);
skeleton_kind!(WitherSkeleton, Variant::WitherSkeleton);
