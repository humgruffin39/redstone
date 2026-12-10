//! `Parrot` (and `ShoulderRidingEntity`): a flying tame-able animal that wanders toward
//! leaves and logs, follows other mobs and imitates the hostile ones' sounds. Seeds tame it one
//! time in ten (a callable [`Sim::interact_mob`]); a cookie kills it. Sitting on its owner's
//! shoulder and dancing to a jukebox are noted, not copied: the simulator's players keep no
//! shoulder entities, and only the client tells a parrot that a record plays.

use super::tamable::TamableAnimalPanicGoal;
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    FloatGoal, FollowMobGoal, FollowOwnerGoal, LandOnOwnersShoulderGoal, LookAtPlayerGoal, RandomStrollGoal,
    SitWhenOrderedToGoal, item_in_tag,
};
use crate::mob::sensing::inflate;
use crate::mob::util::reduced_tick_delay;
use crate::mob::{MobExt, MobKind, MoveKind, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `Parrot.Variant`, by id.
pub const PARROT_VARIANTS: [&str; 5] = ["red_blue", "blue", "green", "yellow_blue", "gray"];

/// The keys of `Parrot.MOB_SOUND_MAP`: the types a parrot imitates.
pub(crate) const IMITATED: [&str; 42] = [
    "minecraft:blaze",
    "minecraft:bogged",
    "minecraft:breeze",
    "minecraft:camel_husk",
    "minecraft:cave_spider",
    "minecraft:creaking",
    "minecraft:creeper",
    "minecraft:drowned",
    "minecraft:elder_guardian",
    "minecraft:ender_dragon",
    "minecraft:endermite",
    "minecraft:evoker",
    "minecraft:ghast",
    "minecraft:happy_ghast",
    "minecraft:guardian",
    "minecraft:hoglin",
    "minecraft:husk",
    "minecraft:illusioner",
    "minecraft:magma_cube",
    "minecraft:parched",
    "minecraft:phantom",
    "minecraft:piglin",
    "minecraft:piglin_brute",
    "minecraft:pillager",
    "minecraft:ravager",
    "minecraft:shulker",
    "minecraft:silverfish",
    "minecraft:skeleton",
    "minecraft:slime",
    "minecraft:spider",
    "minecraft:stray",
    "minecraft:vex",
    "minecraft:vindicator",
    "minecraft:warden",
    "minecraft:witch",
    "minecraft:wither",
    "minecraft:wither_skeleton",
    "minecraft:zoglin",
    "minecraft:zombie",
    "minecraft:zombie_horse",
    "minecraft:zombie_nautilus",
    "minecraft:zombie_villager",
];

/// What a parrot keeps of its own.
#[derive(Clone, Debug, Default)]
pub struct ParrotExt {
    /// `Parrot.getVariant`, an index into [`PARROT_VARIANTS`].
    pub variant: usize,
    /// `ShoulderRidingEntity.rideCooldownCounter`.
    pub ride_cooldown_counter: i32,
    pub flap_speed: f32,
    pub flapping: f32,
}

impl MobExt for ParrotExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &ParrotExt {
    sim.mob_ext::<ParrotExt>(i).expect("a parrot")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut ParrotExt {
    sim.mob_ext_mut::<ParrotExt>(i).expect("a parrot")
}

/// The parrot state of mob `uid`.
pub fn parrot_ext(sim: &Sim, uid: u64) -> Option<&ParrotExt> {
    sim.index_of(uid).filter(|&i| sim.is_mob(i)).and_then(|i| sim.mob_ext::<ParrotExt>(i))
}

impl Sim {
    /// `Parrot.imitateNearbyMobs`: one time in two (from the level's generator), the sound of
    /// a mob within 20 blocks that a parrot imitates, picked by a draw, with a drawn pitch.
    /// Returns whether a sound played.
    pub(crate) fn parrot_imitate_nearby_mobs(&mut self, i: usize) -> bool {
        // RANDOM: `random.nextInt(2) == 0`, on `level.getRandom()`.
        if !self.is_alive(i) || self.living(i).silent || self.random.next_int(2) != 0 {
            return false;
        }
        let area = inflate(&self.entities[i].aabb(), 20.0, 20.0, 20.0);
        let mobs: Vec<usize> = self
            .entities_in(&area, |_| true)
            .into_iter()
            .filter(|&j| self.is_mob(j) && IMITATED.contains(&self.living(j).id.as_str()))
            .collect();
        if mobs.is_empty() {
            return false;
        }
        // RANDOM: `mobs.get(random.nextInt(mobs.size()))`.
        let m = mobs[self.random.next_int(mobs.len() as i32) as usize];
        if self.living(m).silent {
            return false;
        }
        // RANDOM: `getPitch(random)`: `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
        self.random.next_float();
        self.random.next_float();
        true
    }
}

/// `minecraft:parrot`.
#[derive(Debug)]
pub struct Parrot;

/// `ItemTags.PARROT_FOOD`.
fn parrot_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:parrot_food")
}

impl MobKind for Parrot {
    /// `Parrot.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, TamableAnimalPanicGoal::new(1.25, "minecraft:panic_causes"));
        g.add(0, float);
        g.add(1, LookAtPlayerGoal::new(crate::mob::EntityFilter::Player, 8.0));
        g.add(2, SitWhenOrderedToGoal::new());
        g.add(2, FollowOwnerGoal::new(1.0, 5.0, 1.0));
        g.add(2, ParrotWanderGoal { base: RandomStrollGoal::water_avoiding_flying(1.0) });
        g.add(3, LandOnOwnersShoulderGoal::new());
        g.add(3, FollowMobGoal::new(1.0, 3.0, 7.0));
    }

    /// The constructor: fire and cocoa avoided.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::FireInNeighbor, -1.0);
        m.set_malus(PathType::Fire, -1.0);
        m.set_malus(PathType::Cocoa, -1.0);
        // `createNavigation`: a `FlyingPathNavigation` that does not open doors and floats.
        if let Some(n) = m.nav.as_mut() {
            n.set_can_open_doors(false);
            n.set_can_float(true);
        }
    }

    /// `Parrot.omnidirectionalAirMover`.
    fn omnidirectional_air_mover(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Flying
    }

    /// `FlyingMoveControl(this, 10, false)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Flying { max_turn: 10, hovers_in_place: false }
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(ParrotExt { flapping: 1.0, ..Default::default() }))
    }

    /// `Parrot.finalizeSpawn`: a variant from the level's generator, then `AgeableMob`'s with
    /// `AgeableMobGroupData(false)` (no baby).
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `Util.getRandom(Parrot.Variant.values(), level.getRandom())`: `nextInt(5)`.
        let v = sim.random.next_int(5) as usize;
        ext_mut(sim, i).variant = v;
        sim.mob_finalize_spawn(i, reason);
    }

    /// `playAmbientSound` with `Parrot.getAmbientSound`, which draws from the level's
    /// generator: one time in 1000 (not on peaceful) an imitated mob's sound, picked by a draw
    /// over the keys of a `HashMap` (whose order decides which, not how many draws); then
    /// `getVoicePitch`, `getPitch(this.random)`.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `random.nextInt(1000) == 0` on `level.getRandom()`.
        if sim.difficulty_id() != 0 && sim.random.next_int(1000) == 0 {
            // RANDOM: `keys.get(random.nextInt(keys.size()))`.
            sim.random.next_int(IMITATED.len() as i32);
        }
        // RANDOM: `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F` on `this.random`.
        let r = &mut sim.entities[i].random;
        r.next_float();
        r.next_float();
    }

    /// `ShoulderRidingEntity.tick` before `super.tick()`.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        ext_mut(sim, i).ride_cooldown_counter += 1;
    }

    /// `Parrot.aiStep` before `super.aiStep()`: no jukebox has told it a record plays (only the
    /// client does), then one time in 400 it imitates a mob nearby.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `this.level().getRandom().nextInt(400) == 0`.
        if sim.random.next_int(400) == 0 {
            sim.parrot_imitate_nearby_mobs(i);
        }
    }

    /// `Parrot.aiStep` after `super.aiStep()`: `calculateFlapping`, which slows its fall.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let on_ground = sim.entities[i].on_ground;
        let riding = sim.entities[i].vehicle.is_some();
        let e = ext_mut(sim, i);
        let dir = if !on_ground && !riding { 4.0 } else { -1.0 };
        e.flap_speed = (e.flap_speed + dir * 0.3).clamp(0.0, 1.0);
        if !on_ground && e.flapping < 1.0 {
            e.flapping = 1.0;
        }
        e.flapping *= 0.9;
        let v = sim.entities[i].vel;
        if !on_ground && v[1] < 0.0 {
            sim.entities[i].vel = [v[0], v[1] * 0.6, v[2]];
        }
    }

    /// `Parrot.mobInteract`: seeds tame a wild parrot one time in ten; a cookie poisons and
    /// kills it; its owner makes a tame one that is not flying sit or stand.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let st = sim.living(player).item(hand).cloned();
        if !sim.is_tame(i) && st.as_ref().is_some_and(|s| parrot_food(sim, s)) {
            sim.use_player_item(player, hand);
            if !sim.living(i).silent {
                let r = &mut sim.entities[i].random;
                // RANDOM: `1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.2F`,
                // the eating sound's pitch.
                r.next_float();
                r.next_float();
            }
            // RANDOM: `this.random.nextInt(10) == 0`.
            if sim.entities[i].random.next_int(10) == 0 {
                sim.tamable_tame(i, player);
            }
            return true;
        }
        if !st.as_ref().is_some_and(|s| item_in_tag(sim, s, "minecraft:parrot_poisonous_food")) {
            if !ext_flying(sim, i) && sim.is_tame(i) && sim.tamable_is_owned_by(i, player) {
                sim.tamable_set_ordered_to_sit(i, !sim.mob(i).ordered_to_sit);
                return true;
            }
            return sim.animal_mob_interact(i, player, hand);
        }
        sim.use_player_item(player, hand);
        let uid = sim.entities[i].uid;
        sim.add_effect(uid, "minecraft:poison", 900, 0);
        if sim.is_creative(player) || !sim.living(i).invulnerable {
            let by = Some(sim.entities[player].uid);
            let src = DamageSource { kind: "minecraft:player_attack", direct: by, causing: by, at: None };
            sim.hurt_with(i, &src, f32::MAX);
        }
        true
    }

    /// `Parrot.isFood`: nothing; seeds tame, they do not breed.
    fn is_food(&self, _sim: &Sim, _stack: &Stack) -> bool {
        false
    }

    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.tamable_can_attack(i, target)
    }

    /// `Parrot.hurtServer`: being hurt makes it stand.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        sim.tamable_set_ordered_to_sit(i, false);
        sim.living_hurt_server(i, src, amount)
    }

    /// `Parrot.canMate`.
    fn can_mate(&self, _sim: &Sim, _i: usize, _partner: usize) -> bool {
        false
    }

    fn can_fly_to_owner(&self) -> bool {
        true
    }

    /// `ShoulderRidingEntity.canSitOnShoulder`.
    fn can_sit_on_shoulder(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).ride_cooldown_counter > 100
    }
}

