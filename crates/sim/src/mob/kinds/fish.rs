//! `WaterAnimal`, `AbstractFish` and `AbstractSchoolingFish`, and the four fish: `Cod`,
//! `Salmon` (in three sizes), `Pufferfish` (which puffs up when something scary comes near and
//! stings what touches it) and `TropicalFish` (with its packed variant). Fish swim about at
//! random, panic when hurt, keep away from players, flop about on land (where they run out of
//! air), and the schooling ones follow a leader of their kind. A player with a water bucket can
//! scoop one up: [`Sim::bucket_fish`]. A `Tadpole` is a fish with a brain that grows into a frog
//! ([`super::frog`]).
//!
//! `WaterAnimal.getBaseExperienceReward` draws `1 + random.nextInt(3)`, but only when the
//! experience drops, after a player's kill, which the simulator never has.

use crate::Sim;
use crate::goal_basics;
use crate::living::DamageSource;
use crate::living::Slot;
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::brain::{Activity, Brain};
use crate::mob::control::LookKind;
use crate::mob::control::{Operation, rotlerp};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{AvoidEntityGoal, FollowFlockLeaderGoal, PanicGoal, RandomStrollGoal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::yaw_toward;
use crate::mob::{MobExt, MobKind, MobState, MoveKind, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::world::Stack;
use rdk_core::nbt::{Nbt, to_snbt};
use std::any::Any;

/// Which fish a [`Fish`] kind is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FishType {
    Cod,
    Salmon,
    Pufferfish,
    TropicalFish,
    Tadpole,
}

/// The kind of the fish types: `minecraft:cod`, `minecraft:salmon`, `minecraft:pufferfish`,
/// `minecraft:tropical_fish` and `minecraft:tadpole`.
#[derive(Debug)]
pub struct Fish(pub FishType);

pub static COD: Fish = Fish(FishType::Cod);
pub static SALMON: Fish = Fish(FishType::Salmon);
pub static PUFFERFISH: Fish = Fish(FishType::Pufferfish);
pub static TROPICAL_FISH: Fish = Fish(FishType::TropicalFish);
pub static TADPOLE: Fish = Fish(FishType::Tadpole);

impl Fish {
    /// `instanceof AbstractSchoolingFish`.
    fn schooling(&self) -> bool {
        !matches!(self.0, FishType::Pufferfish | FishType::Tadpole)
    }
}

/// `Salmon.Variant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SalmonVariant {
    Small,
    Medium,
    Large,
}

impl SalmonVariant {
    /// `boundingBoxScale`.
    pub fn scale(self) -> f32 {
        match self {
            SalmonVariant::Small => 0.5,
            SalmonVariant::Medium => 1.0,
            SalmonVariant::Large => 1.5,
        }
    }

    /// `getSerializedName`.
    pub fn name(self) -> &'static str {
        match self {
            SalmonVariant::Small => "small",
            SalmonVariant::Medium => "medium",
            SalmonVariant::Large => "large",
        }
    }
}

/// `TropicalFish.Pattern` in `values()` order: the name and `packedId` (`base.id | index << 8`).
pub const TROPICAL_PATTERNS: [(&str, i32); 12] = [
    ("kob", 0),
    ("sunstreak", 1 << 8),
    ("snooper", 2 << 8),
    ("dasher", 3 << 8),
    ("brinely", 4 << 8),
    ("spotty", 5 << 8),
    ("flopper", 1),
    ("stripey", 1 | 1 << 8),
    ("glitter", 1 | 2 << 8),
    ("blockfish", 1 | 3 << 8),
    ("betty", 1 | 4 << 8),
    ("clayfish", 1 | 5 << 8),
];

/// `DyeColor` names by id.
pub const DYE_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// `TropicalFish.packVariant(pattern, baseColor, patternColor)`, from a pattern's `packedId`
/// and the colors' ids.
pub fn pack_tropical_variant(pattern: i32, base: i32, pattern_color: i32) -> i32 {
    pattern & 65535 | (base & 0xFF) << 16 | (pattern_color & 0xFF) << 24
}

/// `TropicalFish.getPattern(packed)`: the index in [`TROPICAL_PATTERNS`] (`Pattern.byId`, `KOB`
/// for an unknown id).
pub fn tropical_pattern(packed: i32) -> usize {
    TROPICAL_PATTERNS.iter().position(|p| p.1 == packed & 65535).unwrap_or(0)
}

/// `TropicalFish.getBaseColor(packed)` and `getPatternColor(packed)`, as dye ids (`DyeColor.byId`
/// gives white for an unknown one).
pub fn tropical_colors(packed: i32) -> (usize, usize) {
    let c = |v: i32| if (0..16).contains(&v) { v as usize } else { 0 };
    (c(packed >> 16 & 0xFF), c(packed >> 24 & 0xFF))
}

