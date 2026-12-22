//! `Chicken`: a goal-driven animal that wanders, panics, follows seeds, breeds and follows its
//! parents; it falls slowly, flaps over air, and lays an egg every five to ten minutes unless it
//! is a baby or the mount of a chicken jockey.

use super::farm_util::drop_gift;
use crate::Sim;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::path::PathType;
use crate::vibration::GameEvent;
use crate::world::Stack;
use std::any::Any;

/// `minecraft:chicken`.
#[derive(Debug)]
pub struct Chicken;

/// What a `Chicken` keeps: its variant, the flapping state the server uses (`flapSpeed`,
/// `flapping`, `nextFlap` and `Entity.flyDist`), `eggTime` and `isChickenJockey`.
#[derive(Clone, Debug)]
pub struct ChickenExt {
    /// `minecraft:temperate`, `minecraft:warm` or `minecraft:cold`.
    pub variant: &'static str,
    /// One of [`CHICKEN_SOUND_VARIANTS`].
    pub sound_variant: &'static str,
    pub flap_speed: f32,
    pub flapping: f32,
    pub next_flap: f32,
    pub fly_dist: f32,
    pub egg_time: i32,
    pub chicken_jockey: bool,
}

impl MobExt for ChickenExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The `chicken_sound_variant` registry in id order.
pub(crate) const CHICKEN_SOUND_VARIANTS: [&str; 2] = ["minecraft:classic", "minecraft:picky"];

fn ext(sim: &Sim, i: usize) -> &ChickenExt {
    sim.mob_ext::<ChickenExt>(i).expect("a chicken")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut ChickenExt {
    sim.mob_ext_mut::<ChickenExt>(i).expect("a chicken")
}

/// `i -> i.is(ItemTags.CHICKEN_FOOD)`.
fn chicken_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:chicken_food")
}

/// The next `eggTime`.
fn next_egg_time(sim: &mut Sim, i: usize) -> i32 {
    // RANDOM: `this.random.nextInt(6000) + 6000`.
    sim.entities[i].random.next_int(6000) + 6000
}

