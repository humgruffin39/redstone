//! `Cat` and `Ocelot`. A stray cat shies from players; fish tame it one time in three (a
//! callable [`Sim::interact_mob`]), after which it sits when told, follows its owner, lies on
//! beds and furnaces, sits on chests and joins its sleeping owner in bed. An ocelot shies from
//! players until one feeds it while it is tempted, which makes it trust players one time in
//! three.

use super::farm_util::mob_loot_params;
use super::tamable::TamableAnimalPanicGoal;
use super::wolf::{baby_turtle_on_land, dye_color, mixed_color};
use crate::Sim;
use crate::entity::{Entity, EntityKind};
use crate::fluids::FluidKind;
use crate::goal_basics;
use crate::living::{Modifier, Operation, Slot};
use crate::mob::goal::{Flags, Goal, Selector};
use crate::mob::goals::{
    AvoidEntityGoal, BreedGoal, CatLieOnBlockGoal, CatSitOnBlockGoal, FloatGoal, FollowOwnerGoal, LeapAtTargetGoal,
    LookAtPlayerGoal, NearestAttackableTargetGoal, NonTameRandomTargetGoal, OcelotAttackGoal, RandomStrollGoal,
    SitWhenOrderedToGoal, TemptGoal, item_in_tag,
};
use crate::mob::util::{adjusted_tick_delay, cos, sin};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use rdk_core::{Dir, Pos};
use std::any::Any;

/// The `cat_variant` registry in id order, as `VariantUtils` filters it.
pub(crate) const CAT_VARIANTS: [&str; 11] = [
    "minecraft:all_black",
    "minecraft:black",
    "minecraft:british_shorthair",
    "minecraft:calico",
    "minecraft:jellie",
    "minecraft:persian",
    "minecraft:ragdoll",
    "minecraft:red",
    "minecraft:siamese",
    "minecraft:tabby",
    "minecraft:white",
];

/// The `cat_sound_variant` registry in id order.
pub(crate) const CAT_SOUND_VARIANTS: [&str; 2] = ["minecraft:classic", "minecraft:royal"];

/// What `Cat` and `Ocelot` keep of their own.
#[derive(Clone, Debug)]
pub struct FelineExt {
    /// `Cat.getVariant`.
    pub variant: &'static str,
    /// `Cat.getSoundVariant`.
    pub sound_variant: &'static str,
    /// `Cat.getCollarColor`, as a dye color name.
    pub collar: String,
    /// `Cat.isLying`.
    pub lying: bool,
    /// `Cat.isRelaxStateOne`.
    pub relax_state_one: bool,
    /// `Ocelot.isTrusting`.
    pub trusting: bool,
    /// `Pose.CROUCHING`, which `customServerAiStep` sets while sneaking up at 0.6.
    pub crouching: bool,
    /// `Entity.isSprinting` and `isSwimming`.
    pub(crate) sprinting: bool,
    pub(crate) swimming: bool,
}

impl Default for FelineExt {
    fn default() -> FelineExt {
        FelineExt {
            variant: "minecraft:black",
            sound_variant: "minecraft:classic",
            collar: "red".to_string(),
            lying: false,
            relax_state_one: false,
            trusting: false,
            crouching: false,
            sprinting: false,
            swimming: false,
        }
    }
}

impl MobExt for FelineExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    /// Whether cat or ocelot `i` is creeping (`Pose.CROUCHING`).
    pub(crate) fn feline_crouching(&self, i: usize) -> bool {
        self.mob_ext::<FelineExt>(i).is_some_and(|e| e.crouching)
    }

    /// Whether entity `i` is a sprinting cat or ocelot.
    pub(crate) fn feline_sprinting(&self, i: usize) -> bool {
        self.is_mob(i) && self.mob_ext::<FelineExt>(i).is_some_and(|e| e.sprinting)
    }

    /// `Entity.updateSwimming` of a cat or ocelot, which swims on as long as it sprints in water
    /// once its eyes have been under.
    fn feline_update_swimming(&mut self, i: usize) {
        let e = &self.entities[i];
        let in_water = if ext(self, i).swimming {
            e.in_water > 0.0
        } else {
            e.eye_in_water && self.fluid_at(e.block_pos()).is_some_and(|f| f.kind == FluidKind::Water)
        };
        let swims = self.feline_sprinting(i) && in_water && self.entities[i].vehicle.is_none();
        ext_mut(self, i).swimming = swims;
    }
}