/// `TropicalFish.COMMON_VARIANTS`: pattern index, base color id, pattern color id.
const COMMON_VARIANTS: [(usize, i32, i32); 22] = [
    (7, 1, 7),   // stripey, orange, gray
    (6, 7, 7),   // flopper, gray, gray
    (6, 7, 11),  // flopper, gray, blue
    (11, 0, 7),  // clayfish, white, gray
    (1, 11, 7),  // sunstreak, blue, gray
    (0, 1, 0),   // kob, orange, white
    (5, 6, 3),   // spotty, pink, light blue
    (9, 10, 4),  // blockfish, purple, yellow
    (11, 0, 14), // clayfish, white, red
    (5, 0, 4),   // spotty, white, yellow
    (8, 0, 7),   // glitter, white, gray
    (11, 0, 1),  // clayfish, white, orange
    (3, 9, 6),   // dasher, cyan, pink
    (4, 5, 3),   // brinely, lime, light blue
    (10, 14, 0), // betty, red, white
    (2, 7, 14),  // snooper, gray, red
    (9, 14, 0),  // blockfish, red, white
    (6, 0, 4),   // flopper, white, yellow
    (0, 14, 0),  // kob, red, white
    (1, 7, 0),   // sunstreak, gray, white
    (3, 9, 4),   // dasher, cyan, yellow
    (6, 4, 4),   // flopper, yellow, yellow
];

/// The packed id of `TropicalFish.COMMON_VARIANTS.get(index)`.
pub fn common_tropical_variant(index: usize) -> i32 {
    let (p, b, c) = COMMON_VARIANTS[index];
    pack_tropical_variant(TROPICAL_PATTERNS[p].1, b, c)
}

/// What a fish keeps: `AbstractFish.FROM_BUCKET`; a salmon's `DATA_TYPE`; a pufferfish's
/// `PUFF_STATE`, `inflateCounter` and `deflateTimer`; a tropical fish's
/// `DATA_ID_TYPE_VARIANT` and `isSchool`; a tadpole's `age`, `AGE_LOCKED` and
/// `ageLockParticleTimer`.
#[derive(Clone, Debug)]
pub struct FishExt {
    pub from_bucket: bool,
    pub age: i32,
    pub age_locked: bool,
    pub age_lock_particle_timer: i32,
    pub salmon_variant: SalmonVariant,
    pub puff_state: i32,
    pub inflate_counter: i32,
    pub deflate_timer: i32,
    pub tropical_variant: i32,
    pub is_school: bool,
}

impl MobExt for FishExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(crate) fn ext(sim: &Sim, i: usize) -> &FishExt {
    sim.mob_ext::<FishExt>(i).expect("a fish")
}

pub(crate) fn ext_mut(sim: &mut Sim, i: usize) -> &mut FishExt {
    sim.mob_ext_mut::<FishExt>(i).expect("a fish")
}

fn fish_type(sim: &Sim, i: usize) -> Option<FishType> {
    if !sim.is_mob(i) || sim.mob_ext::<FishExt>(i).is_none() {
        return None;
    }
    match sim.living(i).id.as_str() {
        "minecraft:cod" => Some(FishType::Cod),
        "minecraft:salmon" => Some(FishType::Salmon),
        "minecraft:pufferfish" => Some(FishType::Pufferfish),
        "minecraft:tropical_fish" => Some(FishType::TropicalFish),
        "minecraft:tadpole" => Some(FishType::Tadpole),
        _ => None,
    }
}

/// `Pufferfish.getScale(state)`.
fn puff_scale(state: i32) -> f32 {
    match state {
        0 => 0.5,
        1 => 0.7,
        _ => 1.0,
    }
}

/// `Pufferfish.SCARY_MOB`: anything but a creative player and the types in
/// `#not_scary_for_pufferfish`.
fn scary_mob(sim: &Sim, _fish: Option<usize>, target: usize) -> bool {
    if sim.is_player(target) && sim.is_creative(target) {
        return false;
    }
    !sim.entity_type_is(target, "minecraft:not_scary_for_pufferfish")
}

/// `Pufferfish.TARGETING_CONDITIONS`.
fn puff_targeting() -> Targeting {
    Targeting::non_combat().ignore_invisibility_testing().ignore_line_of_sight().selector(scary_mob)
}

/// `Entity.refreshDimensions` after a mob's size changed from `old` (a pufferfish puffing, a
/// goat landing from a long jump): grown, outside its first tick, it is moved by
/// `fudgePositionAfterSizeChange` to keep its old center.
pub(crate) fn refresh_dimensions(sim: &mut Sim, i: usize, old: (f32, f32)) {
    let new = sim.entities[i].size();
    let e = &sim.entities[i];
    let small = new.0 <= 4.0 && new.1 <= 4.0;
    if e.first_tick || e.no_physics || !small || !(new.0 > old.0 || new.1 > old.1) || sim.is_player(i) {
        return;
    }
    fudge_position_after_size_change(sim, i, old);
}

