//! `Rabbit`: a goal-driven animal that moves only by hopping (its own jump and move controls),
//! panics, flees players, wolves and monsters, follows carrots, breeds, and raids grown carrots.
//! The killer bunny (`EVIL`) attacks players and wolves instead.

use crate::Sim;
use crate::living::Modifier;
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::control::Operation;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, BreedGoal, ClimbOnTopOfPowderSnowGoal, FloatGoal, HurtByTargetGoal, LookAtPlayerGoal,
    MeleeAttackGoal, MoveToBlock, NearestAttackableTargetGoal, PanicGoal, RandomStrollGoal, TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use crate::{goal_basics, level::flag};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;
use std::any::Any;
use std::cell::Cell;

/// `minecraft:rabbit`.
#[derive(Debug)]
pub struct Rabbit;

/// `Rabbit.Variant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RabbitVariant {
    Brown,
    White,
    Black,
    WhiteSplotched,
    Gold,
    Salt,
    Evil,
}

impl RabbitVariant {
    /// `getSerializedName`.
    pub fn name(self) -> &'static str {
        match self {
            RabbitVariant::Brown => "brown",
            RabbitVariant::White => "white",
            RabbitVariant::Black => "black",
            RabbitVariant::WhiteSplotched => "white_splotched",
            RabbitVariant::Gold => "gold",
            RabbitVariant::Salt => "salt",
            RabbitVariant::Evil => "evil",
        }
    }

    pub fn parse(s: &str) -> Option<RabbitVariant> {
        [
            RabbitVariant::Brown,
            RabbitVariant::White,
            RabbitVariant::Black,
            RabbitVariant::WhiteSplotched,
            RabbitVariant::Gold,
            RabbitVariant::Salt,
            RabbitVariant::Evil,
        ]
        .into_iter()
        .find(|v| v.name() == s.trim_start_matches("minecraft:"))
    }
}

/// What a `Rabbit` keeps: its variant, the hop state (`jumpTicks`, `jumpDuration`,
/// `wasOnGround`, `jumpDelayTicks`), `moreCarrotTicks`, `RabbitJumpControl.canJump`,
/// `RabbitMoveControl.nextJumpSpeed`, and `idleAnimationTimeout`.
#[derive(Clone, Debug)]
pub struct RabbitExt {
    pub variant: RabbitVariant,
    pub jump_ticks: i32,
    pub jump_duration: i32,
    pub was_on_ground: bool,
    pub jump_delay_ticks: i32,
    pub more_carrot_ticks: i32,
    pub can_jump: bool,
    pub next_jump_speed: f64,
    pub idle_animation_timeout: i32,
}

impl MobExt for RabbitExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &RabbitExt {
    sim.mob_ext::<RabbitExt>(i).expect("a rabbit")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut RabbitExt {
    sim.mob_ext_mut::<RabbitExt>(i).expect("a rabbit")
}

/// `i -> i.is(ItemTags.RABBIT_FOOD)`.
fn rabbit_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:rabbit_food")
}

/// `getRandomRabbitVariant` for the biome at `pos`.
fn random_rabbit_variant(sim: &mut Sim, pos: Pos) -> RabbitVariant {
    // RANDOM: `level.getRandom().nextInt(100)`.
    let v = sim.random.next_int(100);
    let what = "a rabbit's variant";
    if sim.biome_is(pos, "minecraft:spawns_white_rabbits", what) {
        if v < 80 { RabbitVariant::White } else { RabbitVariant::WhiteSplotched }
    } else if sim.biome_is(pos, "minecraft:spawns_gold_rabbits", what) {
        RabbitVariant::Gold
    } else if v < 50 {
        RabbitVariant::Brown
    } else if v < 90 {
        RabbitVariant::Salt
    } else {
        RabbitVariant::Black
    }
}

/// `Rabbit.setSpeedModifier`: the navigation's speed, and the move control's wanted position
/// again at that speed.
fn set_speed_modifier(sim: &mut Sim, i: usize, speed: f64) {
    sim.mob_nav_set_speed(i, speed);
    let w = sim.mob(i).move_control.wanted;
    sim.mob_set_wanted_position(i, w, speed);
}