fn ext(sim: &Sim, i: usize) -> &FelineExt {
    sim.mob_ext::<FelineExt>(i).expect("a cat or ocelot")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut FelineExt {
    sim.mob_ext_mut::<FelineExt>(i).expect("a cat or ocelot")
}

/// The cat or ocelot state of mob `uid`.
pub fn feline_ext(sim: &Sim, uid: u64) -> Option<&FelineExt> {
    sim.index_of(uid).filter(|&i| sim.is_mob(i)).and_then(|i| sim.mob_ext::<FelineExt>(i))
}

impl Sim {
    /// `customServerAiStep` of cats and ocelots: crouching while creeping at 0.6, sprinting at
    /// 1.33 (`setSprinting`, which adds the sprinting speed modifier).
    fn feline_server_ai_step(&mut self, i: usize) {
        let mc = &self.mob(i).move_control;
        let speed = if mc.has_wanted() { Some(mc.speed_modifier) } else { None };
        let crouch = speed == Some(0.6);
        let sprint = speed == Some(1.33);
        let e = ext_mut(self, i);
        (e.crouching, e.sprinting) = (crouch, sprint);
        let attrs = &mut self.living_mut(i).attributes;
        attrs.remove_modifier("minecraft:movement_speed", "minecraft:sprinting");
        if sprint {
            let m = Modifier {
                id: "minecraft:sprinting".to_string(),
                amount: 0.3f32 as f64,
                op: Operation::AddMultipliedTotal,
            };
            attrs.add_modifier("minecraft:movement_speed", m);
        }
    }

    /// `Cat.reassessTameGoals`: the goal of avoiding players, at priority 4 for a stray only.
    pub(crate) fn cat_reassess_tame_goals(&mut self, i: usize) {
        self.remove_goals(i, Selector::Goals, |g| g.name() == "CatAvoidEntityGoal");
        if !self.is_tame(i) {
            let g = AvoidEntityGoal::new(EntityFilter::Player, 16.0, 0.8, 1.33);
            self.mob_mut(i).goals.add(4, FelineAvoidEntityGoal { base: g, name: "CatAvoidEntityGoal" });
        }
    }

    /// `Ocelot.reassessTrustingGoals`: the goal of avoiding players, at priority 4 unless
    /// trusting.
    fn ocelot_reassess_trusting_goals(&mut self, i: usize) {
        self.remove_goals(i, Selector::Goals, |g| g.name() == "OcelotAvoidEntityGoal");
        if !ext(self, i).trusting {
            let g = AvoidEntityGoal::new(EntityFilter::Player, 16.0, 0.8, 1.33);
            self.mob_mut(i).goals.add(4, FelineAvoidEntityGoal { base: g, name: "OcelotAvoidEntityGoal" });
        }
    }

    /// `Ocelot.setTrusting`.
    pub(crate) fn ocelot_set_trusting(&mut self, i: usize, trusting: bool) {
        ext_mut(self, i).trusting = trusting;
        self.ocelot_reassess_trusting_goals(i);
    }

    /// `Cat.tryToTame`: one fish in three tames the cat, which then sits.
    fn cat_try_to_tame(&mut self, i: usize, player: usize) {
        // RANDOM: `this.random.nextInt(3) == 0`.
        if self.entities[i].random.next_int(3) == 0 {
            self.tamable_tame(i, player);
            self.cat_reassess_tame_goals(i);
            self.tamable_set_ordered_to_sit(i, true);
        }
        // `broadcastEntityEvent(7 or 6)`: the client draws the particles.
    }
}

/// `minecraft:cat`.
#[derive(Debug)]
pub struct Cat;

/// `i -> i.is(ItemTags.CAT_FOOD)`.
fn cat_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:cat_food")
}

/// `i -> i.is(ItemTags.OCELOT_FOOD)`.
fn ocelot_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:ocelot_food")
}