/// `Entity.fudgePositionAfterSizeChange(previous)`: a mob that has grown from `old` goes to the
/// free place nearest its old center, else, when it is both wider and higher, to the nearest one
/// at its old height. False when there is none.
pub(crate) fn fudge_position_after_size_change(sim: &mut Sim, i: usize, old: (f32, f32)) -> bool {
    let new = sim.entities[i].size();
    let p = sim.entities[i].pos;
    let center = [p[0], p[1] + old.1 as f64 / 2.0, p[2]];
    let wd = (new.0 - old.0).max(0.0) as f64 + 1.0e-6;
    let hd = (new.1 - old.1).max(0.0) as f64 + 1.0e-6;
    let around = |h: f64| {
        let [x, y, z] = center;
        [x - wd / 2.0, y - h / 2.0, z - wd / 2.0, x + wd / 2.0, y + h / 2.0, z + wd / 2.0]
    };
    let (w, h, old_h) = (new.0 as f64, new.1 as f64, old.1 as f64);
    if let Some(c) = sim.find_free_position(i, &around(hd), center, w, h, w) {
        sim.set_entity_pos(i, [c[0], c[1] - h / 2.0, c[2]]);
        true
    } else if new.0 > old.0
        && new.1 > old.1
        && let Some(c) = sim.find_free_position(i, &around(1.0e-6), center, w, old_h, w)
    {
        sim.set_entity_pos(i, [c[0], c[1] + (-old_h / 2.0 + 1.0e-6), c[2]]);
        true
    } else {
        false
    }
}

/// `Pufferfish.setPuffState`: the synched data changes only to a new value, and only then are
/// the dimensions refreshed.
fn set_puff_state(sim: &mut Sim, i: usize, state: i32) {
    if ext(sim, i).puff_state == state {
        return;
    }
    let old = sim.entities[i].size();
    ext_mut(sim, i).puff_state = state;
    refresh_dimensions(sim, i, old);
}

impl Sim {
    /// What `readAdditionalSaveData` of a salmon, a pufferfish and a tropical fish sets.
    pub(crate) fn load_fish(&mut self, i: usize, salmon: SalmonVariant, puff_state: i32, tropical: i32) {
        match fish_type(self, i) {
            Some(FishType::Salmon) => {
                let old = self.entities[i].size();
                ext_mut(self, i).salmon_variant = salmon;
                refresh_dimensions(self, i, old);
            }
            Some(FishType::Pufferfish) => set_puff_state(self, i, puff_state.min(2)),
            Some(FishType::TropicalFish) => {
                // `Variant(packed).getPackedId()`: an unknown pattern or dye is the first.
                let (base, pattern) = tropical_colors(tropical);
                let shape = TROPICAL_PATTERNS[tropical_pattern(tropical)].1;
                ext_mut(self, i).tropical_variant = pack_tropical_variant(shape, base as i32, pattern as i32);
            }
            _ => {}
        }
    }
}

/// `AbstractSchoolingFish.canRandomSwim`: not while following; any other fish always.
fn can_random_swim(sim: &Sim, i: usize) -> bool {
    match fish_type(sim, i) {
        Some(FishType::Pufferfish | FishType::Tadpole) | None => true,
        Some(_) => !sim.fish_is_follower(i),
    }
}

/// `AbstractFish.FishSwimGoal`: a `RandomSwimmingGoal(fish, 1.0, 40)` that only starts while
/// the fish may swim at random.
#[derive(Clone, Debug)]
pub struct FishSwimGoal {
    pub inner: RandomStrollGoal,
}

impl FishSwimGoal {
    pub fn new() -> FishSwimGoal {
        FishSwimGoal { inner: RandomStrollGoal::swimming(1.0, 40) }
    }
}

impl Default for FishSwimGoal {
    fn default() -> Self {
        Self::new()
    }
}

impl Goal for FishSwimGoal {
    goal_basics!("FishSwimGoal");

    fn flags(&self) -> Flags {
        self.inner.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        can_random_swim(sim, me) && self.inner.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.inner.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.inner.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.inner.stop(sim, me);
    }
}

/// `Pufferfish.PufferfishPuffGoal`: with something scary within 2 blocks, the fish starts
/// puffing up, and starts deflating once it is gone.
#[derive(Clone, Debug, Default)]
pub struct PufferfishPuffGoal;

impl Goal for PufferfishPuffGoal {
    goal_basics!("PufferfishPuffGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let area = inflate(&sim.entities[me].aabb(), 2.0, 2.0, 2.0);
        let t = puff_targeting();
        let near = sim.living_in(&area, EntityFilter::Living);
        near.into_iter().any(|j| sim.targeting_test(&t, Some(me), j))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let e = ext_mut(sim, me);
        e.inflate_counter = 1;
        e.deflate_timer = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).inflate_counter = 0;
    }
}