/// `Rabbit.setJumping`: jumping makes a sound, whose pitch is drawn.
fn set_jumping(sim: &mut Sim, i: usize, jump: bool) {
    sim.living_mut(i).jumping = jump;
    if jump {
        let r = &mut sim.entities[i].random;
        // RANDOM: `((this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F) * 0.8F`
        // for the jump sound's pitch.
        r.next_float();
        r.next_float();
    }
}

/// `startJumping`.
fn start_jumping(sim: &mut Sim, i: usize) {
    set_jumping(sim, i, true);
    let e = ext_mut(sim, i);
    e.jump_duration = 15;
    e.jump_ticks = 0;
}

/// `facePoint`.
fn face_point(sim: &mut Sim, i: usize, x: f64, z: f64) {
    let p = sim.entities[i].pos;
    let yaw = crate::mob::util::yaw_toward(x - p[0], z - p[2]);
    sim.living_mut(i).y_rot = yaw;
}

/// `navigation.getPath()`'s next entity position, if there is a path not done.
fn next_path_pos(sim: &Sim, i: usize) -> Option<[f64; 3]> {
    let w = sim.entities[i].size().0;
    let path = sim.mob(i).nav.as_ref()?.path()?;
    (!path.is_done()).then(|| path.next_entity_pos(w))
}

/// `Rabbit.setVariant`: an evil rabbit gets armour, an attack and targets, and five more attack
/// damage; any other loses that bonus.
fn set_variant(sim: &mut Sim, i: usize, v: RabbitVariant) {
    if v == RabbitVariant::Evil {
        sim.living_mut(i).attributes.set_base("minecraft:armor", 8.0);
        let m = sim.mob_mut(i);
        m.goals.add(4, MeleeAttackGoal::new(1.4, true));
        m.targets.add(1, HurtByTargetGoal::new(vec![]).set_alert_others(vec![]));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Class("Wolf"), true));
        let attrs = &mut sim.living_mut(i).attributes;
        attrs.remove_modifier("minecraft:attack_damage", "minecraft:evil");
        attrs.add_modifier(
            "minecraft:attack_damage",
            Modifier { id: "minecraft:evil".into(), amount: 5.0, op: crate::living::Operation::AddValue },
        );
        if !sim.mob(i).named {
            let name = [("translate".to_string(), Nbt::String("entity.minecraft.killer_bunny".into()))];
            sim.mob_set_custom_name(i, &Nbt::Compound(name.into()));
        }
    } else {
        sim.living_mut(i).attributes.remove_modifier("minecraft:attack_damage", "minecraft:evil");
    }
    ext_mut(sim, i).variant = v;
}