impl MobKind for Cat {
    fn update_swimming(&self, sim: &mut Sim, i: usize) {
        sim.feline_update_swimming(i);
    }

    fn is_swimming(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).swimming
    }

    /// `Cat.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(1, float);
        g.add(1, TamableAnimalPanicGoal::new(1.5, "minecraft:panic_causes"));
        g.add(2, SitWhenOrderedToGoal::new());
        g.add(3, CatRelaxOnOwnerGoal::default());
        g.add(4, CatTemptGoal { base: TemptGoal::new(0.6, cat_food, true), selected_player: None });
        g.add(5, CatLieOnBlockGoal::new(1.1, 8));
        g.add(6, FollowOwnerGoal::new(1.0, 10.0, 5.0));
        g.add(7, CatSitOnBlockGoal::new(0.8));
        g.add(8, LeapAtTargetGoal::new(0.3));
        g.add(9, OcelotAttackGoal::new());
        g.add(10, BreedGoal::new(0.8));
        g.add(11, RandomStrollGoal::water_avoiding_with(0.8, 1.0000001E-5));
        g.add(12, LookAtPlayerGoal::new(EntityFilter::Player, 10.0));
        let t = &mut sim.mob_mut(i).targets;
        t.add(1, NonTameRandomTargetGoal::new(EntityFilter::Type("minecraft:rabbit"), false, None));
        t.add(
            1,
            NonTameRandomTargetGoal::new(EntityFilter::Type("minecraft:turtle"), false, Some(baby_turtle_on_land)),
        );
    }

    /// The constructor's `reassessTameGoals`.
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.cat_reassess_tame_goals(i);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(FelineExt::default()))
    }

    /// `Cat.finalizeSpawn`: `AgeableMob`'s first, then the variant for the place and a sound
    /// variant, from the level's generator.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.mob_finalize_spawn(i, reason);
        let p = sim.entities[i].block_pos();
        let chosen = sim.select_variant("minecraft:cat_variant", p);
        // Game data without the registry has vanilla's.
        // RANDOM: `VariantUtils.selectVariantToSpawn`: `Util.getRandomSafe` over the variants
        // of the highest priority that fit. `all_black` fits at priority 1 in a swamp hut and at
        // 0 under a moon at least 0.9 bright (the full moon); the other ten fit at 0 anywhere.
        let full = sim.moon_brightness() >= 0.9;
        let v = if let Some(v) = chosen {
            v
        } else if sim.in_structure_piece(p, "minecraft:cats_spawn_as_black") {
            sim.random.next_int(1);
            CAT_VARIANTS[0]
        } else if full {
            CAT_VARIANTS[sim.random.next_int(11) as usize]
        } else {
            CAT_VARIANTS[1 + sim.random.next_int(10) as usize]
        };
        // RANDOM: `CatSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)`,
        // `nextInt(2)` over `classic` and `royal`.
        let s = CAT_SOUND_VARIANTS[sim.random.next_int(2) as usize];
        let e = ext_mut(sim, i);
        e.variant = v;
        e.sound_variant = s;
        if sim.generated_structures().is_empty() {
            sim.note(p, "a cat in a swamp hut would be all black; the simulator is told of no structures");
        }
    }

    /// `playAmbientSound` with `Cat.getAmbientSound`: a tame cat not in love draws between
    /// the purreow and the plain sound.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if sim.is_tame(i) && !sim.animal_in_love(i) {
            // RANDOM: `this.random.nextInt(4) == 0`.
            sim.entities[i].random.next_int(4);
        }
        sim.voice_pitch(i);
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.feline_server_ai_step(i);
    }

    /// `Cat.tick` after `super.tick()`: `handleLieDown`'s purr while lying or relaxing, every
    /// five ticks, with a drawn volume.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        let e = ext(sim, i);
        if (e.lying || e.relax_state_one) && sim.entities[i].ticks.is_multiple_of(5) {
            let r = &mut sim.entities[i].random;
            // RANDOM: `0.6F + 0.4F * (this.random.nextFloat() - this.random.nextFloat())`.
            r.next_float();
            r.next_float();
        }
        // The beg-for-food sound draws nothing, and nothing on the server reads
        // `isLyingOnTopOfSleepingPlayer`.
    }

    /// `Cat.mobInteract`.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let st = sim.living(player).item(hand).cloned();
        if sim.is_tame(i) {
            if sim.tamable_is_owned_by(i, player) {
                if st.as_ref().is_some_and(|s| item_in_tag(sim, s, "minecraft:cat_collar_dyes")) {
                    let c = st.as_ref().and_then(dye_color).map(str::to_string);
                    if let Some(c) = c
                        && c != ext(sim, i).collar
                    {
                        ext_mut(sim, i).collar = c;
                        sim.use_player_item(player, hand);
                        sim.mob_mut(i).persistent = true;
                        return true;
                    }
                } else if let Some(s) = &st
                    && cat_food(sim, s)
                    && sim.living(i).health < sim.living(i).max_health()
                {
                    sim.tamable_feed(i, player, hand, s, 1.0, 1.0);
                    return true;
                }
                if !sim.animal_mob_interact(i, player, hand) {
                    sim.tamable_set_ordered_to_sit(i, !sim.mob(i).ordered_to_sit);
                }
                return true;
            }
        } else if st.as_ref().is_some_and(|s| cat_food(sim, s)) {
            sim.use_player_item(player, hand);
            sim.cat_try_to_tame(i, player);
            sim.mob_mut(i).persistent = true;
            return true;
        }
        let used = sim.animal_mob_interact(i, player, hand);
        if used {
            sim.mob_mut(i).persistent = true;
        }
        used
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        cat_food(sim, stack)
    }

    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.tamable_can_attack(i, target)
    }

    /// `Cat.removeWhenFarAway`: a stray older than 2400 ticks.
    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !sim.is_tame(i) && sim.entities[i].ticks > 2400
    }

    /// `Cat.BABY_DIMENSIONS`.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.3, 0.35, 0.34375))
    }

    /// `Cat.getBreedOffspring`: either parent's variant, and from a tame parent its owner and
    /// a mixed collar.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:cat", at, &opts)?;
        let c = sim.index_of(uid)?;
        // RANDOM: `this.random.nextBoolean()`: this parent's variant, or the partner's.
        let v = if sim.entities[i].random.next_bool() { ext(sim, i).variant } else { ext(sim, partner).variant };
        ext_mut(sim, c).variant = v;
        if sim.is_tame(i) {
            sim.mob_mut(c).owner = sim.mob(i).owner;
            sim.cat_reassess_tame_goals(c);
            let (a, b) = (ext(sim, i).collar.clone(), ext(sim, partner).collar.clone());
            let mixed = mixed_color(sim, &a, &b);
            ext_mut(sim, c).collar = mixed;
        }
        Some(c)
    }

    /// `Cat.canMate`: both tame cats, then `Animal`'s.
    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        sim.is_tame(i)
            && sim.living(partner).id == "minecraft:cat"
            && sim.is_tame(partner)
            && sim.animal_can_mate_default(i, partner)
    }

    fn is_lying(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).lying
    }

    fn set_lying(&self, sim: &mut Sim, i: usize, lying: bool) {
        ext_mut(sim, i).lying = lying;
    }
}