/// `makeSound(sound)` of a sound that is not null: the pitch is drawn.
fn make_sound(sim: &mut Sim, i: usize) {
    // RANDOM: `getVoicePitch()`: `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
    sim.voice_pitch(i);
}

impl Fish {
    /// `Pufferfish.tick` before `super.tick()`: puffing up while the puff goal runs, one stage
    /// at once and the second after 40 ticks; deflating a stage after 60 and the last after 100.
    fn pufferfish_tick(&self, sim: &mut Sim, i: usize) {
        // `isEffectiveAi`: a mob with AI.
        if !sim.is_alive(i) || sim.mob(i).no_ai {
            return;
        }
        let e = ext(sim, i).clone();
        if e.inflate_counter > 0 {
            if e.puff_state == 0 {
                make_sound(sim, i);
                set_puff_state(sim, i, 1);
            } else if e.inflate_counter > 40 && e.puff_state == 1 {
                make_sound(sim, i);
                set_puff_state(sim, i, 2);
            }
            ext_mut(sim, i).inflate_counter += 1;
        } else if e.puff_state != 0 {
            if e.deflate_timer > 60 && e.puff_state == 2 {
                make_sound(sim, i);
                set_puff_state(sim, i, 1);
            } else if e.deflate_timer > 100 && e.puff_state == 1 {
                make_sound(sim, i);
                set_puff_state(sim, i, 0);
            }
            ext_mut(sim, i).deflate_timer += 1;
        }
    }

    /// `Pufferfish.aiStep` after `super.aiStep()`: a puffed-up fish stings the scary mobs it
    /// touches.
    fn pufferfish_ai_step(&self, sim: &mut Sim, i: usize) {
        if !sim.is_alive(i) || ext(sim, i).puff_state <= 0 {
            return;
        }
        let area = inflate(&sim.entities[i].aabb(), 0.3, 0.3, 0.3);
        let t = puff_targeting();
        let near = sim.living_in(&area, EntityFilter::Living);
        let mut mobs = Vec::new();
        for j in near {
            if sim.is_mob(j) && sim.targeting_test(&t, Some(i), j) {
                mobs.push(sim.entities[j].uid);
            }
        }
        for uid in mobs {
            let Some(j) = sim.index_of(uid) else { continue };
            if sim.is_alive(j) {
                pufferfish_touch(sim, i, j);
                if !sim.is_alive(i) {
                    return;
                }
            }
        }
    }
}

/// `Pufferfish.touch(mob)`: hurt for 1 more than the puff state, then poisoned for 3 seconds a
/// state. The sting's sound draws nothing.
fn pufferfish_touch(sim: &mut Sim, i: usize, j: usize) {
    if !sim.teams_allow_damage(i, j) {
        return;
    }
    let puff = ext(sim, i).puff_state;
    let uid = sim.entities[i].uid;
    let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(uid), causing: Some(uid), at: None };
    if sim.living_hurt(j, &src, (1 + puff) as f32) {
        let target = sim.entities[j].uid;
        sim.add_effect(target, "minecraft:poison", 60 * puff, 0);
    }
}

impl MobKind for Fish {
    /// `Salmon.applyImplicitComponent` (its size) and `TropicalFish`'s (its pattern and two
    /// colours, each put into the packed variant on its own).
    fn apply_item_component(&self, sim: &mut Sim, i: usize, key: &str, value: &Nbt) -> bool {
        let Nbt::String(name) = value else { return false };
        let name = name.trim_start_matches("minecraft:");
        match (self.0, key) {
            (FishType::Salmon, "minecraft:salmon/size") => {
                let v = [SalmonVariant::Small, SalmonVariant::Medium, SalmonVariant::Large].into_iter().find(|v| v.name() == name);
                if let Some(v) = v {
                    ext_mut(sim, i).salmon_variant = v;
                }
                true
            }
            (FishType::TropicalFish, "minecraft:tropical_fish/pattern") => {
                let v = ext(sim, i).tropical_variant;
                let (b, c) = tropical_colors(v);
                if let Some(p) = TROPICAL_PATTERNS.iter().find(|p| p.0 == name) {
                    ext_mut(sim, i).tropical_variant = pack_tropical_variant(p.1, b as i32, c as i32);
                }
                true
            }
            (FishType::TropicalFish, "minecraft:tropical_fish/base_color" | "minecraft:tropical_fish/pattern_color") => {
                let v = ext(sim, i).tropical_variant;
                let (mut b, mut c) = tropical_colors(v);
                if let Some(k) = DYE_COLORS.iter().position(|d| *d == name) {
                    if key.ends_with("base_color") {
                        b = k;
                    } else {
                        c = k;
                    }
                    let pattern = TROPICAL_PATTERNS[tropical_pattern(v)].1;
                    ext_mut(sim, i).tropical_variant = pack_tropical_variant(pattern, b as i32, c as i32);
                }
                true
            }
            _ => false,
        }
    }