impl MobKind for Rabbit {
    /// `Rabbit.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(1, float);
        g.add(1, ClimbOnTopOfPowderSnowGoal);
        g.add(1, RabbitPanicGoal { base: PanicGoal::new(2.2) });
        g.add(2, BreedGoal::new(0.8));
        g.add(3, TemptGoal::new(1.0, rabbit_food, false));
        g.add(4, RabbitAvoidEntityGoal { base: AvoidEntityGoal::new(EntityFilter::Player, 8.0, 2.2, 2.2) });
        g.add(4, RabbitAvoidEntityGoal { base: AvoidEntityGoal::new(EntityFilter::Class("Wolf"), 10.0, 2.2, 2.2) });
        g.add(4, RabbitAvoidEntityGoal { base: AvoidEntityGoal::new(EntityFilter::Class("Monster"), 4.0, 2.2, 2.2) });
        g.add(5, RaidGardenGoal::new());
        g.add(6, RandomStrollGoal::water_avoiding(0.6));
        g.add(11, LookAtPlayerGoal::new(EntityFilter::Player, 10.0));
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(RabbitExt {
            variant: RabbitVariant::Brown,
            jump_ticks: 0,
            jump_duration: 0,
            was_on_ground: false,
            jump_delay_ticks: 0,
            more_carrot_ticks: 0,
            can_jump: false,
            next_jump_speed: 0.0,
            idle_animation_timeout: 0,
        }))
    }

    /// `Rabbit`'s constructor: the field `idleAnimationTimeout` is drawn (after `Mob`'s
    /// constructor), then the hop controls are made and `setSpeedModifier(0.0)` gives the move
    /// control a wanted position (the origin) at speed 0.
    fn construct(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `this.random.nextInt(40) + 180`, `idleAnimationTimeout`'s initializer.
        let t = sim.entities[i].random.next_int(40) + 180;
        ext_mut(sim, i).idle_animation_timeout = t;
        set_speed_modifier(sim, i, 0.0);
    }

    /// `Rabbit.finalizeSpawn`: the variant from the level's generator, which gives way to
    /// its group's, then `Animal`'s: any rabbit of a group but the first is a baby.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        let own = random_rabbit_variant(sim, p);
        let v = match sim.group_data().map(|g| g.kind) {
            Some(GroupKind::Rabbit(v)) => v,
            _ => {
                sim.start_group(GroupData::new(GroupKind::Rabbit(own), Some(1.0)));
                own
            }
        };
        set_variant(sim, i, v);
        sim.chance(p, "a spawned rabbit's variant is drawn by chance");
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        rabbit_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.24, 0.4, 0.39))
    }

    /// `RabbitMoveControl.tick`: standing still on the ground it stops; hopping toward somewhere
    /// it takes the speed of its next jump; then `MoveControl.tick`.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        let want_jump = sim.mob(i).jump;
        if sim.entities[i].on_ground && !sim.living(i).jumping && !want_jump {
            set_speed_modifier(sim, i, 0.0);
        } else {
            let mc = &sim.mob(i).move_control;
            if mc.has_wanted() || mc.operation == Operation::Jumping {
                let speed = ext(sim, i).next_jump_speed;
                set_speed_modifier(sim, i, speed);
            }
        }
        sim.default_move_tick(i);
    }

    /// `RabbitMoveControl.setWantedPosition`: in water at speed 1.5; a speed above 0 is the next
    /// jump's.
    fn set_wanted_position(&self, sim: &mut Sim, i: usize, at: [f64; 3], speed: f64) {
        let speed = if sim.is_in_water(i) { 1.5 } else { speed };
        sim.mob_mut(i).move_control.set_wanted_position(at[0], at[1], at[2], speed);
        if speed > 0.0 {
            ext_mut(sim, i).next_jump_speed = speed;
        }
    }

    /// `RabbitJumpControl.tick`: a wanted jump starts a hop.
    fn jump_control_tick(&self, sim: &mut Sim, i: usize) {
        if sim.mob(i).jump {
            start_jumping(sim, i);
            sim.mob_mut(i).jump = false;
        }
    }

    /// `Rabbit.getJumpPower`: 0.3, 0.2 when slow, 0.5 up a step on its path or against a wall,
    /// over the default 0.42.
    fn jump_power_scale(&self, sim: &Sim, i: usize) -> f32 {
        let mc = &sim.mob(i).move_control;
        let y = sim.entities[i].pos[1];
        let mut base = 0.3f32;
        if mc.speed_modifier <= 0.6 {
            base = 0.2;
        }
        if next_path_pos(sim, i).is_some_and(|p| p[1] > y + 0.5) {
            base = 0.5;
        }
        if sim.entities[i].horizontal_collision || sim.living(i).jumping && mc.wanted[1] > y + 0.5 {
            base = 0.5;
        }
        base / 0.42
    }

    /// `Rabbit.jumpFromGround` after `LivingEntity`'s: a rabbit hopping from standstill pushes
    /// itself forward (its entity event, 1, is for clients).
    fn after_jump_from_ground(&self, sim: &mut Sim, i: usize) {
        if sim.mob(i).move_control.speed_modifier > 0.0 {
            let v = sim.entities[i].vel;
            if v[0] * v[0] + v[2] * v[2] < 0.01 {
                let up = if sim.living(i).is_baby() { 0.5 } else { 1.5 };
                sim.move_relative(i, 0.1, [0.0, up, 1.0]);
            }
        }
    }

    /// `Rabbit.customServerAiStep` (which does not call `Animal`'s): the jump delay, the carrot
    /// appetite, and on the ground the next hop toward where it wants to go (an evil rabbit's
    /// toward its target).
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).jump_delay_ticks > 0 {
            ext_mut(sim, i).jump_delay_ticks -= 1;
        }
        if ext(sim, i).more_carrot_ticks > 0 {
            // RANDOM: `this.moreCarrotTicks - this.random.nextInt(3)`.
            let d = sim.entities[i].random.next_int(3);
            let e = ext_mut(sim, i);
            e.more_carrot_ticks = (e.more_carrot_ticks - d).max(0);
        }
        if sim.entities[i].on_ground {
            if !ext(sim, i).was_on_ground {
                set_jumping(sim, i, false);
                // `checkLandingDelay`.
                let delay = if sim.mob(i).move_control.speed_modifier < 2.2 { 10 } else { 3 };
                let e = ext_mut(sim, i);
                e.jump_delay_ticks = delay;
                e.can_jump = false;
            }
            if ext(sim, i).variant == RabbitVariant::Evil
                && ext(sim, i).jump_delay_ticks == 0
                && let Some(t) = sim.mob_target(i)
                && sim.dist_sqr_between(i, t) < 16.0
            {
                let tp = sim.entities[t].pos;
                face_point(sim, i, tp[0], tp[2]);
                let speed = sim.mob(i).move_control.speed_modifier;
                sim.mob_set_wanted_position(i, tp, speed);
                start_jumping(sim, i);
                ext_mut(sim, i).was_on_ground = true;
            }
            if !sim.mob(i).jump {
                if sim.mob(i).move_control.has_wanted() && ext(sim, i).jump_delay_ticks == 0 {
                    let pos = next_path_pos(sim, i).unwrap_or(sim.mob(i).move_control.wanted);
                    face_point(sim, i, pos[0], pos[2]);
                    start_jumping(sim, i);
                }
            } else if !ext(sim, i).can_jump {
                ext_mut(sim, i).can_jump = true;
            }
        }
        let on_ground = sim.entities[i].on_ground;
        ext_mut(sim, i).was_on_ground = on_ground;
    }

    /// `Rabbit.aiStep` after `super.aiStep()`: the hop's ticks run out.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        if e.jump_ticks != e.jump_duration {
            e.jump_ticks += 1;
        } else if e.jump_duration != 0 {
            e.jump_ticks = 0;
            e.jump_duration = 0;
            sim.living_mut(i).jumping = false;
        }
    }

    /// `Rabbit.playAttackSound`: an evil rabbit's, whose pitch is drawn.
    fn play_attack_sound(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).variant == RabbitVariant::Evil {
            // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F`.
            let r = &mut sim.entities[i].random;
            r.next_float();
            r.next_float();
        }
    }

    /// `get(DataComponents.RABBIT_VARIANT)`.
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        Some(serde_json::json!({ "minecraft:components": { "minecraft:rabbit/variant": ext(sim, i).variant.name() } }))
    }

    /// `Rabbit.getBreedOffspring`: a new rabbit; a variant is drawn from the level's generator,
    /// and nineteen times in twenty a parent's is taken instead.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:rabbit", at, &opts)?;
        let c = sim.index_of(uid)?;
        let p = sim.entities[i].block_pos();
        let mut v = random_rabbit_variant(sim, p);
        // RANDOM: `this.random.nextInt(20) != 0`, then `this.random.nextBoolean()` for the
        // partner's variant.
        if sim.entities[i].random.next_int(20) != 0 {
            v = if sim.entities[i].random.next_bool() { ext(sim, partner).variant } else { ext(sim, i).variant };
        }
        set_variant(sim, c, v);
        Some(c)
    }
}

