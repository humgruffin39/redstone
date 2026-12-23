//! `Parrot` (and `ShoulderRidingEntity`): a flying tame-able animal that wanders toward
//! leaves and logs, follows other mobs and imitates the hostile ones' sounds. Seeds tame it one
//! time in ten (a callable [`Sim::interact_mob`]); a cookie kills it. It rides on its owner's
//! shoulder until the player falls, swims, sleeps or is hurt. Only the client tells a parrot that
//! a record plays (`setRecordPlayingNearby`), so on the server none ever dances.

use super::tamable::TamableAnimalPanicGoal;
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Living, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    FloatGoal, FollowMobGoal, FollowOwnerGoal, LandOnOwnersShoulderGoal, LookAtPlayerGoal, RandomStrollGoal,
    SitWhenOrderedToGoal, item_in_tag,
};
use crate::mob::sensing::inflate;
use crate::mob::util::reduced_tick_delay;
use crate::mob::{MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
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
    "minecraft:frostbite",
    "minecraft:ghast",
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
    /// `Entity.flyDist` and `Parrot.nextFlap`.
    pub fly_dist: f32,
    pub next_flap: f32,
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
    /// a mob within 20 blocks that a parrot imitates and that is not silent, picked by a draw, with a drawn pitch.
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
            .filter(|&j| self.is_mob(j) && !self.living(j).silent && IMITATED.contains(&self.living(j).id.as_str()))
            .collect();
        if mobs.is_empty() {
            return false;
        }
        // RANDOM: `mobs.get(random.nextInt(mobs.size()))`.
        self.random.next_int(mobs.len() as i32);
        // RANDOM: `getPitch(random)`: `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
        self.random.next_float();
        self.random.next_float();
        true
    }
}

/// A parrot on a player's shoulder (`ServerPlayer.shoulderEntityLeft` and `Right`): what it was
/// as it landed, which stands for its saved data.
#[derive(Clone, Debug)]
pub struct ShoulderParrot {
    living: Living,
    fire: i32,
    portal_cooldown: i32,
}

impl Sim {
    /// `ServerPlayer.handleShoulderEntities`, at the end of `Player.aiStep`: the parrots on its
    /// shoulders make their sounds, and get off as it falls, swims, sleeps or sinks in snow.
    pub(crate) fn player_handle_shoulder_entities(&mut self, i: usize) {
        for side in 0..2 {
            let Some(p) = self.living(i).player.as_ref().and_then(|p| p.shoulders[side].as_ref()) else { continue };
            // RANDOM: `this.random.nextInt(200) == 0`, on the player's generator.
            if p.living.silent || self.entities[i].random.next_int(200) != 0 || self.parrot_imitate_nearby_mobs(i) {
                continue;
            }
            let peaceful = self.difficulty_id() == 0;
            let r = &mut self.entities[i].random;
            // RANDOM: `Parrot.getAmbient(level, this.random)`: `random.nextInt(1000) == 0`, then a
            // pick of the imitated types.
            if !peaceful && r.next_int(1000) == 0 {
                r.next_int(IMITATED.len() as i32);
            }
            // RANDOM: `getPitch(this.random)`: two `nextFloat()`s.
            r.next_float();
            r.next_float();
        }
        let l = self.living(i);
        let leaves = self.is_in_water(i) || self.is_flying(i) || l.sleeping.is_some() || l.in_powder_snow;
        if self.entities[i].fall_distance > 0.5 || leaves {
            self.player_remove_shoulder_entities(i);
        }
    }

    /// `ServerPlayer.removeEntitiesOnShoulder`: a second after the last one landed, both get off.
    pub(crate) fn player_remove_shoulder_entities(&mut self, i: usize) {
        let time = self.time;
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        if p.time_entity_sat_on_shoulder + 20 >= time {
            return;
        }
        for saved in std::mem::take(&mut p.shoulders).into_iter().flatten() {
            self.respawn_shoulder_parrot(i, *saved);
        }
    }