    /// `AbstractFish.loadFromBucketTag` (nothing of its own) or `Tadpole`'s (its age and age
    /// lock), then `setFromBucket(true)`, which a tadpole ignores.
    fn load_from_bucket(&self, sim: &mut Sim, i: usize, tag: &std::collections::HashMap<String, Nbt>) {
        if self.0 == FishType::Tadpole {
            if let Some(Nbt::Int(a)) = tag.get("Age") {
                ext_mut(sim, i).age = *a;
            }
            ext_mut(sim, i).age_locked = matches!(tag.get("AgeLocked"), Some(Nbt::Byte(b)) if *b != 0);
            return;
        }
        ext_mut(sim, i).from_bucket = true;
    }

    /// `AbstractFish.registerGoals` (panic, keeping away from players who are not spectators,
    /// swimming about), then `AbstractSchoolingFish`'s flock goal, which draws its first wait, or
    /// `Pufferfish`'s puff goal.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        {
            let g = &mut sim.mob_mut(i).goals;
            g.add(0, PanicGoal::new(1.25));
            // `EntitySelector.NO_SPECTATORS`.
            g.add(2, AvoidEntityGoal::with_predicate(EntityFilter::Player, 8.0, 1.6, 1.4, |s, j| !s.is_spectator(j)));
            g.add(4, FishSwimGoal::new());
        }
        if self.schooling() {
            let flock = FollowFlockLeaderGoal::new(sim, i);
            sim.mob_mut(i).goals.add(5, flock);
        } else if self.0 == FishType::Pufferfish {
            sim.mob_mut(i).goals.add(1, PufferfishPuffGoal);
        }
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(FishExt {
            // `Tadpole.fromBucket`: always.
            from_bucket: self.0 == FishType::Tadpole,
            age: 0,
            age_locked: false,
            age_lock_particle_timer: 0,
            salmon_variant: SalmonVariant::Medium,
            puff_state: 0,
            inflate_counter: 0,
            deflate_timer: 0,
            // `TropicalFish.DEFAULT_VARIANT`: kob, white on white.
            tropical_variant: 0,
            is_school: true,
        }))
    }

    /// `WaterAnimal`'s constructor: water costs nothing to path through. (`Salmon` and
    /// `Pufferfish` refresh their dimensions, which their state gives.)
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.mob_mut(i).set_malus(PathType::Water, 0.0);
    }

    /// `AbstractFish.createNavigation`: `WaterBoundPathNavigation`, not breaching.
    fn nav_kind(&self) -> NavKind {
        NavKind::WaterBound { allow_breaching: false }
    }

    /// `AbstractFish.FishMoveControl`; a tadpole's `SmoothSwimmingMoveControl`.
    fn move_kind(&self) -> MoveKind {
        if self.0 == FishType::Tadpole {
            return MoveKind::SmoothSwimming {
                max_turn_x: 85,
                max_turn_y: 10,
                in_water_speed: 0.02,
                outside_water_speed: 0.1,
                gravity: true,
            };
        }
        MoveKind::Custom
    }

    /// A tadpole's `SmoothSwimmingLookControl(10)`.
    fn look_kind(&self) -> LookKind {
        if self.0 == FishType::Tadpole {
            LookKind::SmoothSwimming { max_y_rot_from_center: 10 }
        } else {
            LookKind::Default { reset_x_rot: true }
        }
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        (self.0 == FishType::Tadpole).then(|| super::frog::tadpole_brain(sim, i))
    }

    /// `Tadpole.customServerAiStep`: the brain, then `TadpoleAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        if self.0 == FishType::Tadpole {
            sim.brain_tick(i);
            if sim.is_living(i) && sim.brain_of(i).is_some() {
                sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Idle]);
            }
        }
    }

    /// `AbstractFish.mobInteract`: a water bucket scoops it up (`Bucketable.bucketMobPickup`);
    /// a tadpole first eats its food or takes a golden dandelion.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        if self.0 == FishType::Tadpole && super::frog::tadpole_interact(sim, i, player, hand) {
            return true;
        }
        let Some(held) = sim.living(player).item(hand).cloned() else { return false };
        let uid = sim.entities[i].uid;
        match sim.bucket_fish(uid, &held) {
            Some(filled) => {
                sim.player_filled_result(player, hand, filled, false);
                true
            }
            None => false,
        }
    }

    /// `finalizeSpawn`: a salmon's size from its own generator first; `Mob`'s; a tropical
    /// fish's variant from the level's after. `AbstractSchoolingFish` makes the school's group
    /// data, with this fish its leader (`/summon` passes none, so it never follows one).
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if self.0 == FishType::Salmon {
            // RANDOM: `WeightedList.getRandom(this.random)` over small 30, medium 50, large 15:
            // `random.nextInt(95)` on the salmon's own generator.
            let r = sim.entities[i].random.next_int(95);
            let v = if r < 30 {
                SalmonVariant::Small
            } else if r < 80 {
                SalmonVariant::Medium
            } else {
                SalmonVariant::Large
            };
            // `setVariant`, whose dimensions refresh in the first tick, where nothing moves.
            ext_mut(sim, i).salmon_variant = v;
            let p = sim.entities[i].block_pos();
            sim.chance(p, "a salmon's size is drawn by chance");
        }
        sim.mob_finalize_spawn(i, reason);
        // `AbstractSchoolingFish.finalizeSpawn`: the first of a group leads, the rest follow it.
        let uid = sim.entities[i].uid;
        let given = sim.group_data().map(|g| g.kind);
        if let Some(GroupKind::School(leader) | GroupKind::TropicalFish(leader, _)) = given {
            if let Some(l) = sim.index_of(leader) {
                sim.fish_start_following(i, l);
            }
        } else if sim.entity_is_class(i, "AbstractSchoolingFish") {
            sim.start_group(GroupData::new(GroupKind::School(uid), None));
        }
        if let (FishType::TropicalFish, Some(GroupKind::TropicalFish(_, v))) = (self.0, given) {
            ext_mut(sim, i).tropical_variant = v;
        } else if self.0 == FishType::TropicalFish {
            // RANDOM: `random.nextFloat() < 0.9` on `level.getRandom()`.
            let common = (sim.random.next_float() as f64) < 0.9;
            let v = if common {
                // RANDOM: `Util.getRandom(COMMON_VARIANTS, random)`: `random.nextInt(22)`.
                common_tropical_variant(sim.random.next_int(COMMON_VARIANTS.len() as i32) as usize)
            } else {
                ext_mut(sim, i).is_school = false;
                // RANDOM: `Util.getRandom(patterns, random)`, then the base and pattern
                // colors: `random.nextInt(12)`, `random.nextInt(16)`, `random.nextInt(16)`.
                let p = sim.random.next_int(12) as usize;
                let b = sim.random.next_int(16);
                let c = sim.random.next_int(16);
                pack_tropical_variant(TROPICAL_PATTERNS[p].1, b, c)
            };
            ext_mut(sim, i).tropical_variant = v;
            if common {
                sim.start_group(GroupData::new(GroupKind::TropicalFish(uid, v), None));
            }
            let p = sim.entities[i].block_pos();
            sim.chance(p, "a tropical fish's variant is drawn by chance");
        }
    }

    /// `WaterAnimal.AMBIENT_SOUND_INTERVAL`.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    /// A pufferfish and a tadpole have no ambient sound (`Mob.getAmbientSound`); the others
    /// have theirs.
    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        !matches!(self.0, FishType::Pufferfish | FishType::Tadpole)
    }

    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        if self.0 == FishType::Pufferfish {
            self.pufferfish_tick(sim, i);
        }
    }

    /// `AbstractSchoolingFish.tick` after `super.tick()`: now and then a leader with followers
    /// counts the fish of its class within 8, and alone, forgets its school.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !self.schooling() || !sim.fish_has_followers(i) {
            return;
        }
        // RANDOM: `this.level().getRandom().nextInt(200) == 1`.
        if sim.random.next_int(200) != 1 {
            return;
        }
        let area = inflate(&sim.entities[i].aabb(), 8.0, 8.0, 8.0);
        let near = sim.living_in(&area, EntityFilter::Living);
        let n = near.into_iter().filter(|&j| sim.is_mob(j) && sim.same_class(i, j)).count();
        if n <= 1 {
            sim.mob_mut(i).school_size = 1;
        }
    }

    /// `AbstractFish.aiStep` before `super.aiStep()`: on the ground out of water, it flops: a
    /// hop up and a little to the side, and its flop sound.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let e = &sim.entities[i];
        if sim.is_in_water(i) || !e.on_ground || !e.vertical_collision {
            return;
        }
        // RANDOM: `(this.random.nextFloat() * 2.0F - 1.0F) * 0.05F` for x, then the same for z.
        let r = &mut sim.entities[i].random;
        let x = (r.next_float() * 2.0 - 1.0) * 0.05;
        let z = (r.next_float() * 2.0 - 1.0) * 0.05;
        let e = &mut sim.entities[i];
        e.vel[0] += x as f64;
        e.vel[1] += 0.4f32 as f64;
        e.vel[2] += z as f64;
        e.on_ground = false;
        // `makeSound(getFlopSound())`.
        make_sound(sim, i);
        let p = sim.entities[i].block_pos();
        sim.chance(p, "a fish on land flops a way drawn by chance");
    }

    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        match self.0 {
            FishType::Pufferfish => self.pufferfish_ai_step(sim, i),
            FishType::Tadpole => super::frog::tadpole_ai_step(sim, i),
            _ => {}
        }
    }

    /// `AbstractFish.removeWhenFarAway`: not when from a bucket or named.
    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !ext(sim, i).from_bucket && !sim.mob(i).named
    }

    /// `AbstractFish.requiresCustomPersistence`: from a bucket.
    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).from_bucket
    }

    /// `AbstractSchoolingFish.getMaxSchoolSize`: `AbstractFish.getMaxSpawnClusterSize`, 8, or a
    /// salmon's 5.
    fn max_school_size(&self) -> i32 {
        if self.0 == FishType::Salmon { 5 } else { 8 }
    }

    /// `AbstractFish.FishMoveControl.tick`: a fish with its eyes in water rises a little; on its
    /// way it speeds up gently, swims up or down toward the target and turns toward it.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if sim.entities[i].eye_in_water {
            sim.entities[i].vel[1] += 0.005;
        }
        let mc = sim.mob(i).move_control.clone();
        if mc.operation == Operation::MoveTo && !sim.mob_nav_done(i) {
            let speed = sim.living(i).attributes.value("minecraft:movement_speed");
            let target_speed = (mc.speed_modifier * speed) as f32;
            let now = sim.living(i).speed;
            // `Mth.lerp(0.125F, getSpeed(), targetSpeed)`.
            sim.mob_set_speed(i, now + 0.125 * (target_speed - now));
            let p = sim.entities[i].pos;
            let (xd, yd, zd) = (mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]);
            if yd != 0.0 {
                let dd = (xd * xd + yd * yd + zd * zd).sqrt();
                let s = sim.living(i).speed as f64;
                sim.entities[i].vel[1] += s * (yd / dd) * 0.1;
            }
            if xd != 0.0 || zd != 0.0 {
                let y_rot_d = yaw_toward(xd, zd);
                let l = sim.living_mut(i);
                l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
                l.y_body_rot = l.y_rot;
            }
        } else {
            sim.mob_set_speed(i, 0.0);
        }
    }

    /// `Salmon.getDefaultDimensions` and `Pufferfish.getDefaultDimensions`.
    fn dims_scale(&self, m: &MobState) -> f32 {
        let Some(e) = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<FishExt>()) else { return 1.0 };
        match self.0 {
            FishType::Salmon => e.salmon_variant.scale(),
            FishType::Pufferfish => puff_scale(e.puff_state),
            _ => 1.0,
        }
    }

    /// `WaterAnimal.handleAirSupply`, after `Mob.baseTick`: out of water it loses a breath a
    /// tick from where it started the tick, and drowns at -20 (2 damage, back to 0); in water
    /// its air is full again.
    fn base_tick_post(&self, sim: &mut Sim, i: usize, pre_air: i32) {
        if sim.is_alive(i) && !sim.is_in_water(i) {
            sim.living_mut(i).air = pre_air - 1;
            // `shouldTakeDrowningDamage`.
            if sim.living(i).air <= -20 {
                sim.living_mut(i).air = 0;
                sim.living_hurt(i, &DamageSource::of("minecraft:drown"), 2.0);
            }
        } else {
            sim.living_mut(i).air = 300;
        }
    }

    /// `AbstractFish.travelInWater`: it swims slowly with its input, slows by a tenth, and with
    /// no target sinks a little.
    fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        sim.move_relative(i, 0.01, input);
        let v = sim.entities[i].vel;
        sim.entity_move(i, v);
        if !sim.entities[i].alive {
            return true;
        }
        let v = &mut sim.entities[i].vel;
        *v = [v[0] * 0.9, v[1] * 0.9, v[2] * 0.9];
        if sim.mob_target(i).is_none() {
            sim.entities[i].vel[1] += -0.005;
        }
        true
    }

    /// `WaterAnimal.isPushedByFluid`.
    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }
}