/// `minecraft:ocelot`.
#[derive(Debug)]
pub struct Ocelot;

impl MobKind for Ocelot {
    fn update_swimming(&self, sim: &mut Sim, i: usize) {
        sim.feline_update_swimming(i);
    }

    fn is_swimming(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).swimming
    }

    /// `Ocelot.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(1, float);
        g.add(3, OcelotTemptGoal { base: TemptGoal::new(0.6, ocelot_food, true) });
        g.add(7, LeapAtTargetGoal::new(0.3));
        g.add(8, OcelotAttackGoal::new());
        g.add(9, BreedGoal::new(0.8));
        g.add(10, RandomStrollGoal::water_avoiding_with(0.8, 1.0000001E-5));
        g.add(11, LookAtPlayerGoal::new(EntityFilter::Player, 10.0));
        let t = &mut sim.mob_mut(i).targets;
        t.add(1, NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:chicken"), false));
        t.add(
            1,
            NearestAttackableTargetGoal::with(
                EntityFilter::Type("minecraft:turtle"),
                10,
                false,
                false,
                Some(baby_turtle_on_land),
            ),
        );
    }

    /// The constructor's `reassessTrustingGoals`.
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.ocelot_reassess_trusting_goals(i);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(FelineExt::default()))
    }

    /// `Ocelot.finalizeSpawn`: every ocelot of a group but the first is a baby.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.default_group(Some(1.0));
        sim.mob_finalize_spawn(i, reason);
    }

    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        900
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.feline_server_ai_step(i);
    }

    /// `Ocelot.mobInteract`: food given while it is tempted and within 3 blocks makes an
    /// untrusting ocelot trust one time in three, with particles drawn either way.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let st = sim.living(player).item(hand).cloned();
        let tempted = sim.mob(i).goals.find::<OcelotTemptGoal>().is_none_or(|g| g.base.is_running);
        if tempted
            && !ext(sim, i).trusting
            && st.as_ref().is_some_and(|s| ocelot_food(sim, s))
            && sim.dist_sqr_between(player, i) < 9.0
        {
            sim.use_player_item(player, hand);
            // RANDOM: `this.random.nextInt(3) == 0`.
            if sim.entities[i].random.next_int(3) == 0 {
                ext_mut(sim, i).trusting = true;
                sim.ocelot_reassess_trusting_goals(i);
            }
            // `spawnTrustingParticles`, run here on the server too.
            sim.tamable_taming_particles(i);
            return true;
        }
        sim.animal_mob_interact(i, player, hand)
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        ocelot_food(sim, stack)
    }

    /// `Ocelot.removeWhenFarAway`: an untrusting one older than 2400 ticks.
    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !ext(sim, i).trusting && sim.entities[i].ticks > 2400
    }

    /// `Ocelot.BABY_DIMENSIONS`.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.3, 0.35, 0.34375))
    }

    /// `Ocelot.getBreedOffspring`.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:ocelot", at, &opts)?;
        sim.index_of(uid)
    }
}

