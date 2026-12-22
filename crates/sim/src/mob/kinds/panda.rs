//! `Panda`: an animal whose two genes give it a personality (lazy, worried, playful, brown,
//! weak, aggressive or normal). It sits to eat bamboo and cake it picks up, rolls, lies on its
//! back, sneezes as a cub, breeds only near bamboo, and fights back when hurt.

use super::farm_util::{alert_others, drop_gift};
use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, BreedGoal, FloatGoal, FollowParentGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal,
    PanicGoal, RandomLookAroundGoal, RandomStrollGoal, TemptGoal, item_in_tag,
};
use crate::mob::sensing::{Targeting, inflate};
use crate::mob::util::reduced_tick_delay;
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::placing::{cos, sin};
use crate::vibration::GameEvent;
use crate::entity::EntityKind;
use crate::living::Slot;
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:panda`.
#[derive(Debug)]
pub struct Panda;

/// `Panda.Gene`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gene {
    Normal,
    Lazy,
    Worried,
    Playful,
    Brown,
    Weak,
    Aggressive,
}

impl Gene {
    /// `getSerializedName`.
    pub fn name(self) -> &'static str {
        match self {
            Gene::Normal => "normal",
            Gene::Lazy => "lazy",
            Gene::Worried => "worried",
            Gene::Playful => "playful",
            Gene::Brown => "brown",
            Gene::Weak => "weak",
            Gene::Aggressive => "aggressive",
        }
    }

    pub fn parse(s: &str) -> Option<Gene> {
        [Gene::Normal, Gene::Lazy, Gene::Worried, Gene::Playful, Gene::Brown, Gene::Weak, Gene::Aggressive]
            .into_iter()
            .find(|g| g.name() == s)
    }

    /// `isRecessive`.
    pub fn is_recessive(self) -> bool {
        matches!(self, Gene::Brown | Gene::Weak)
    }

    /// `getVariantFromGenes`: a recessive main gene shows only when the hidden one matches.
    pub fn variant(main: Gene, hidden: Gene) -> Gene {
        if main.is_recessive() {
            if main == hidden { main } else { Gene::Normal }
        } else {
            main
        }
    }

    /// `Gene.getRandom`.
    fn random(r: &mut crate::random::LegacyRandom) -> Gene {
        // RANDOM: `random.nextInt(16)`, in `Gene.getRandom`.
        match r.next_int(16) {
            0 => Gene::Lazy,
            1 => Gene::Worried,
            2 => Gene::Playful,
            4 => Gene::Aggressive,
            n if n < 9 => Gene::Weak,
            n if n < 11 => Gene::Brown,
            _ => Gene::Normal,
        }
    }
}

/// What a `Panda` keeps: its genes, the synched counters and flags (`UNHAPPY_COUNTER`,
/// `SNEEZE_COUNTER`, `EAT_COUNTER`, sneezing, rolling, sitting, on its back), `gotBamboo`,
/// `didBite`, `rollCounter` and `rollDelta`, and a target handed to its look goal by its breed
/// goal (`lookAtPlayerGoal.setTarget`).
#[derive(Clone, Debug)]
pub struct PandaExt {
    pub main_gene: Gene,
    pub hidden_gene: Gene,
    pub unhappy_counter: i32,
    pub sneeze_counter: i32,
    pub eat_counter: i32,
    pub sneezing: bool,
    pub rolling: bool,
    pub sitting: bool,
    pub on_back: bool,
    pub got_bamboo: bool,
    pub did_bite: bool,
    pub roll_counter: i32,
    pub roll_delta: [f64; 3],
    look_target: Option<Option<u64>>,
}

impl MobExt for PandaExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl PandaExt {
    /// `getVariant`.
    pub fn variant(&self) -> Gene {
        Gene::variant(self.main_gene, self.hidden_gene)
    }

    /// `isEating`.
    pub fn eating(&self) -> bool {
        self.eat_counter > 0
    }

    /// The part of `canPerformAction` that is the panda's own state.
    fn at_ease(&self) -> bool {
        !self.on_back && !self.eating() && !self.rolling && !self.sitting
    }
}

/// `isScared`: a worried panda in a thunderstorm.
fn is_scared(sim: &Sim, i: usize) -> bool {
    ext(sim, i).variant() == Gene::Worried && sim.is_thundering()
}

/// `canPerformAction`.
fn can_perform_action(sim: &Sim, i: usize) -> bool {
    ext(sim, i).at_ease() && !is_scared(sim, i)
}

fn ext(sim: &Sim, i: usize) -> &PandaExt {
    sim.mob_ext::<PandaExt>(i).expect("a panda")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut PandaExt {
    sim.mob_ext_mut::<PandaExt>(i).expect("a panda")
}

/// `i -> i.is(ItemTags.PANDA_FOOD)`.
fn panda_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:panda_food")
}

fn mainhand(sim: &Sim, i: usize) -> Option<&Stack> {
    sim.living(i).equipment[Slot::MainHand as usize].as_ref().filter(|s| s.count > 0)
}

/// `canPickUpAndEat`: an item the panda eats from the ground, alive and with no pickup delay.
fn can_pick_up_and_eat(sim: &Sim, j: usize) -> bool {
    sim.entities[j].alive
        && matches!(&sim.entities[j].kind, EntityKind::Item { stack, pickup_delay, .. }
            if *pickup_delay <= 0 && item_in_tag(sim, stack, "minecraft:panda_eats_from_ground"))
}

/// The items within `r` of the panda it would eat, in the level's order.
fn edible_items(sim: &Sim, i: usize, r: f64) -> Vec<usize> {
    let area = inflate(&sim.entities[i].aabb(), r, r, r);
    let found = sim.entities_in(&area, |e| matches!(e.kind, EntityKind::Item { .. }));
    found.into_iter().filter(|&j| can_pick_up_and_eat(sim, j)).collect()
}

/// `setAttributes`: a weak panda has 10 health, a lazy one is slow.
fn set_attributes(sim: &mut Sim, i: usize) {
    let v = ext(sim, i).variant();
    let attrs = &mut sim.living_mut(i).attributes;
    if v == Gene::Weak {
        attrs.set_base("minecraft:max_health", 10.0);
    }
    if v == Gene::Lazy {
        attrs.set_base("minecraft:movement_speed", 0.07f32 as f64);
    }
}

/// `setMainGene` / `setHiddenGene` (a gene above 6 cannot be given here).
fn set_genes(sim: &mut Sim, i: usize, main: Gene, hidden: Gene) {
    let e = ext_mut(sim, i);
    e.main_gene = main;
    e.hidden_gene = hidden;
}

/// `getOneOfGenesRandomly`, on the panda's own generator.
fn one_of_genes(sim: &mut Sim, i: usize) -> Gene {
    // RANDOM: `this.random.nextBoolean() ? this.getMainGene() : this.getHiddenGene()`.
    let main = sim.entities[i].random.next_bool();
    let e = ext(sim, i);
    if main { e.main_gene } else { e.hidden_gene }
}

/// `tryToSit`.
fn try_to_sit(sim: &mut Sim, i: usize) {
    if !sim.is_in_water(i) {
        sim.living_mut(i).zza = 0.0;
        sim.mob_nav_stop(i);
        ext_mut(sim, i).sitting = true;
    }
}

/// `sneeze`.
fn sneeze(sim: &mut Sim, i: usize, on: bool) {
    let e = ext_mut(sim, i);
    e.sneezing = on;
    if !on {
        e.sneeze_counter = 0;
    }
}

/// `eat`.
fn eat(sim: &mut Sim, i: usize, on: bool) {
    ext_mut(sim, i).eat_counter = if on { 1 } else { 0 };
}

/// `afterSneeze`: the adult pandas around that can, jump; a sneeze may drop slime.
fn after_sneeze(sim: &mut Sim, i: usize) {
    let area = inflate(&sim.entities[i].aabb(), 10.0, 10.0, 10.0);
    for j in sim.living_in(&area, EntityFilter::Type("minecraft:panda")) {
        let ok = sim.mob_ext::<PandaExt>(j).is_some() && can_perform_action(sim, j);
        if !sim.living(j).is_baby() && sim.entities[j].on_ground && !sim.is_in_water(j) && ok {
            sim.jump_from_ground(j);
        }
    }
    if sim.rule_on("mob_drops", true) {
        drop_gift(sim, i, "minecraft:gameplay/panda_sneeze");
    }
}

/// `handleRoll`: a roll pushes it forward, with hops on ticks 7, 15 and 23, for 32 ticks.
fn handle_roll(sim: &mut Sim, i: usize) {
    ext_mut(sim, i).roll_counter += 1;
    let counter = ext(sim, i).roll_counter;
    if counter > 32 {
        ext_mut(sim, i).rolling = false;
        return;
    }
    let v = sim.entities[i].vel;
    if counter == 1 {
        let angle = sim.living(i).y_rot * (std::f32::consts::PI / 180.0);
        let m = if sim.living(i).is_baby() { 0.1f32 } else { 0.2f32 };
        let delta = [v[0] + (-sin(angle as f64) * m) as f64, 0.0, v[2] + (cos(angle as f64) * m) as f64];
        ext_mut(sim, i).roll_delta = delta;
        sim.entities[i].vel = [delta[0], delta[1] + 0.27, delta[2]];
    } else if counter != 7 && counter != 15 && counter != 23 {
        let d = ext(sim, i).roll_delta;
        sim.entities[i].vel = [d[0], v[1], d[2]];
    } else {
        let y = if sim.entities[i].on_ground { 0.27 } else { v[1] };
        sim.entities[i].vel = [0.0, y, 0.0];
    }
}

/// `addEatingParticles`: every fifth tick of eating, the sound's draws, and the particles' when
/// it holds something.
fn add_eating_particles(sim: &mut Sim, i: usize) {
    if ext(sim, i).eat_counter % 5 != 0 {
        return;
    }
    let holding = mainhand(sim, i).is_some();
    let r = &mut sim.entities[i].random;
    // RANDOM: `0.5F + 0.5F * this.random.nextInt(2)` for the volume, then
    // `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F` for the pitch.
    r.next_int(2);
    r.next_float();
    r.next_float();
    if holding {
        for _ in 0..6 {
            // RANDOM: three `this.random.nextFloat()` for each particle's velocity, then three
            // for its position (the particles are for clients).
            for _ in 0..6 {
                r.next_float();
            }
        }
    }
}

/// `handleEating`.
fn handle_eating(sim: &mut Sim, i: usize) {
    let holding = mainhand(sim, i).is_some();
    let scared = is_scared(sim, i);
    let e = ext(sim, i);
    // RANDOM: `this.random.nextInt(80) == 1`, only when the rest holds.
    if !e.eating() && e.sitting && !scared && holding && sim.entities[i].random.next_int(80) == 1 {
        eat(sim, i, true);
    } else if !holding || !ext(sim, i).sitting {
        eat(sim, i, false);
    }
    if !ext(sim, i).eating() {
        return;
    }
    add_eating_particles(sim, i);
    // RANDOM: `this.random.nextInt(20) == 1`, once it has eaten for 80 ticks.
    if ext(sim, i).eat_counter > 80 && sim.entities[i].random.next_int(20) == 1 {
        if ext(sim, i).eat_counter > 100
            && mainhand(sim, i).is_some_and(|s| item_in_tag(sim, s, "minecraft:panda_eats_from_ground"))
        {
            sim.living_mut(i).equipment[Slot::MainHand as usize] = None;
            sim.mob_game_event(i, GameEvent::Eat);
        }
        ext_mut(sim, i).sitting = false;
        eat(sim, i, false);
        return;
    }
    ext_mut(sim, i).eat_counter += 1;
}

impl MobKind for Panda {
    /// `Panda.canDispenserEquipIntoSlot`: only the main hand, and only when it picks up loot.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot == Slot::MainHand && self.can_pick_up_loot(sim, i)
    }

    /// `Panda.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        let mut panic = PanicGoal::new(2.0);
        panic.causes = "minecraft:panic_environmental_causes";
        m.goals.add(2, PandaPanicGoal { base: panic });
        m.goals.add(2, PandaBreedGoal { base: BreedGoal::new(1.0), unhappy_cooldown: 0 });
        m.goals.add(3, PandaAttackGoal { base: MeleeAttackGoal::new(1.2f32 as f64, true) });
        m.goals.add(4, TemptGoal::new(1.0, panda_food, false));
        let no_spectators: fn(&Sim, usize) -> bool = |sim, j| !sim.is_spectator(j);
        m.goals.add(
            6,
            PandaAvoidGoal { base: AvoidEntityGoal::with_predicate(EntityFilter::Player, 8.0, 2.0, 2.0, no_spectators) },
        );
        m.goals.add(
            6,
            PandaAvoidGoal {
                base: AvoidEntityGoal::with_predicate(EntityFilter::Class("Monster"), 4.0, 2.0, 2.0, no_spectators),
            },
        );
        m.goals.add(7, PandaSitGoal { cooldown: 0 });
        m.goals.add(8, PandaLieOnBackGoal { cooldown: 0 });
        m.goals.add(8, PandaSneezeGoal);
        m.goals.add(9, PandaLookAtPlayerGoal { base: LookAtPlayerGoal::new(EntityFilter::Player, 6.0) });
        m.goals.add(10, RandomLookAroundGoal::new());
        m.goals.add(12, PandaRollGoal);
        m.goals.add(13, FollowParentGoal::new(1.25));
        m.goals.add(14, RandomStrollGoal::water_avoiding(1.0));
        m.targets.add(1, PandaHurtByTargetGoal { base: HurtByTargetGoal::new(vec![]) });
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PandaExt {
            main_gene: Gene::Normal,
            hidden_gene: Gene::Normal,
            unhappy_counter: 0,
            sneeze_counter: 0,
            eat_counter: 0,
            sneezing: false,
            rolling: false,
            sitting: false,
            on_back: false,
            got_bamboo: false,
            did_bite: false,
            roll_counter: 0,
            roll_delta: [0.0; 3],
            look_target: None,
        }))
    }

    /// `Panda`'s constructor: a new panda (never yet a baby) picks up loot.
    fn construct(&self, sim: &mut Sim, i: usize) {
        if !sim.living(i).is_baby() {
            sim.mob_mut(i).can_pick_up_loot = true;
        }
    }

    /// `Panda.finalizeSpawn`: two genes from the level's generator, then `Animal`'s (its
    /// `AgeableMobGroupData` has a baby chance that a lone spawn does not draw).
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let main = Gene::random(&mut sim.random);
        let hidden = Gene::random(&mut sim.random);
        set_genes(sim, i, main, hidden);
        set_attributes(sim, i);
        let p = sim.entities[i].block_pos();
        sim.chance(p, "a spawned panda's genes are drawn by chance");
        sim.default_group(Some(0.2));
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        panda_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        // `EntityTypes.PANDA`'s 1.3 by 1.25, scaled by 0.5, with its eye at 0.28125.
        Some((1.3 * 0.5, 1.25 * 0.5, 0.28125))
    }

    /// `PandaMoveControl.tick`: it moves only when free to.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if can_perform_action(sim, i) {
            sim.default_move_tick(i);
        }
    }

    /// `Panda.hurtServer`: it stands up first.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &crate::living::DamageSource, amount: f32) -> bool {
        ext_mut(sim, i).sitting = false;
        sim.living_hurt_server(i, src, amount)
    }

    /// `Panda.doHurtTarget`: a panda that is not aggressive remembers biting, then `Mob`'s.
    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        if ext(sim, i).variant() != Gene::Aggressive {
            ext_mut(sim, i).did_bite = true;
        }
        sim.mob_do_hurt_target_default(i, target)
    }

    /// `Panda.pickUpItem`: with an empty hand it takes food it eats from the ground, as a
    /// guaranteed drop.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        if mainhand(sim, i).is_some() || !can_pick_up_and_eat(sim, item) {
            return;
        }
        let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        let stack = stack.clone();
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(stack);
        sim.mob_mut(i).drop_chances[Slot::MainHand as usize] = 2.0;
        sim.remove_entity(item);
    }

    /// `Panda.tick` after `super.tick()`.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).variant() == Gene::Worried {
            if sim.is_thundering() && !sim.is_in_water(i) {
                // `sit(true)`, `eat(false)`.
                let e = ext_mut(sim, i);
                e.sitting = true;
                e.eat_counter = 0;
            } else if !ext(sim, i).eating() {
                ext_mut(sim, i).sitting = false;
            }
        }
        let target = sim.mob_target(i);
        if target.is_none() {
            let e = ext_mut(sim, i);
            e.got_bamboo = false;
            e.did_bite = false;
        }
        if ext(sim, i).unhappy_counter > 0 {
            if let Some(t) = target {
                sim.mob_turn_to(i, t, 90.0, 90.0);
            }
            ext_mut(sim, i).unhappy_counter -= 1;
        }
        if ext(sim, i).sneezing {
            ext_mut(sim, i).sneeze_counter += 1;
            if ext(sim, i).sneeze_counter > 20 {
                sneeze(sim, i, false);
                after_sneeze(sim, i);
            }
        }
        if !sim.entities[i].alive {
            return;
        }
        if ext(sim, i).rolling {
            handle_roll(sim, i);
        } else {
            ext_mut(sim, i).roll_counter = 0;
        }
        if ext(sim, i).sitting {
            sim.living_mut(i).x_rot = 0.0;
        }
        handle_eating(sim, i);
    }

    /// `Panda.getBreedOffspring`: a new panda with genes from its parents.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:panda", at, &MobOptions { reason: None, ..Default::default() })?;
        let c = sim.index_of(uid)?;
        if sim.mob_ext::<PandaExt>(partner).is_some() {
            // `setGeneFromParents(this, partner)`.
            // RANDOM: the baby's `this.random.nextBoolean()`, then a gene from each parent on
            // the parent's own generator.
            let (main, hidden) = if sim.entities[c].random.next_bool() {
                (one_of_genes(sim, i), one_of_genes(sim, partner))
            } else {
                (one_of_genes(sim, partner), one_of_genes(sim, i))
            };
            set_genes(sim, c, main, hidden);
            // RANDOM: the baby's `this.random.nextInt(32) == 0` for a new main gene, then the
            // same for a new hidden gene.
            if sim.entities[c].random.next_int(32) == 0 {
                let g = Gene::random(&mut sim.entities[c].random);
                ext_mut(sim, c).main_gene = g;
            }
            if sim.entities[c].random.next_int(32) == 0 {
                let g = Gene::random(&mut sim.entities[c].random);
                ext_mut(sim, c).hidden_gene = g;
            }
        }
        set_attributes(sim, c);
        Some(c)
    }
}