impl Sim {
    /// A player holding `held` uses fish `uid` (`AbstractFish.mobInteract`): with a water
    /// bucket it scoops the fish up (`Bucketable.bucketMobPickup`) and the fish is gone. Returns
    /// the filled bucket, with the fish's data (`saveToBucketTag`), which `createFilledResult`
    /// puts in the player's hand for a single bucket; the player's inventory is not simulated.
    /// `None` when the fish is not taken.
    pub fn bucket_fish(&mut self, uid: u64, held: &Stack) -> Option<Stack> {
        let i = self.index_of(uid)?;
        let kind = fish_type(self, i)?;
        // `canBePickedUpWithBucket`.
        if held.item != "minecraft:water_bucket" || held.count == 0 || !self.is_alive(i) {
            return None;
        }
        // `playSound(getPickupSound(), 1.0F, 1.0F)` draws nothing.
        let item = match kind {
            FishType::Cod => "minecraft:cod_bucket",
            FishType::Salmon => "minecraft:salmon_bucket",
            FishType::Pufferfish => "minecraft:pufferfish_bucket",
            FishType::TropicalFish => "minecraft:tropical_fish_bucket",
            FishType::Tadpole => "minecraft:tadpole_bucket",
        };
        let mut bucket = self.stack_of(item);
        let mut data = bucket_default_data(self, i);
        if kind == FishType::Tadpole {
            // `Tadpole.saveToBucketTag`.
            let e = ext(self, i);
            data.insert("Age".to_string(), Nbt::Int(e.age));
            data.insert("AgeLocked".to_string(), Nbt::Byte(e.age_locked as i8));
        }
        let mut comps = std::collections::HashMap::new();
        comps.insert("minecraft:bucket_entity_data".to_string(), Nbt::Compound(data));
        let e = ext(self, i);
        match kind {
            FishType::Salmon => {
                comps.insert("minecraft:salmon/size".to_string(), Nbt::String(e.salmon_variant.name().into()));
            }
            FishType::TropicalFish => {
                let v = e.tropical_variant;
                let (b, c) = tropical_colors(v);
                let pattern = TROPICAL_PATTERNS[tropical_pattern(v)].0;
                comps.insert("minecraft:tropical_fish/pattern".to_string(), Nbt::String(pattern.into()));
                comps.insert("minecraft:tropical_fish/base_color".to_string(), Nbt::String(DYE_COLORS[b].into()));
                comps.insert("minecraft:tropical_fish/pattern_color".to_string(), Nbt::String(DYE_COLORS[c].into()));
            }
            _ => {}
        }
        bucket.components = Some(to_snbt(&Nbt::Compound(comps)));
        // `discard()`.
        self.remove_entity(i);
        Some(bucket)
    }

