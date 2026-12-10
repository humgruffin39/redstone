//! `AbstractSkeleton` and its types `Skeleton`, `Stray`, `Bogged`, `Parched` and
//! `WitherSkeleton`: the bow or the sword by what is in hand, the arrows each type tips, a
//! skeleton freezing into a stray in powder snow, and shearing a bogged.

use super::zombie::turtle_baby_on_land;
use crate::Sim;
use crate::entity::EntityKind;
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

    /// `Bogged.shear` as `mobInteract` with shears does for a player: the mushrooms from the
    /// `shearing/bogged` table drop at its height, and it is sheared. Returns false (nothing
    /// done) if it was already sheared. The shears wearing down and the `SHEAR` game event are
    /// the caller's.
    pub fn shear_bogged(&mut self, uid: u64, tool: Option<Stack>) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if variant(self, i) != Variant::Bogged || ext(self, i).sheared {
            return false;
        }
        let params = crate::loot::LootParams {
            entity: true,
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

/// `AbstractSkeleton.performRangedAttack` with the type's `getArrow`: an arrow (or what arrow
/// it holds) from its eyes at the target's lower third, then the shot sound's pitch.
fn perform_ranged_attack(v: Variant, sim: &mut Sim, i: usize, target: usize, power: f32) {
    // `getProjectile(bow)`: an arrow it holds, the off hand first, else a plain one.
    let l = sim.living(i);
    let held = [Slot::OffHand, Slot::MainHand]
        .into_iter()
        .filter_map(|s| l.item(s))
        .find(|s| item_in_tag(sim, s, "minecraft:arrows"))
        .cloned();
    let mut stack = held.unwrap_or_else(|| sim.stack_of("minecraft:arrow"));
    stack.count = 1;
    let spectral = stack.item == "minecraft:spectral_arrow";
    if !spectral && stack.item != "minecraft:tipped_arrow" {
        stack.item = "minecraft:arrow".into();
    }
    // `Stray`, `Bogged` and `Parched` add an effect to a plain `Arrow`.
    let effect = match v {
        Variant::Stray => Some(("minecraft:slowness", 600)),
        Variant::Bogged => Some(("minecraft:poison", 100)),
        Variant::Parched => Some(("minecraft:weakness", 600)),
        _ => None,
    };
    if let Some((id, duration)) = effect
        && !spectral
        && stack.components.is_none()
    {
        stack.components = Some(format!(
            "{{\"minecraft:potion_contents\":{{custom_effects:[{{id:\"{id}\",duration:{duration}}}]}}}}"
        ));
    }
    let p = sim.entities[i].pos;
    let at = [p[0], sim.eye_y(i) - 0.1f32 as f64, p[2]];
    let kind = EntityKind::Arrow {
        spectral,
        trident: None,
        stack,
        in_ground: false,
        in_ground_time: 0,
        life: 0,
        shake: 0,
        // A mob's arrow may not be picked up.
        pickup: crate::Pickup::Disallowed,
        last_state: None,
    };
    let k = sim.add_entity(kind, at, [0.0; 3]);
    // OWNER: the arrow's owner is the skeleton (`new Arrow(level, mob, stack, bow)`).
    // RANDOM: `setBaseDamageFromMob`: `this.random.triangle(difficulty.getId() * 0.11, 0.57425)`
    // on the arrow's generator.
    let diff = sim.difficulty_id() as f64;
    let _base_damage = power as f64 * 2.0 + sim.entities[k].random.triangle(diff * 0.11, 0.57425);
    let bp = sim.entities[i].block_pos();
    sim.note(bp, "a mob's arrow carries no owner, base damage or effects in the simulator");
    if v == Variant::WitherSkeleton {
        // `igniteForSeconds(100.0F)`.
        sim.entities[k].fire = sim.entities[k].fire.max(2000);
    }
    let tp = sim.entities[target].pos;
    let th = sim.entities[target].size().1 as f64;
    let xd = tp[0] - p[0];
    let yd = tp[1] + th * 0.3333333333333333 - at[1];
    let zd = tp[2] - p[2];
    let dist = (xd * xd + zd * zd).sqrt();
    // `RangedAttackMob.rangedAttackUncertainty`: `14 - difficulty * 4`.
    let uncertainty = (14 - sim.difficulty_id() * 4) as f32;
    sim.shoot(k, [xd, yd + dist * 0.2f32 as f64, zd], 1.6, uncertainty);
    // RANDOM: `1.0F / (this.getRandom().nextFloat() * 0.4F + 0.8F)`, the shot sound's pitch.
    sim.entities[i].random.next_float();
}

macro_rules! skeleton_kind {
    ($t:ty, $v:expr) => {
        impl MobKind for $t {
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

            fn can_freeze(&self) -> bool {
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
                if !sim.mob_do_hurt_target_base(i, target) {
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

            fn preferred_weapon_tag(&self) -> Option<&'static str> {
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