/// `Panda.PandaPanicGoal`: a sitting panda stops panicking.
#[derive(Clone, Debug)]
struct PandaPanicGoal {
    base: PanicGoal,
}

impl Goal for PandaPanicGoal {
    goal_basics!("PandaPanicGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).sitting {
            sim.mob_nav_stop(me);
            return false;
        }
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `Panda.PandaBreedGoal`: with no bamboo within 8 blocks, a panda in love is unhappy for 32
/// ticks (at most every 600) and looks at the nearest player.
#[derive(Clone, Debug)]
struct PandaBreedGoal {
    base: BreedGoal,
    unhappy_cooldown: u32,
}

impl PandaBreedGoal {
    /// `canFindBamboo`: bamboo within 8 blocks around, on its level or two above.
    fn can_find_bamboo(sim: &Sim, me: usize) -> bool {
        let p = sim.entities[me].block_pos();
        for y_off in 0..3 {
            for r in 0..8 {
                let mut x = 0;
                while x <= r {
                    let mut z = if x < r && x > -r { r } else { 0 };
                    while z <= r {
                        if sim.id_is(sim.get(Pos::new(p.x + x, p.y + y_off, p.z + z)), "minecraft:bamboo") {
                            return true;
                        }
                        z = if z > 0 { -z } else { 1 - z };
                    }
                    x = if x > 0 { -x } else { 1 - x };
                }
            }
        }
        false
    }
}

impl Goal for PandaBreedGoal {
    goal_basics!("PandaBreedGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !self.base.can_use(sim, me) || ext(sim, me).unhappy_counter != 0 {
            return false;
        }
        if PandaBreedGoal::can_find_bamboo(sim, me) {
            return true;
        }
        let ticks = sim.entities[me].ticks;
        if self.unhappy_cooldown <= ticks {
            ext_mut(sim, me).unhappy_counter = 32;
            self.unhappy_cooldown = ticks + 600;
            // `BREED_TARGETING`: non-combat, within 8.
            let t = Targeting::non_combat().range(8.0);
            let at = sim.entities[me].pos;
            let player = sim.nearest_player_targeted(&t, Some(me), at);
            let uid = player.map(|j| sim.entities[j].uid);
            ext_mut(sim, me).look_target = Some(uid);
        }
        false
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

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Panda.PandaAttackGoal`: attacks only when free to.
#[derive(Clone, Debug)]
struct PandaAttackGoal {
    base: MeleeAttackGoal,
}

impl Goal for PandaAttackGoal {
    goal_basics!("PandaAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        can_perform_action(sim, me) && self.base.can_use(sim, me)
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

    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Panda.PandaAvoidGoal`: only a worried panda free to act flees.
#[derive(Clone, Debug)]
struct PandaAvoidGoal {
    base: AvoidEntityGoal,
}

impl Goal for PandaAvoidGoal {
    goal_basics!("PandaAvoidGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        e.variant() == Gene::Worried && can_perform_action(sim, me) && self.base.can_use(sim, me)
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

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Panda.PandaSitGoal`: an adult holding food, or near food on the ground, goes to it and
/// sits down to eat; getting up, it drops what is left.
#[derive(Clone, Debug)]
struct PandaSitGoal {
    cooldown: u32,
}

/// `canContinueToUse` of the sit and lie-on-back goals: a lazy panda keeps at it longer.
fn keep_lounging(sim: &mut Sim, me: usize) -> bool {
    if sim.is_in_water(me) {
        return false;
    }
    let lazy = ext(sim, me).variant() == Gene::Lazy;
    // RANDOM: `this.panda.random.nextInt(reducedTickDelay(600)) != 1`, unless lazy, then
    // `this.panda.random.nextInt(reducedTickDelay(2000)) != 1`.
    if !lazy && sim.entities[me].random.next_int(reduced_tick_delay(600)) == 1 {
        return false;
    }
    sim.entities[me].random.next_int(reduced_tick_delay(2000)) != 1
}

impl Goal for PandaSitGoal {
    goal_basics!("PandaSitGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        if self.cooldown > sim.entities[me].ticks
            || sim.living(me).is_baby()
            || sim.is_in_water(me)
            || !can_perform_action(sim, me)
            || e.unhappy_counter > 0
        {
            return false;
        }
        mainhand(sim, me).is_some() || !edible_items(sim, me, 6.0).is_empty()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        keep_lounging(sim, me)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !ext(sim, me).sitting && mainhand(sim, me).is_some() {
            try_to_sit(sim, me);
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if mainhand(sim, me).is_none() {
            if let Some(&j) = edible_items(sim, me, 8.0).first() {
                sim.mob_move_to_entity(me, j, 1.2f32 as f64);
            }
        } else {
            try_to_sit(sim, me);
        }
        self.cooldown = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(st) = mainhand(sim, me).cloned() {
            let at = sim.entities[me].pos;
            sim.spawn_item(at, st, 10);
            sim.living_mut(me).equipment[Slot::MainHand as usize] = None;
            let lazy = ext(sim, me).variant() == Gene::Lazy;
            // RANDOM: `random.nextInt(50) + 10` seconds if lazy, else `random.nextInt(150) + 10`.
            let wait = if lazy {
                sim.entities[me].random.next_int(50) + 10
            } else {
                sim.entities[me].random.next_int(150) + 10
            };
            self.cooldown = sim.entities[me].ticks + wait as u32 * 20;
        }
        ext_mut(sim, me).sitting = false;
    }
}

/// `Panda.PandaLieOnBackGoal`: a lazy panda now and then lies on its back.
#[derive(Clone, Debug)]
struct PandaLieOnBackGoal {
    cooldown: u32,
}

impl Goal for PandaLieOnBackGoal {
    goal_basics!("PandaLieOnBackGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        // RANDOM: `this.panda.random.nextInt(reducedTickDelay(400)) == 1`, last.
        self.cooldown < sim.entities[me].ticks
            && e.variant() == Gene::Lazy
            && can_perform_action(sim, me)
            && sim.entities[me].random.next_int(reduced_tick_delay(400)) == 1
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        keep_lounging(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).on_back = true;
        self.cooldown = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).on_back = false;
        self.cooldown = sim.entities[me].ticks + 200;
    }
}

/// `Panda.PandaSneezeGoal`: a cub now and then sneezes, a weak one more often.
#[derive(Clone, Debug)]
struct PandaSneezeGoal;

impl Goal for PandaSneezeGoal {
    goal_basics!("PandaSneezeGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.living(me).is_baby() || !can_perform_action(sim, me) {
            return false;
        }
        let weak = ext(sim, me).variant() == Gene::Weak;
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextInt(reducedTickDelay(500)) == 1` if weak, then (unless that hit)
        // `random.nextInt(reducedTickDelay(6000)) == 1`.
        if weak && r.next_int(reduced_tick_delay(500)) == 1 {
            return true;
        }
        r.next_int(reduced_tick_delay(6000)) == 1
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sneeze(sim, me, true);
    }
}

/// `Panda.PandaLookAtPlayerGoal`: keeps whom it looks at (or is given by the breed goal), and
/// looks only when free to.
#[derive(Clone, Debug)]
struct PandaLookAtPlayerGoal {
    base: LookAtPlayerGoal,
}

impl PandaLookAtPlayerGoal {
    /// `setTarget`, from the breed goal, as of now.
    fn take_target(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = ext_mut(sim, me).look_target.take() {
            self.base.look_at = t;
        }
    }
}

/// The look goal's selector for players: not one riding the panda.
fn not_riding(sim: &Sim, me: Option<usize>, target: usize) -> bool {
    let Some(me) = me else { return true };
    let mine = sim.entities[me].uid;
    let mut v = sim.entities[target].vehicle;
    while let Some(u) = v {
        if u == mine {
            return false;
        }
        v = sim.index_of(u).and_then(|k| sim.entities[k].vehicle);
    }
    true
}

impl Goal for PandaLookAtPlayerGoal {
    goal_basics!("PandaLookAtPlayerGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.take_target(sim, me);
        // RANDOM: `this.mob.getRandom().nextFloat() >= this.probability`.
        if sim.entities[me].random.next_float() >= self.base.probability {
            return false;
        }
        if self.base.look_at.is_none() {
            let t = Targeting::non_combat().range(self.base.look_distance as f64).selector(not_riding);
            let p = sim.entities[me].pos;
            let at = [p[0], sim.eye_y(me), p[2]];
            let found = sim.nearest_player_targeted(&t, Some(me), at);
            self.base.look_at = found.map(|j| sim.entities[j].uid);
        }
        can_perform_action(sim, me) && self.base.look_at.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.take_target(sim, me);
        self.base.look_at.is_some() && self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.take_target(sim, me);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.take_target(sim, me);
        self.base.stop(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.take_target(sim, me);
        if self.base.look_at.is_some() {
            self.base.tick(sim, me);
        }
    }
}

/// `Panda.PandaRollGoal`: a cub or playful panda rolls over a drop ahead, or now and then.
#[derive(Clone, Debug)]
struct PandaRollGoal;

impl Goal for PandaRollGoal {
    goal_basics!("PandaRollGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK | Flags::JUMP
    }