/// `Cat.CatAvoidEntityGoal` and `Ocelot.OcelotAvoidEntityGoal`: an [`AvoidEntityGoal`] of
/// players for a stray cat or an untrusting ocelot.
#[derive(Clone, Debug)]
pub struct FelineAvoidEntityGoal {
    pub base: AvoidEntityGoal,
    name: &'static str,
}

impl FelineAvoidEntityGoal {
    fn wary(sim: &Sim, me: usize) -> bool {
        if sim.living(me).id == "minecraft:cat" { !sim.is_tame(me) } else { !ext(sim, me).trusting }
    }
}

impl Goal for FelineAvoidEntityGoal {
    fn name(&self) -> &'static str {
        self.name
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        FelineAvoidEntityGoal::wary(sim, me) && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        FelineAvoidEntityGoal::wary(sim, me) && self.base.can_continue_to_use(sim, me)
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

/// `Cat.CatTemptGoal`: a [`TemptGoal`] for strays only, which now and then picks the tempting
/// player as one it is not scared by.
#[derive(Clone, Debug)]
pub struct CatTemptGoal {
    pub base: TemptGoal,
    /// `selectedPlayer`, by entity id.
    pub selected_player: Option<u64>,
}

impl Goal for CatTemptGoal {
    goal_basics!("CatTemptGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && !sim.is_tame(me)
    }

    /// `canContinueToUse` with `canScare` false for the selected player.
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let selected = self.selected_player.is_some() && self.selected_player == self.base.player;
        self.base.can_scare = !selected;
        let r = self.base.can_continue_to_use(sim, me);
        self.base.can_scare = true;
        r
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        let r = &mut sim.entities[me].random;
        // RANDOM: `this.mob.getRandom().nextInt(this.adjustedTickDelay(600)) == 0`.
        if self.selected_player.is_none() && r.next_int(adjusted_tick_delay(false, 600)) == 0 {
            self.selected_player = self.base.player;
        // RANDOM: `this.mob.getRandom().nextInt(this.adjustedTickDelay(500)) == 0`.
        } else if r.next_int(adjusted_tick_delay(false, 500)) == 0 {
            self.selected_player = None;
        }
    }
}