/// `Parrot.isFlying`: off the ground.
fn ext_flying(sim: &Sim, i: usize) -> bool {
    !sim.entities[i].on_ground
}

/// `Parrot.ParrotWanderGoal`: a `WaterAvoidingRandomFlyingGoal` that would rather go to the
/// top of leaves or a log nearby.
#[derive(Clone, Debug)]
pub struct ParrotWanderGoal {
    pub base: RandomStrollGoal,
}

impl ParrotWanderGoal {
    /// `getPosition`.
    fn get_position(&self, sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
        let mut pos = None;
        if sim.is_in_water(me) {
            pos = sim.mob_land_random_pos(me, 15, 15);
        }
        // RANDOM: `this.mob.getRandom().nextFloat() >= this.probability`, 0.001.
        if sim.entities[me].random.next_float() >= 0.001 {
            pos = ParrotWanderGoal::tree_pos(sim, me);
        }
        pos.or_else(|| self.base.get_position(sim, me))
    }

    /// `getTreePos`: the first air block within 3 across and 6 up or down, x fastest, then y,
    /// then z (`BlockPos.betweenClosed`), with air above and leaves or a log below.
    fn tree_pos(sim: &Sim, me: usize) -> Option<[f64; 3]> {
        let p = sim.entities[me].pos;
        let at = sim.entities[me].block_pos();
        let (x0, y0, z0) = ((p[0] - 3.0).floor() as i32, (p[1] - 6.0).floor() as i32, (p[2] - 3.0).floor() as i32);
        let (x1, y1, z1) = ((p[0] + 3.0).floor() as i32, (p[1] + 6.0).floor() as i32, (p[2] + 3.0).floor() as i32);
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let pos = Pos::new(x, y, z);
                    if pos == at {
                        continue;
                    }
                    let below = sim.p.info(sim.get(pos.below()));
                    let sit = below.has_tag("minecraft:leaves") || below.has_tag("minecraft:logs");
                    if sit && sim.p.is_air(sim.get(pos)) && sim.p.is_air(sim.get(pos.above())) {
                        return Some([x as f64 + 0.5, y as f64, z as f64 + 0.5]);
                    }
                }
            }
        }
        None
    }
}

impl Goal for ParrotWanderGoal {
    goal_basics!("ParrotWanderGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    /// `RandomStrollGoal.canUse` with this goal's `getPosition`.
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_has_controlling_passenger(me) {
            return false;
        }
        if !self.base.force_trigger {
            if self.base.check_no_action_time && sim.living(me).no_action_time >= 100 {
                return false;
            }
            // RANDOM: `this.mob.getRandom().nextInt(reducedTickDelay(this.interval)) != 0`.
            if sim.entities[me].random.next_int(reduced_tick_delay(self.base.interval)) != 0 {
                return false;
            }
        }
        let Some(pos) = self.get_position(sim, me) else { return false };
        self.base.wanted = pos;
        self.base.force_trigger = false;
        true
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
}