impl MobKind for Chicken {
    /// `Chicken.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, float);
        g.add(1, PanicGoal::new(1.4));
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.0, chicken_food, false));
        g.add(4, FollowParentGoal::new(1.1));
        g.add(5, RandomStrollGoal::water_avoiding(1.0));
        g.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(7, RandomLookAroundGoal::new());
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(ChickenExt {
            variant: "minecraft:temperate",
            sound_variant: "minecraft:classic",
            flap_speed: 0.0,
            flapping: 1.0,
            next_flap: 1.0,
            fly_dist: 0.0,
            egg_time: 0,
            chicken_jockey: false,
        }))
    }

    /// `Chicken`'s constructor: the first egg time is drawn, and water costs nothing to path
    /// through.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let t = next_egg_time(sim, i);
        ext_mut(sim, i).egg_time = t;
        sim.mob_mut(i).set_malus(PathType::Water, 0.0);
    }

    /// `Chicken.finalizeSpawn`: the variant for the biome and a sound variant, both from the
    /// level's generator, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        if let Some(v) = sim.spawn_variant("minecraft:chicken_variant", p) {
            ext_mut(sim, i).variant = v;
        }
        // RANDOM: `ChickenSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)` over
        // `classic` and `picky`: `random.nextInt(2)`.
        ext_mut(sim, i).sound_variant = CHICKEN_SOUND_VARIANTS[sim.random.next_int(2) as usize];
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Chicken.aiStep` after `super.aiStep()`: flapping, the slow fall, and the egg.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let on_ground = sim.entities[i].on_ground;
        let e = ext_mut(sim, i);
        e.flap_speed += (if on_ground { -1.0f32 } else { 4.0 }) * 0.3;
        e.flap_speed = e.flap_speed.clamp(0.0, 1.0);
        if !on_ground && e.flapping < 1.0 {
            e.flapping = 1.0;
        }
        e.flapping *= 0.9;
        let v = sim.entities[i].vel;
        if !on_ground && v[1] < 0.0 {
            sim.entities[i].vel = [v[0], v[1] * 0.6, v[2]];
        }
        let laying = sim.is_alive(i) && !sim.living(i).is_baby() && !ext(sim, i).chicken_jockey;
        if laying {
            ext_mut(sim, i).egg_time -= 1;
        }
        if laying && ext(sim, i).egg_time <= 0 {
            // `dropFromGiftLootTable(CHICKEN_LAY, this::spawnAtLocation)`: the egg of its variant.
            if drop_gift(sim, i, "minecraft:gameplay/chicken_lay") {
                // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F` for
                // the sound's pitch.
                let r = &mut sim.entities[i].random;
                r.next_float();
                r.next_float();
                sim.mob_game_event(i, GameEvent::EntityPlace);
            }
            let t = next_egg_time(sim, i);
            ext_mut(sim, i).egg_time = t;
        }
    }

    fn add_fly_dist(&self, sim: &mut Sim, i: usize, moved: f32) {
        ext_mut(sim, i).fly_dist += moved;
    }

    /// `Chicken.isFlapping`: `flyDist > nextFlap`.
    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        let e = ext(sim, i);
        e.fly_dist > e.next_flap
    }

    /// `Chicken.onFlap`: the next flap is half its flap speed further on.
    fn on_flap(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        e.next_flap = e.fly_dist + e.flap_speed / 2.0;
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        chicken_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.3, 0.4, 0.28125))
    }

    /// `removeWhenFarAway`: only a chicken jockey's chicken.
    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        ext(sim, i).chicken_jockey
    }

    /// `positionRider`: the rider's body turns with the chicken's.
    fn after_position_rider(&self, sim: &mut Sim, i: usize, passenger: usize) {
        if sim.is_living(passenger) {
            let body = sim.living(i).y_body_rot;
            sim.living_mut(passenger).y_body_rot = body;
        }
    }

    /// `get(DataComponents.CHICKEN_VARIANT)`, for `chicken_lay`'s conditions.
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "minecraft:components": { "minecraft:chicken/variant": ext(sim, i).variant } }))
    }

    /// `Chicken.getBreedOffspring`: a new chicken, then a draw for whose variant it takes.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:chicken", at, &opts)?;
        let c = sim.index_of(uid)?;
        // RANDOM: `this.random.nextBoolean() ? this.getVariant() : partnerChicken.getVariant()`.
        let mine = sim.entities[i].random.next_bool();
        let v = if mine { ext(sim, i).variant } else { ext(sim, partner).variant };
        ext_mut(sim, c).variant = v;
        Some(c)
    }
}

impl Sim {
    /// `Chicken.setChickenJockey`: a jockey's chicken lays no eggs and may despawn. Returns
    /// whether `uid` is a chicken.
    pub fn set_chicken_jockey(&mut self, uid: u64, jockey: bool) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !self.is_mob(i) {
            return false;
        }
        match self.mob_ext_mut::<ChickenExt>(i) {
            Some(e) => {
                e.chicken_jockey = jockey;
                true
            }
            None => false,
        }
    }

    /// A chicken's `eggTime`, for tests.
    pub fn chicken_egg_time(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        Some(self.mob_ext::<ChickenExt>(self.is_mob(i).then_some(i)?)?.egg_time)
    }

    /// Sets a chicken's variant (`setVariant`): `minecraft:temperate`, `minecraft:warm` or
    /// `minecraft:cold`.
    pub fn set_chicken_variant(&mut self, uid: u64, variant: &str) -> bool {
        let v = match variant.trim_start_matches("minecraft:") {
            "temperate" => "minecraft:temperate",
            "warm" => "minecraft:warm",
            "cold" => "minecraft:cold",
            _ => return false,
        };
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        match self.mob_ext_mut::<ChickenExt>(i) {
            Some(e) => {
                e.variant = v;
                true
            }
            None => false,
        }
    }
}