    fn is_interruptable(&self) -> bool {
        false
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let playful = ext(sim, me).variant() == Gene::Playful;
        if !(sim.living(me).is_baby() || playful) || !sim.entities[me].on_ground {
            return false;
        }
        if !can_perform_action(sim, me) {
            return false;
        }
        let angle = sim.living(me).y_rot * (std::f32::consts::PI / 180.0);
        let x_dir = -sin(angle as f64);
        let z_dir = cos(angle as f64);
        let step = |d: f32| if d.abs() > 0.5 { d.signum() as i32 } else { 0 };
        let b = sim.entities[me].block_pos();
        let below = Pos::new(b.x + step(x_dir), b.y - 1, b.z + step(z_dir));
        if sim.p.is_air(sim.get(below)) {
            return true;
        }
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextInt(reducedTickDelay(60)) == 1` if playful, then (unless that
        // hit) `random.nextInt(reducedTickDelay(500)) == 1`.
        if playful && r.next_int(reduced_tick_delay(60)) == 1 {
            return true;
        }
        r.next_int(reduced_tick_delay(500)) == 1
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).rolling = true;
    }
}

/// `Panda.PandaHurtByTargetGoal`: alerts the aggressive pandas around, and lets go once fed
/// bamboo or after biting.
#[derive(Clone, Debug)]
struct PandaHurtByTargetGoal {
    base: HurtByTargetGoal,
}

impl Goal for PandaHurtByTargetGoal {
    goal_basics!("PandaHurtByTargetGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        if e.got_bamboo || e.did_bite {
            sim.mob_set_target(me, None);
            return false;
        }
        self.base.can_continue_to_use(sim, me)
    }

    /// `HurtByTargetGoal.start` with `alertOthers`, whose `alertOther` takes only aggressive
    /// pandas.
    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        alert_others(sim, me, |sim, other| {
            sim.mob_ext::<PandaExt>(other).is_some_and(|e| e.variant() == Gene::Aggressive)
        });
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

impl Sim {
    /// A panda's main and hidden genes.
    pub fn panda_genes(&self, uid: u64) -> Option<(Gene, Gene)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<PandaExt>(i)?;
        Some((e.main_gene, e.hidden_gene))
    }

    /// A panda's state, read-only.
    pub fn panda_state(&self, uid: u64) -> Option<PandaExt> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        self.mob_ext::<PandaExt>(i).cloned()
    }

    /// Sets a panda's genes, as its NBT would (`setMainGene`, `setHiddenGene`), then
    /// `setAttributes`. Returns whether `uid` is a panda.
    pub fn set_panda_genes(&mut self, uid: u64, main: Gene, hidden: Gene) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<PandaExt>(i).is_none() {
            return false;
        }
        set_genes(self, i, main, hidden);
        set_attributes(self, i);
        true
    }

    /// A player feeds panda `uid` food it holds out (`Panda.mobInteract` with panda food), as
    /// far as an adult not in love can be: one that cannot fall in love sits and eats it,
    /// dropping what it held. Breeding and growing up go through the shared feeding path.
    /// Returns whether it took the food.
    pub fn feed_panda(&mut self, uid: u64, food: &str) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<PandaExt>(i).is_none() {
            return false;
        }
        let st = self.stack_of(food);
        if is_scared(self, i) {
            return false;
        }
        if ext(self, i).on_back {
            ext_mut(self, i).on_back = false;
            return false;
        }
        if !panda_food(self, &st) {
            return false;
        }
        if self.mob_target(i).is_some() {
            ext_mut(self, i).got_bamboo = true;
        }
        if self.living(i).is_baby() || self.mob(i).age == 0 && self.mob(i).in_love == 0 {
            let p = self.entities[i].block_pos();
            self.note(p, "feeding a baby or an adult that can fall in love is the shared feeding path");
            return false;
        }
        if ext(self, i).sitting || self.is_in_water(i) {
            return false;
        }
        try_to_sit(self, i);
        eat(self, i, true);
        if let Some(old) = mainhand(self, i).cloned() {
            let at = self.entities[i].pos;
            self.spawn_item(at, old, 10);
        }
        let mut one = st;
        one.count = 1;
        self.living_mut(i).equipment[Slot::MainHand as usize] = Some(one);
        true
    }
}
