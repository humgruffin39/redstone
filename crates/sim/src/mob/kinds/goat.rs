//! `Goat`: a brain-driven animal that long jumps onto spots it cannot walk to, lines up with
//! the nearest living thing and rams it (or snaps a horn on a block that breaks horns), gives
//! milk, and is sometimes a screaming goat that rams far more often.

use super::fish::refresh_dimensions;
use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behaviors::jump::{
    default_acceptable_landing_spot, long_jump_mid_jump, long_jump_to_random_pos,
};
use crate::mob::brain::behaviors::ram::{Rammer, prepare_ram_nearest_target, ram_target};
use crate::mob::brain::behaviors::{
    animal_make_love, animal_panic, baby_follow_adult, count_down_cooldown_ticks, follow_temptation,
    look_at_target_sink, move_to_target_sink, random_stroll, sample, set_entity_look_target_sometimes,
    set_walk_target_from_look_target, swim,
};
use crate::mob::brain::sensors::{NearestItemSensor, PlayerSensor};
use crate::mob::brain::{
    Activity, AdultSensor, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, MemoryValue,
    NearestLivingEntitySensor, TemptingSensor, priorities, run_one,
};
use crate::mob::goals::item_in_tag;
use crate::mob::sensing::Targeting;
use crate::mob::{MobExt, MobKind, MobOptions, MobState, SpawnReason};
use crate::random::LegacyRandom;
use crate::world::Stack;
use std::any::Any;

/// `minecraft:goat`.
#[derive(Debug)]
pub struct Goat;

/// What a `Goat` keeps: `DATA_IS_SCREAMING_GOAT`, `DATA_HAS_LEFT_HORN`, `DATA_HAS_RIGHT_HORN`,
/// and whether it is in `Pose.LONG_JUMPING`. (`isLoweringHead` and `lowerHeadTick` move only on
/// clients.)
#[derive(Clone, Debug)]
pub struct GoatExt {
    pub screaming: bool,
    pub left_horn: bool,
    pub right_horn: bool,
    pub long_jumping: bool,
}