    /// Marks fish `uid` as let out of a bucket (`setFromBucket`, as `MobBucketItem` does), so it
    /// never despawns.
    pub fn fish_set_from_bucket(&mut self, uid: u64, from_bucket: bool) {
        // `Tadpole.setFromBucket` does nothing.
        if let Some(i) = self.index_of(uid)
            && fish_type(self, i).is_some_and(|t| t != FishType::Tadpole)
        {
            ext_mut(self, i).from_bucket = from_bucket;
        }
    }

    /// A player `player` touches pufferfish `fish` (`Pufferfish.playerTouch`, which the
    /// player's own `aiStep` calls for what its box meets). A puffed-up fish stings: 1 more damage than its
    /// puff state, and poison for 3 seconds a state. Returns whether the player was hurt.
    pub fn pufferfish_touch_player(&mut self, fish: u64, player: u64) -> bool {
        let (Some(i), Some(j)) = (self.index_of(fish), self.index_of(player)) else { return false };
        if fish_type(self, i) != Some(FishType::Pufferfish) || !self.is_player(j) || !self.teams_allow_damage(i, j) {
            return false;
        }
        let puff = ext(self, i).puff_state;
        let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(fish), causing: Some(fish), at: None };
        if puff > 0 && self.living_hurt(j, &src, (1 + puff) as f32) {
            // `ClientboundGameEventPacket.PUFFER_FISH_STING` goes to the player's client.
            self.add_effect(player, "minecraft:poison", 60 * puff, 0);
            return true;
        }
        false
    }

    /// A fish's own state, by its id.
    pub fn fish_ext(&self, uid: u64) -> Option<&FishExt> {
        let i = self.index_of(uid)?;
        if !self.is_mob(i) {
            return None;
        }
        self.mob_ext::<FishExt>(i)
    }

    /// A fish's own state to change, by its id.
    pub fn fish_ext_mut(&mut self, uid: u64) -> Option<&mut FishExt> {
        let i = self.index_of(uid)?;
        if !self.is_mob(i) {
            return None;
        }
        self.mob_ext_mut::<FishExt>(i)
    }
}

/// `Bucketable.saveDefaultDataToBucketTag`: the flags that are set, and the health.
pub(crate) fn bucket_default_data(sim: &Sim, i: usize) -> std::collections::HashMap<String, Nbt> {
    let mut data = std::collections::HashMap::new();
    let m = sim.mob(i);
    let l = sim.living(i);
    for (on, key) in [
        (m.no_ai, "NoAI"),
        (l.silent, "Silent"),
        (l.no_gravity, "NoGravity"),
        (l.invulnerable, "Invulnerable"),
        (m.persistent, "PersistenceRequired"),
    ] {
        if on {
            data.insert(key.to_string(), Nbt::Byte(1));
        }
    }
    data.insert("Health".to_string(), rdk_core::nbt::float(l.health));
    data
}