/// `Rabbit.RabbitPanicGoal`: a `PanicGoal` that keeps the hop speed at its own.
#[derive(Clone, Debug)]
struct RabbitPanicGoal {
    base: PanicGoal,
}

impl Goal for RabbitPanicGoal {
    goal_basics!("RabbitPanicGoal");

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
        set_speed_modifier(sim, me, self.base.speed_modifier);
    }
}

/// `Rabbit.RabbitAvoidEntityGoal`: an `AvoidEntityGoal` an evil rabbit does not use.
#[derive(Clone, Debug)]
struct RabbitAvoidEntityGoal {
    base: AvoidEntityGoal,
}

impl Goal for RabbitAvoidEntityGoal {
    goal_basics!("RabbitAvoidEntityGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext(sim, me).variant != RabbitVariant::Evil && self.base.can_use(sim, me)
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

/// `Rabbit.RaidGardenGoal`: a `MoveToBlockGoal` (speed 0.7, 16 blocks) to farmland under a grown
/// carrot, which, once there, it nibbles a stage off (or eats).
#[derive(Clone, Debug)]
struct RaidGardenGoal {
    base: MoveToBlock,
    wants_to_raid: bool,
    can_raid: bool,
}

impl RaidGardenGoal {
    fn new() -> RaidGardenGoal {
        RaidGardenGoal { base: MoveToBlock::new(0.7f32 as f64, 16), wants_to_raid: false, can_raid: false }
    }

    /// `isValidTarget`: farmland (or another crop soil) under a grown carrot, while it wants one
    /// and has none; finding one sets `canRaid`.
    fn valid(sim: &Sim, p: Pos, wants: bool, can_raid: &Cell<bool>) -> bool {
        let s = sim.get(p);
        if sim.p.info(s).has_tag("minecraft:supports_crops") && wants && !can_raid.get() {
            let above = sim.get(p.above());
            if sim.id_is(above, "minecraft:carrots") && sim.age(above) >= 7 {
                can_raid.set(true);
                return true;
            }
        }
        false
    }
}

impl Goal for RaidGardenGoal {
    goal_basics!("RaidGardenGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.base.next_start_tick <= 0 {
            if !sim.rule_on("mob_griefing", true) {
                return false;
            }
            self.can_raid = false;
            self.wants_to_raid = ext(sim, me).more_carrot_ticks <= 0;
        }
        // `MoveToBlockGoal.canUse`.
        if self.base.next_start_tick > 0 {
            self.base.next_start_tick -= 1;
            return false;
        }
        self.base.next_start_tick = MoveToBlock::default_next_start_tick(sim, me);
        let (wants, can_raid) = (self.wants_to_raid, Cell::new(self.can_raid));
        let found = self.base.find_nearest_block(sim, me, &|s, p| RaidGardenGoal::valid(s, p, wants, &can_raid));
        self.can_raid = can_raid.get();
        found
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        if !self.can_raid {
            return false;
        }
        let (wants, can_raid) = (self.wants_to_raid, Cell::new(self.can_raid));
        let ok = self.base.can_continue_to_use(sim, &|s, p| RaidGardenGoal::valid(s, p, wants, &can_raid));
        self.can_raid = can_raid.get();
        ok
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        let b = self.base.block_pos;
        let x = sim.mob_max_head_x_rot(me);
        sim.mob_mut(me).look.set_look_at([b.x as f64 + 0.5, (b.y + 1) as f64, b.z as f64 + 0.5], 10.0, x);
        if self.base.is_reached_target() {
            let crops = b.above();
            let s = sim.get(crops);
            if self.can_raid && sim.id_is(s, "minecraft:carrots") {
                let age = sim.age(s);
                if age == 0 {
                    // `setBlock(air, 2)`, then `destroyBlock` finds only air.
                    let air = sim.air();
                    sim.set_block(crops, air, flag::CLIENTS);
                } else {
                    let younger = sim.with_age(s, age - 1);
                    sim.set_block(crops, younger, flag::CLIENTS);
                    let uid = sim.entities[me].uid;
                    sim.game_event_at(GameEvent::BlockChange, crops, Context::of(Some(Source::Entity(uid)), None));
                }
                ext_mut(sim, me).more_carrot_ticks = 40;
            }
            self.can_raid = false;
            self.base.next_start_tick = 10;
        }
    }
}

impl Sim {
    /// A rabbit's variant.
    pub fn rabbit_variant(&self, uid: u64) -> Option<RabbitVariant> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        Some(self.mob_ext::<RabbitExt>(i)?.variant)
    }

    /// `Rabbit.setVariant`, as its NBT or a spawn egg's component would: `evil` makes the killer
    /// bunny. Returns whether `uid` is a rabbit and `variant` a variant.
    pub fn set_rabbit_variant(&mut self, uid: u64, variant: &str) -> bool {
        let Some(v) = RabbitVariant::parse(variant) else { return false };
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        if self.mob_ext::<RabbitExt>(i).is_none() {
            return false;
        }
        set_variant(self, i, v);
        true
    }

    /// `Rabbit.setVariant` as `readAdditionalSaveData` calls it.
    pub(crate) fn load_rabbit_variant(&mut self, i: usize, v: RabbitVariant) {
        set_variant(self, i, v);
    }

    /// A rabbit's `moreCarrotTicks`.
    pub fn rabbit_more_carrot_ticks(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        Some(self.mob_ext::<RabbitExt>(i)?.more_carrot_ticks)
    }
}