impl MobExt for GoatExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &GoatExt {
    sim.mob_ext::<GoatExt>(i).expect("a goat")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut GoatExt {
    sim.mob_ext_mut::<GoatExt>(i).expect("a goat")
}

/// `Goat.LONG_JUMPING_DIMENSION_SCALE_FACTOR`.
const LONG_JUMPING_SCALE: f32 = 0.7;
/// `Goat.BABY_DIMENSIONS`: width, height, eye height.
const BABY_DIMS: (f32, f32, f32) = (0.45, 0.65, 0.59375);
/// `GoatAi.TIME_BETWEEN_LONG_JUMPS`.
const TIME_BETWEEN_LONG_JUMPS: (i32, i32) = (600, 1200);
/// `GoatAi.TIME_BETWEEN_RAMS`.
const TIME_BETWEEN_RAMS: (i32, i32) = (600, 6000);
/// `GoatAi.TIME_BETWEEN_RAMS_SCREAMER`.
const TIME_BETWEEN_RAMS_SCREAMER: (i32, i32) = (100, 300);

/// `GoatAi.RAM_TARGET_CONDITIONS`'s selector: not a goat, an armor stand only when mobs may
/// grief, and inside the world border.
fn ram_selector(sim: &Sim, _me: Option<usize>, j: usize) -> bool {
    let id = sim.living(j).id.as_str();
    id != "minecraft:goat" && (sim.rule_on("mob_griefing", true) || id != "minecraft:armor_stand")
        && sim.world_border().contains_box(&sim.entities[j].aabb())
}

fn ram_targeting() -> Targeting {
    Targeting::combat().selector(ram_selector)
}

fn is_screaming(sim: &Sim, i: usize) -> bool {
    ext(sim, i).screaming
}

fn time_between_rams(sim: &Sim, i: usize) -> (i32, i32) {
    if is_screaming(sim, i) { TIME_BETWEEN_RAMS_SCREAMER } else { TIME_BETWEEN_RAMS }
}

/// `goat -> goat.isBaby() ? 1.0 : 2.5`.
fn knockback_force(sim: &Sim, i: usize) -> f64 {
    if sim.living(i).is_baby() { 1.0 } else { 2.5 }
}

/// `getCooldownOnFail`: the least of its time between rams.
fn cooldown_on_fail(sim: &Sim, i: usize) -> i32 {
    time_between_rams(sim, i).0
}

/// `getDimensions(Pose.LONG_JUMPING)`.
fn long_jumping_dims(sim: &Sim, i: usize) -> (f32, f32) {
    let l = sim.living(i);
    let (w, h) = if l.is_baby() { (BABY_DIMS.0, BABY_DIMS.1) } else { (l.info.width, l.info.height) };
    (w * LONG_JUMPING_SCALE, h * LONG_JUMPING_SCALE)
}

/// `setPose(LONG_JUMPING)` and back to `STANDING`: the dimensions are refreshed.
fn set_long_jumping(sim: &mut Sim, i: usize, on: bool) {
    if ext(sim, i).long_jumping == on {
        return;
    }
    let old = sim.entities[i].size();
    ext_mut(sim, i).long_jumping = on;
    refresh_dimensions(sim, i, old);
}

/// `GoatAi.initMemories`: the first long jump and ram are a drawn time away.
fn init_memories(sim: &mut Sim, i: usize) {
    // RANDOM: `TIME_BETWEEN_LONG_JUMPS.sample(random)` then `TIME_BETWEEN_RAMS.sample(random)`,
    // on the level's generator.
    let jump = sample(&mut sim.random, TIME_BETWEEN_LONG_JUMPS.0, TIME_BETWEEN_LONG_JUMPS.1);
    let ram = sample(&mut sim.random, TIME_BETWEEN_RAMS.0, TIME_BETWEEN_RAMS.1);
    let b = sim.brain_mut(i);
    b.set(Memory::LongJumpCooldownTicks, MemoryValue::Int(jump));
    b.set(Memory::RamCooldownTicks, MemoryValue::Int(ram));
}

/// `Goat.ageBoundaryReached`: a baby rams for 1, an adult for 2.
fn set_attack_for_age(sim: &mut Sim, i: usize) {
    let v = if sim.living(i).is_baby() { 1.0 } else { 2.0 };
    sim.living_mut(i).attributes.set_base("minecraft:attack_damage", v);
}

/// `Goat.createHorn`: a goat horn of one of the instruments its kind plays, picked by a
/// generator seeded from the goat's UUID hash. The game draws the UUID from a generator it seeds
/// uniquely; the simulator seeds from the goat's id instead.
fn create_horn(sim: &mut Sim, i: usize) -> Stack {
    let tag = if is_screaming(sim, i) { "minecraft:screaming_goat_horns" } else { "minecraft:regular_goat_horns" };
    let instruments = sim.p.data.registry_tag("minecraft:instrument", tag).to_vec();
    let mut horn = sim.stack_of("minecraft:goat_horn");
    if !instruments.is_empty() {
        let uid = sim.entities[i].uid;
        let hash = (uid ^ (uid >> 32)) as i32;
        let mut r = LegacyRandom::new(hash as i64);
        let pick = &instruments[r.next_int(instruments.len() as i32) as usize];
        horn.components = Some(format!("{{\"minecraft:instrument\":\"{pick}\"}}"));
        let at = sim.entities[i].block_pos();
        sim.chance(at, "a goat's horn plays an instrument picked by its UUID, which the game draws by chance");
    }
    horn
}

/// `Goat.dropHorn`: an adult with a horn left loses one (either, when it has both) and drops it.
fn drop_horn(sim: &mut Sim, i: usize) -> bool {
    if sim.living(i).is_baby() {
        return false;
    }
    let (left, right) = (ext(sim, i).left_horn, ext(sim, i).right_horn);
    if !left && !right {
        return false;
    }
    let drop_left = if !left {
        false
    } else if !right {
        true
    } else {
        // RANDOM: `this.random.nextBoolean()`.
        sim.entities[i].random.next_bool()
    };
    if drop_left {
        ext_mut(sim, i).left_horn = false;
    } else {
        ext_mut(sim, i).right_horn = false;
    }
    let at = sim.entities[i].pos;
    let horn = create_horn(sim, i);
    // RANDOM: `Mth.randomBetween(this.random, ...)` for each of the three speeds.
    let r = &mut sim.entities[i].random;
    let dx = (r.next_float() * 0.4 - 0.2) as f64;
    let dy = (r.next_float() * (0.7 - 0.3) + 0.3) as f64;
    let dz = (r.next_float() * 0.4 - 0.2) as f64;
    sim.spawn_item_moving(at, horn, [dx, dy, dz]);
    true
}

impl MobKind for Goat {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(GoatExt { screaming: false, left_horn: true, right_horn: true, long_jumping: false }))
    }

    /// `Goat`'s constructor: the navigation floats, and powder snow is avoided.
    fn construct(&self, sim: &mut Sim, i: usize) {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_float(true);
        }
        let m = sim.mob_mut(i);
        m.malus[crate::path::PathType::PowderSnow as usize] = Some(-1.0);
        m.malus[crate::path::PathType::OnTopOfPowderSnow as usize] = Some(-1.0);
    }

    /// `Goat.BRAIN_PROVIDER.makeBrain`: `GoatAi.getActivities()` makes the behaviors (each
    /// `RunOne` seeding its own generator, as does the long jump's shuffle), then the sensors in
    /// order, each drawing its start delay from the goat's generator.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                swim(0.8),
                animal_panic(2.0, "minecraft:panic_causes").boxed(),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
                count_down_cooldown_ticks(Memory::LongJumpCooldownTicks),
                count_down_cooldown_ticks(Memory::RamCooldownTicks),
            ],
        );
        let stroll = run_one(
            sim,
            Vec::new(),
            vec![(random_stroll(1.0), 2), (set_walk_target_from_look_target(1.0, 3), 2), (DoNothing::boxed(30, 60), 1)],
        );
        let idle = vec![
            (0, set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60))),
            (0, animal_make_love("minecraft:goat", 1.0, 2)),
            (1, follow_temptation(|_, _| 1.25, |_, _| 2.5)),
            (2, baby_follow_adult((5, 16), 1.25)),
            (3, stroll.boxed()),
        ];
        let jump = vec![
            (0, long_jump_mid_jump(TIME_BETWEEN_LONG_JUMPS, Some(set_long_jumping))),
            (
                1,
                long_jump_to_random_pos(
                    sim,
                    TIME_BETWEEN_LONG_JUMPS,
                    5,
                    5,
                    3.5714288,
                    default_acceptable_landing_spot,
                    long_jumping_dims,
                    None,
                ),
            ),
        ];
        let rammer = Rammer { time_between_rams, knockback_force, drop_horn };
        let ram = vec![
            (0, ram_target(rammer, ram_targeting(), 3.0)),
            (1, prepare_ram_nearest_target(cooldown_on_fail, 4, 7, 1.25, ram_targeting(), 20)),
        ];
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(NearestItemSensor));
        b.add_sensor(r, Box::new(AdultSensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Idle,
            idle,
            vec![
                (Memory::RamCooldownTicks, MemoryStatus::ValuePresent),
                (Memory::LongJumpCooldownTicks, MemoryStatus::ValuePresent),
            ],
            Vec::new(),
        );
        b.add_activity(
            Activity::LongJump,
            jump,
            vec![
                (Memory::TemptingPlayer, MemoryStatus::ValueAbsent),
                (Memory::BreedTarget, MemoryStatus::ValueAbsent),
                (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                (Memory::LongJumpCooldownTicks, MemoryStatus::ValueAbsent),
            ],
            Vec::new(),
        );
        b.add_activity(
            Activity::Ram,
            ram,
            vec![
                (Memory::TemptingPlayer, MemoryStatus::ValueAbsent),
                (Memory::BreedTarget, MemoryStatus::ValueAbsent),
                (Memory::RamCooldownTicks, MemoryStatus::ValueAbsent),
            ],
            Vec::new(),
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a goat picks how to stroll (`RunOne`) and orders its long jump angles from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `Goat.customServerAiStep`: the brain, then `GoatAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Ram, Activity::LongJump, Activity::Idle]);
    }

    /// `Goat.finalizeSpawn`, on the level's generator: the first long jump and ram, whether it
    /// screams, its attack for its age, and a tenth of adults spawn with one horn.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        init_memories(sim, i);
        // RANDOM: `random.nextDouble() < 0.02`.
        let screaming = sim.random.next_double() < 0.02;
        ext_mut(sim, i).screaming = screaming;
        set_attack_for_age(sim, i);
        // RANDOM: `random.nextFloat() < 0.1F`, then `random.nextBoolean()` for the horn.
        if !sim.living(i).is_baby() && sim.random.next_float() < 0.1 {
            if sim.random.next_bool() {
                ext_mut(sim, i).left_horn = false;
            } else {
                ext_mut(sim, i).right_horn = false;
            }
        }
        sim.mob_finalize_spawn(i, reason);
    }

    fn leaves_boat_when_grown(&self) -> bool {
        false
    }

    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        set_attack_for_age(sim, i);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:goat_food")
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some(BABY_DIMS)
    }

    /// `getAgeScale`: 0.55 for a baby.
    fn age_scale(&self) -> f32 {
        0.55
    }

    /// `getDefaultDimensions(LONG_JUMPING)`: scaled by 0.7.
    fn dims(&self, m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        let jumping = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<GoatExt>()).is_some_and(|g| g.long_jumping);
        if jumping {
            let k = LONG_JUMPING_SCALE;
            (base.0 * k, base.1 * k, base.2 * k)
        } else {
            base
        }
    }

    /// `calculateFallDamage`: ten less.
    fn fall_damage_reduction(&self) -> i32 {
        10
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        15.0
    }

    fn clamps_y_head_rot(&self) -> bool {
        true
    }

    /// `playEatingSound`: its pitch from the level's generator.
    fn play_eating_sound(&self, sim: &mut Sim, _i: usize) {
        // RANDOM: `Mth.randomBetween(level.getRandom(), 0.8F, 1.2F)`.
        sim.random.next_float();
    }

    /// `Goat.mobInteract`: an adult fills a bucket with milk; otherwise `Animal`'s, and food
    /// eaten plays the eating sound once more.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        if held.as_ref().is_some_and(|s| s.item == "minecraft:bucket") && !sim.living(i).is_baby() {
            let milk = sim.stack_of("minecraft:milk_bucket");
            sim.player_filled_result(player, hand, milk, true);
            return true;
        }
        if sim.animal_mob_interact(i, player, hand) {
            if held.as_ref().is_some_and(|s| self.is_food(sim, s)) {
                self.play_eating_sound(sim, i);
            }
            return true;
        }
        false
    }

    /// `getBreedOffspring`: a goat with its first long jump and ram drawn, screaming if the
    /// parent drawn screams or by chance.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:goat", at, &opts)?;
        let baby = sim.index_of(uid)?;
        init_memories(sim, baby);
        // RANDOM: `level.getRandom().nextBoolean()` picks the parent, then
        // `nextDouble() < 0.02` unless that parent screams.
        let parent = if sim.random.next_bool() { i } else { partner };
        let parent_screams = sim.mob_ext::<GoatExt>(parent).is_some_and(|g| g.screaming);
        let screaming = parent_screams || sim.random.next_double() < 0.02;
        ext_mut(sim, baby).screaming = screaming;
        Some(baby)
    }
}

impl Sim {
    /// Goat `uid`: whether it screams, and whether it has its left and right horns.
    pub fn goat_state(&self, uid: u64) -> Option<(bool, bool, bool)> {
        let i = self.index_of(uid)?;
        let g = self.mob_ext::<GoatExt>(i)?;
        Some((g.screaming, g.left_horn, g.right_horn))
    }

    /// Sets goat `uid` screaming or not (its `IsScreamingGoat`).
    pub fn set_goat_screaming(&mut self, uid: u64, screaming: bool) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        let Some(g) = self.mob_ext_mut::<GoatExt>(i) else { return false };
        g.screaming = screaming;
        true
    }

    /// Goat `uid` drops a horn (`Goat.dropHorn`). Returns whether it did.
    pub fn goat_drop_horn(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.mob_ext::<GoatExt>(i).is_some()) else { return false };
        drop_horn(self, i)
    }
}