    /// `ServerPlayer.respawnEntityOnShoulder`: a new parrot from the saved data, the player's, at
    /// its shoulder.
    fn respawn_shoulder_parrot(&mut self, i: usize, saved: ShoulderParrot) {
        let owner = self.entities[i].uid;
        let [x, y, z] = self.entities[i].pos;
        let at = [x, y + 0.7f32 as f64, z];
        let old = saved.living;
        let Some(m) = old.mob else { return };
        let opts = MobOptions { reason: None, age: Some(m.age), no_ai: m.no_ai, ..Default::default() };
        let Some(uid) = self.summon_mob(&old.id, at, &opts) else { return };
        let Some(j) = self.index_of(uid) else { return };
        let variant = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<ParrotExt>()).map_or(0, |e| e.variant);
        ext_mut(self, j).variant = variant;
        let e = &mut self.entities[j];
        e.fire = saved.fire;
        e.portal_cooldown = saved.portal_cooldown;
        let l = self.living_mut(j);
        l.attributes = old.attributes;
        l.effects = old.effects;
        l.equipment = old.equipment;
        l.health = old.health;
        l.absorption = old.absorption;
        l.air = old.air;
        l.ticks_frozen = old.ticks_frozen;
        l.no_gravity = old.no_gravity;
        l.invulnerable = old.invulnerable;
        l.silent = old.silent;
        l.scale = old.scale;
        l.y_rot = old.y_rot;
        l.y_rot_o = old.y_rot;
        l.y_head_rot = old.y_rot;
        l.y_body_rot = old.y_rot;
        l.x_rot = old.x_rot;
        l.x_rot_o = old.x_rot;
        let n = self.mob_mut(j);
        n.persistent = m.persistent;
        n.can_pick_up_loot = m.can_pick_up_loot;
        n.drop_chances = m.drop_chances;
        n.left_handed = m.left_handed;
        n.forced_age = m.forced_age;
        n.age_locked = m.age_locked;
        n.in_love = m.in_love;
        n.ordered_to_sit = m.ordered_to_sit;
        n.sitting = m.ordered_to_sit;
        n.owner = Some(owner);
    }

    /// How many parrots sit on the shoulders of player `uid`.
    pub fn parrots_on_shoulders(&self, uid: u64) -> usize {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return 0 };
        self.living(i).player.as_ref().map_or(0, |p| p.shoulders.iter().flatten().count())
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
    /// `Parrot.checkFallDamage` does nothing.
    fn checks_fall_damage(&self) -> bool {
        false
    }

    fn add_fly_dist(&self, sim: &mut Sim, i: usize, moved: f32) {
        ext_mut(sim, i).fly_dist += moved;
    }

    /// `Parrot.isFlapping`.
    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        let e = ext(sim, i);
        e.fly_dist > e.next_flap
    }

    /// `Parrot.onFlap`: the sound, and when the next one comes.
    fn on_flap(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        e.next_flap = e.fly_dist + e.flap_speed / 2.0;
    }

    /// `canBeABaby`: never.
    fn can_be_a_baby(&self) -> bool {
        false
    }

    /// `Parrot.isPushable`: always.
    fn pushable(&self, _m: &crate::mob::MobState, _ridden: bool, _base: bool) -> bool {
        true
    }

    /// `Parrot.doPush`: it pushes no player.
    fn pushes(&self, sim: &Sim, other: usize) -> bool {
        !sim.is_player(other)
    }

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
        m.set_malus(PathType::AvoidInAir, -1.0);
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
        Some(Box::new(ParrotExt { flapping: 1.0, next_flap: 1.0, ..Default::default() }))
    }

    /// `Parrot.finalizeSpawn`: a variant from the level's generator, then `AgeableMob`'s with
    /// `AgeableMobGroupData(false)` (no baby).
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `Util.getRandom(Parrot.Variant.values(), level.getRandom())`: `nextInt(5)`.
        let v = sim.random.next_int(5) as usize;
        ext_mut(sim, i).variant = v;
        sim.default_group(None);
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

    /// `ShoulderRidingEntity.setEntityOnShoulder` and `ServerPlayer.setEntityOnShoulder`: onto a
    /// free shoulder, left first, of a player standing on dry ground; the parrot leaves the level.
    fn set_entity_on_shoulder(&self, sim: &mut Sim, i: usize, owner: usize) -> bool {
        if sim.entities[owner].vehicle.is_some()
            || !sim.entities[owner].on_ground
            || sim.is_in_water(owner)
            || sim.living(owner).in_powder_snow
        {
            return false;
        }
        let e = &sim.entities[i];
        let saved = ShoulderParrot { living: sim.living(i).clone(), fire: e.fire, portal_cooldown: e.portal_cooldown };
        let time = sim.time;
        let Some(p) = sim.living_mut(owner).player.as_mut() else { return false };
        let Some(free) = p.shoulders.iter_mut().find(|s| s.is_none()) else { return false };
        *free = Some(Box::new(saved));
        p.time_entity_sat_on_shoulder = time;
        sim.remove_entity(i);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `Parrot.imitateNearbyMobs`: a silent mob is not among those it picks from, so with no
    /// other near nothing more is drawn. A frostbite is imitated and a happy ghast is not.
    #[test]
    fn a_parrot_imitates_only_what_makes_a_sound() {
        for (mob, silent, heard) in
            [("zombie", false, true), ("zombie", true, false), ("frostbite", false, true), ("happy_ghast", false, false)]
        {
            let mut sim = super::super::test_sim();
            let mut summon = |id: &str, x| sim.summon_mob(id, [x, 1.0, 0.5], &Default::default()).unwrap();
            let (parrot, other) = (summon("minecraft:parrot", 0.5), summon(&format!("minecraft:{mob}"), 6.5));
            let (i, j) = (sim.index_of(parrot).unwrap(), sim.index_of(other).unwrap());
            sim.living_mut(j).silent = silent;
            // Until the one in two comes up.
            let mut want = loop {
                let mut r = sim.random.clone();
                if r.next_int(2) == 0 {
                    break r;
                }
                sim.random = r;
            };
            if heard {
                want.next_int(1);
                want.next_float();
                want.next_float();
            }
            assert_eq!(sim.parrot_imitate_nearby_mobs(i), heard, "{mob}");
            assert_eq!(sim.random.clone().next_long(), want.next_long(), "{mob}");
        }
    }
}