/// `Ocelot.OcelotTemptGoal`: a [`TemptGoal`] not scared once the ocelot trusts.
#[derive(Clone, Debug)]
pub struct OcelotTemptGoal {
    pub base: TemptGoal,
}

impl Goal for OcelotTemptGoal {
    goal_basics!("OcelotTemptGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_scare = !ext(sim, me).trusting;
        let r = self.base.can_continue_to_use(sim, me);
        self.base.can_scare = true;
        r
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

/// `Cat.CatRelaxOnOwnerGoal`: a tame cat lies down on its sleeping owner's bed, and may bring a
/// morning gift when a well rested owner wakes.
#[derive(Clone, Debug, Default)]
pub struct CatRelaxOnOwnerGoal {
    /// `ownerPlayer`, by entity id.
    owner_player: Option<u64>,
    goal_pos: Option<Pos>,
    on_bed_ticks: i32,
}

impl CatRelaxOnOwnerGoal {
    fn owner(&self, sim: &Sim) -> Option<usize> {
        self.owner_player.and_then(|u| sim.index_of(u))
    }

    /// `spaceIsOccupied`: another cat lies within 2 blocks of the place.
    fn space_is_occupied(sim: &Sim, me: usize, goal: Pos) -> bool {
        let (x, y, z) = (goal.x as f64, goal.y as f64, goal.z as f64);
        let area = [x - 2.0, y - 2.0, z - 2.0, x + 3.0, y + 3.0, z + 3.0];
        let cat = |e: &Entity| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:cat");
        sim.entities_in(&area, cat).into_iter().any(|j| j != me && (ext(sim, j).lying || ext(sim, j).relax_state_one))
    }

    fn walk(&self, sim: &mut Sim, me: usize, goal: Pos) {
        sim.set_in_sitting_pose(me, false);
        sim.mob_move_to(me, [goal.x as f64, goal.y as f64, goal.z as f64], 1.1f32 as f64);
    }

    /// `giveMorningGift`: the cat teleports up to 5 blocks away and leaves the gift behind it.
    fn give_morning_gift(sim: &mut Sim, me: usize) {
        let holder = sim.leash_holder(me).and_then(|u| sim.index_of(u)).unwrap_or(me);
        let from = sim.entities[holder].block_pos();
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextInt(11) - 5`, `nextInt(5) - 2` and `nextInt(11) - 5`.
        let x = from.x + r.next_int(11) - 5;
        let y = from.y + r.next_int(5) - 2;
        let z = from.z + r.next_int(11) - 5;
        sim.random_teleport(me, [x as f64, y as f64, z as f64], |sim, s| {
            sim.p.info(s).has_tag("minecraft:cat_does_not_teleport_to")
        });
        let p = sim.entities[me].block_pos();
        sim.chance(p, "where a cat leaves its morning gift, and what it is, are drawn by chance");
        let params = mob_loot_params(sim, me);
        let drops = sim.loot_table("minecraft:gameplay/cat_morning_gift", &params);
        let rot = (sim.living(me).y_body_rot * (std::f32::consts::PI / 180.0)) as f64;
        let at = [p.x as f64 - sin(rot) as f64, p.y as f64, p.z as f64 + cos(rot) as f64];
        for st in drops {
            sim.spawn_item(at, st, 0);
        }
    }
}

impl Goal for CatRelaxOnOwnerGoal {
    goal_basics!("CatRelaxOnOwnerGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.is_tame(me) || sim.is_ordered_to_sit(me) {
            return false;
        }
        let Some(o) = sim.mob_owner(me).filter(|&o| sim.is_player(o)) else { return false };
        self.owner_player = Some(sim.entities[o].uid);
        if !sim.is_sleeping(o) || sim.dist_sqr_between(me, o) > 100.0 {
            return false;
        }
        let at = sim.entities[o].block_pos();
        let s = sim.get(at);
        if !sim.p.info(s).has_tag("minecraft:cats_can_lie_on") {
            return false;
        }
        let facing = sim.p.data.get(s, "facing").and_then(Dir::parse);
        let goal = facing.map_or(at, |d| at.offset(d.opposite()));
        self.goal_pos = Some(goal);
        !CatRelaxOnOwnerGoal::space_is_occupied(sim, me, goal)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.is_tame(me)
            && !sim.is_ordered_to_sit(me)
            && self.owner(sim).is_some_and(|o| sim.is_sleeping(o))
            && self.goal_pos.is_some_and(|p| !CatRelaxOnOwnerGoal::space_is_occupied(sim, me, p))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(goal) = self.goal_pos {
            self.walk(sim, me, goal);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).lying = false;
        let rested = self.owner(sim).and_then(|o| sim.player_state(o)).is_some_and(|p| p.sleep_counter >= 100);
        // RANDOM: `level.getRandom().nextFloat()` against `CAT_WAKING_UP_GIFT_CHANCE`.
        if rested && sim.random.next_float() < sim.cat_waking_up_gift_chance(sim.entities[me].block_pos()) {
            CatRelaxOnOwnerGoal::give_morning_gift(sim, me);
        }
        self.on_bed_ticks = 0;
        ext_mut(sim, me).relax_state_one = false;
        sim.mob_nav_stop(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let (Some(o), Some(goal)) = (self.owner(sim), self.goal_pos) else { return };
        self.walk(sim, me, goal);
        if sim.dist_sqr_between(me, o) < 2.5 {
            self.on_bed_ticks += 1;
            let settled = self.on_bed_ticks > adjusted_tick_delay(false, 16);
            if !settled {
                sim.mob_turn_to(me, o, 45.0, 45.0);
            }
            let e = ext_mut(sim, me);
            e.lying |= settled;
            e.relax_state_one = !settled;
        } else {
            ext_mut(sim, me).lying = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cat or ocelot without goals in water two deep, against a wall that ends where it does.
    fn swimmer(id: &str) -> (Sim, usize) {
        let mut sim = super::super::test_sim();
        for (at, block) in [((0, 1), "water[level=0]"), ((0, 2), "water[level=0]"), ((1, 1), "stone"), ((1, 2), "stone")] {
            let s = sim.p.data.id_of(&rdk_core::BlockState::parse(block).unwrap()).unwrap();
            sim.put(Pos::new(at.0, at.1, 0), s);
        }
        let uid = sim.summon_mob(id, [0.69, 2.45, 0.5], &Default::default()).unwrap();
        let i = sim.index_of(uid).unwrap();
        sim.remove_goals(i, Selector::Goals, |_| true);
        sim.remove_goals(i, Selector::Targets, |_| true);
        (sim, i)
    }

    /// `LivingEntity.jumpOutOfFluid`: a cat or ocelot that sprints (`customServerAiStep`, at 1.33)
    /// swims from the next tick on, once its eyes are under water, and leaps up against the bank.
    #[test]
    fn a_sprinting_cat_leaps_out_of_the_water() {
        for (id, speed, leaps) in [("cat", 1.33, true), ("ocelot", 1.33, true), ("cat", 1.0, false)] {
            let (mut sim, i) = swimmer(id);
            for (tick, y) in [2.2, 2.2, 2.45].into_iter().enumerate() {
                sim.entities[i].pos[1] = y;
                sim.mob_mut(i).move_control.set_wanted_position(3.0, y, 0.5, speed);
                sim.tick();
                let leapt = sim.entities[i].vel[1] == 0.3f32 as f64;
                assert_eq!(leapt, leaps && tick == 2, "{id} {speed} {tick}: {:?}", sim.entities[i].vel);
            }
        }
    }

    /// `Entity.updateSwimming`: it starts with the eyes under water, goes on in any water and ends
    /// with the sprint.
    #[test]
    fn a_cat_swims_on_until_it_leaves_the_water() {
        let (mut sim, i) = swimmer("cat");
        for (y, sprints, swims) in [(2.8, true, false), (2.2, true, true), (2.8, true, true), (2.8, false, false), (2.8, true, false)] {
            sim.entities[i].pos[1] = y;
            ext_mut(&mut sim, i).sprinting = sprints;
            sim.fluid_interaction(i);
            sim.feline_update_swimming(i);
            assert_eq!(sim.is_swimming(i), swims, "{y} {sprints}");
        }
    }
}
