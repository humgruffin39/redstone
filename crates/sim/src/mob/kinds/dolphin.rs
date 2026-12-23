//! `Dolphin` (and what it takes from `AgeableWaterCreature`): a goal-driven swimmer that comes
//! up for air (it holds its breath for four minutes), dries out on land, leaps out of the water,
//! swims beside swimming players and gives them Dolphin's Grace, plays with items it finds in
//! the water, follows boats, fights back against what hurts it (but keeps away from guardians),
//! and, fed a fish, would lead to the nearest treasure, which needs structures the simulator
//! does not have. Feed one with [`Sim::dolphin_feed`].
//!
//! `AgeableWaterCreature.getBaseExperienceReward` draws `1 + random.nextInt(3)` only when the
//! experience drops, after a player's kill, which the simulator never has. The particles the
//! client shows (`handleEntityEvent(38)`, the trail in `tick`) draw from the client's
//! generators, not the server's.

use crate::Sim;
use crate::entity::EntityKind;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, BreathAirGoal, DolphinJumpGoal, FollowPlayerRiddenEntityGoal, HurtByTargetGoal, LookAtPlayerGoal,
    MeleeAttackGoal, RandomLookAroundGoal, RandomStrollGoal, TryFindLiquidGoal, item_in_tag,
};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, cos, sin};
use crate::mob::{LookKind, MobExt, MobKind, MoveKind, SpawnReason};
use crate::path::{NavKind, PathComputationType, PathType, containing, is_pathfindable};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:dolphin`.
#[derive(Debug)]
pub struct Dolphin;

/// `Dolphin.TOTAL_AIR_SUPPLY` and `TOTAL_MOISTNESS_LEVEL`.
pub const DOLPHIN_AIR: i32 = 4800;
pub const DOLPHIN_MOISTNESS: i32 = 2400;

/// What a `Dolphin` keeps: `GOT_FISH`, `MOISTNESS_LEVEL` and `treasurePos`.
#[derive(Clone, Debug)]
pub struct DolphinExt {
    pub got_fish: bool,
    pub moistness: i32,
    pub treasure_pos: Option<Pos>,
}

impl MobExt for DolphinExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &DolphinExt {
    sim.mob_ext::<DolphinExt>(i).expect("a dolphin")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut DolphinExt {
    sim.mob_ext_mut::<DolphinExt>(i).expect("a dolphin")
}

fn is_dolphin(sim: &Sim, i: usize) -> bool {
    sim.is_mob(i) && sim.mob_ext::<DolphinExt>(i).is_some()
}

/// `BlockPos.closerToCenterThan(position, distance)`.
fn closer_to_center_than(p: Pos, at: [f64; 3], distance: f64) -> bool {
    let (x, y, z) = (p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]);
    x * x + y * y + z * z < distance * distance
}

/// `LivingEntity.setItemSlot(MAINHAND, stack)` and `onEquipItem`: a changed item, past the
/// first tick, makes an `equip` game event for an equippable item (taken here as one a
/// dispenser puts on) and `unequip` for any other or none. No equippable item goes in the main
/// hand, so no equip sound (whose seed would be drawn) plays.
fn set_main_hand(sim: &mut Sim, i: usize, stack: Option<Stack>) {
    let old = sim.living(i).item(Slot::MainHand).cloned();
    sim.living_mut(i).equipment[Slot::MainHand as usize] = stack.clone();
    let same = match (&old, &stack) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_kind(b),
        _ => false,
    };
    if same || sim.entities[i].first_tick {
        return;
    }
    let own = stack.as_ref().and_then(|s| sim.p.data.item(&s.item)).and_then(|d| d.own_components.as_ref());
    let equippable = own.is_some_and(|c| c.contains_key("minecraft:equippable"));
    let event = if equippable { GameEvent::Equip } else { GameEvent::Unequip };
    let (uid, at) = (sim.entities[i].uid, sim.entities[i].pos);
    sim.game_event(event, at, Context::of(Some(Source::Entity(uid)), None));
}

/// `Dolphin.ItemGoal.drop(itemStack)`: thrown from below the eyes the way the dolphin faces,
/// with a little drawn spread, picked up by no one for 2 seconds.
fn throw_item(sim: &mut Sim, i: usize, stack: Stack) {
    let at = [sim.entities[i].pos[0], sim.eye_y(i) - 0.3f32 as f64, sim.entities[i].pos[2]];
    // `new ItemEntity(level, x, y, z, stack)` draws its own; `setPickUpDelay(40)`.
    let j = sim.spawn_item(at, stack, 40);
    // `setThrower(Dolphin.this)`.
    let thrower = sim.entities[i].uid;
    sim.set_owner_ref(j, Some(thrower));
    // RANDOM: `Dolphin.this.random.nextFloat() * (float) (Math.PI * 2)`, then
    // `0.02F * Dolphin.this.random.nextFloat()`.
    let r = &mut sim.entities[i].random;
    let dir = r.next_float() * (std::f64::consts::PI * 2.0) as f32;
    let pow2 = 0.02f32 * r.next_float();
    let l = sim.living(i);
    let rad = std::f32::consts::PI / 180.0;
    let (y, x) = ((l.y_rot * rad) as f64, (l.x_rot * rad) as f64);
    let vx = 0.3f32 * -sin(y) * cos(x) + cos(dir as f64) * pow2;
    let vy = 0.3f32 * sin(x) * 1.5f32;
    let vz = 0.3f32 * cos(y) * cos(x) + sin(dir as f64) * pow2;
    sim.entities[j].vel = [vx as f64, vy as f64, vz as f64];
    let p = sim.entities[i].block_pos();
    sim.chance(p, "a dolphin tosses an item a way drawn by chance");
}

/// `Dolphin.ItemGoal.dropItem`: tosses what it holds; whether it held anything.
fn drop_item(sim: &mut Sim, i: usize) -> bool {
    let Some(st) = sim.living(i).item(Slot::MainHand).cloned() else { return false };
    throw_item(sim, i, st);
    set_main_hand(sim, i, None);
    true
}

/// `Dolphin.ALLOWED_ITEMS`: item entities that may be picked up, alive and in water, within 8.
fn items_near(sim: &Sim, i: usize) -> Vec<usize> {
    let area = inflate(&sim.entities[i].aabb(), 8.0, 8.0, 8.0);
    let found = sim.items_in(&area);
    found
        .into_iter()
        .filter(|&j| {
            let EntityKind::Item { pickup_delay, .. } = sim.entities[j].kind else { return false };
            pickup_delay <= 0 && sim.is_alive(j) && sim.is_in_water(j)
        })
        .collect()
}

/// `Dolphin.closeToNextPos`: the navigation's target within 12.
fn close_to_next_pos(sim: &Sim, i: usize) -> bool {
    let target = sim.mob(i).nav.as_ref().and_then(|n| n.target_pos());
    target.is_some_and(|t| closer_to_center_than(t, sim.entities[i].pos, 12.0))
}

/// `Dolphin.DolphinSwimToTreasureGoal`: fed a fish, with air enough, it looks for the nearest
/// treasure structure within 50 chunks and swims toward it, flashing happy particles now and
/// then. The simulator has no structures, so it never finds one: it gives up at once and
/// forgets the fish.
#[derive(Clone, Debug, Default)]
pub struct DolphinSwimToTreasureGoal {
    stuck: bool,
}

impl DolphinSwimToTreasureGoal {
    /// Whether the treasure is reached: the treasure's column at the dolphin's height within 4.
    fn reached(sim: &Sim, me: usize, t: Pos) -> bool {
        let p = sim.entities[me].pos;
        let c = containing(t.x as f64, p[1], t.z as f64);
        closer_to_center_than(c, p, 4.0)
    }
}

impl Goal for DolphinSwimToTreasureGoal {
    goal_basics!("DolphinSwimToTreasureGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn is_interruptable(&self) -> bool {
        false
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext(sim, me).got_fish && sim.living(me).air >= 100
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = ext(sim, me).treasure_pos else { return false };
        !DolphinSwimToTreasureGoal::reached(sim, me, t) && !self.stuck && sim.living(me).air >= 100
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.stuck = false;
        sim.mob_nav_stop(me);
        // `findNearestMapStructure(StructureTags.DOLPHIN_LOCATED, pos, 50, false)`.
        let p = sim.entities[me].block_pos();
        sim.note(p, "a fed dolphin would lead to the nearest treasure, but the simulator has no structures");
        self.stuck = true;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let t = ext(sim, me).treasure_pos;
        if t.is_none_or(|t| DolphinSwimToTreasureGoal::reached(sim, me, t)) || self.stuck {
            ext_mut(sim, me).got_fish = false;
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = ext(sim, me).treasure_pos else { return };
        if !(close_to_next_pos(sim, me) || sim.mob_nav_done(me)) {
            return;
        }
        let towards = [t.x as f64 + 0.5, t.y as f64 + 0.5, t.z as f64 + 0.5];
        let eighth = (std::f64::consts::PI / 8.0) as f32 as f64;
        let half = (std::f64::consts::PI / 2.0) as f32 as f64;
        let mut next = sim.mob_default_random_pos_towards(me, 16, 1, towards, eighth);
        if next.is_none() {
            next = sim.mob_default_random_pos_towards(me, 8, 4, towards, half);
        }
        if let Some(n) = next {
            let b = containing(n[0], n[1], n[2]);
            // `getFluidState(next).is(FluidTags.WATER)`.
            let water = sim.fluid_at(b).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
            if !water || !is_pathfindable(sim, sim.get(b), PathComputationType::Water) {
                next = sim.mob_default_random_pos_towards(me, 8, 5, towards, half);
            }
        }
        let Some(n) = next else {
            self.stuck = true;
            return;
        };
        let (y, x) = (sim.mob_max_head_y_rot(me) + 20.0, sim.mob_max_head_x_rot(me));
        sim.mob_mut(me).look.set_look_at(n, y, x);
        sim.mob_move_to(me, n, 1.3);
        // RANDOM: `level.getRandom().nextInt(this.adjustedTickDelay(80)) == 0`, for entity event
        // 38, the happy particles, which only clients show.
        sim.random.next_int(adjusted_tick_delay(false, 80));
    }
}

/// `Dolphin.SWIM_WITH_PLAYER_TARGETING`.
fn swim_with_player_targeting() -> Targeting {
    Targeting::non_combat().range(10.0).ignore_line_of_sight()
}

/// `Player.isSwimming`.
fn player_swimming(sim: &Sim, j: usize) -> bool {
    sim.is_swimming(j)
}

/// `Dolphin.DolphinSwimWithPlayerGoal`: swims beside the nearest swimming player within 10,
/// giving it Dolphin's Grace for 5 seconds at the start and, now and then, again.
#[derive(Clone, Debug)]
pub struct DolphinSwimWithPlayerGoal {
    pub speed_modifier: f64,
    player: Option<u64>,
}

impl DolphinSwimWithPlayerGoal {
    pub fn new(speed_modifier: f64) -> DolphinSwimWithPlayerGoal {
        DolphinSwimWithPlayerGoal { speed_modifier, player: None }
    }
}

impl Goal for DolphinSwimWithPlayerGoal {
    goal_basics!("DolphinSwimWithPlayerGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let at = sim.entities[me].pos;
        let p = sim.nearest_player_targeted(&swim_with_player_targeting(), Some(me), at);
        self.player = p.map(|j| sim.entities[j].uid);
        let Some(j) = p else { return false };
        player_swimming(sim, j) && sim.mob_target(me) != Some(j)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(j) = self.player.and_then(|u| sim.index_of(u)) else { return false };
        player_swimming(sim, j) && sim.dist_sqr_between(me, j) < 256.0
    }

    fn start(&mut self, sim: &mut Sim, _me: usize) {
        if let Some(p) = self.player {
            sim.add_effect(p, "minecraft:dolphins_grace", 100, 0);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.player = None;
        sim.mob_nav_stop(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.player.and_then(|u| sim.index_of(u)) else { return };
        let (y, x) = (sim.mob_max_head_y_rot(me) + 20.0, sim.mob_max_head_x_rot(me));
        sim.mob_look_at_entity_with(me, j, y, x);
        if sim.dist_sqr_between(me, j) < 6.25 {
            sim.mob_nav_stop(me);
        } else {
            sim.mob_move_to_entity(me, j, self.speed_modifier);
        }
        // RANDOM: `this.player.level().getRandom().nextInt(6) == 0`, while it swims.
        if player_swimming(sim, j) && sim.random.next_int(6) == 0 {
            let uid = sim.entities[j].uid;
            sim.add_effect(uid, "minecraft:dolphins_grace", 100, 0);
        }
    }
}

/// `Dolphin.MoveToItemGoal`: swims to the first item it may pick up within 8, and tosses what
/// it carries away when it stops, then waits a drawn while.
#[derive(Clone, Debug, Default)]
pub struct MoveToItemGoal {
    cooldown: u32,
}

impl Goal for MoveToItemGoal {
    goal_basics!("MoveToItemGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.cooldown > sim.entities[me].ticks {
            return false;
        }
        !items_near(sim, me).is_empty()
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if drop_item(sim, me) {
            // RANDOM: `Dolphin.this.random.nextInt(100)`.
            let wait = sim.entities[me].random.next_int(100);
            self.cooldown = sim.entities[me].ticks + wait as u32;
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(&j) = items_near(sim, me).first() {
            sim.mob_move_to_entity(me, j, 1.2f32 as f64);
            // `playSound(DOLPHIN_PLAY, 1.0F, 1.0F)` draws nothing.
        }
        self.cooldown = 0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(&j) = items_near(sim, me).first() {
            sim.mob_move_to_entity(me, j, 1.2f32 as f64);
        }
    }
}

/// `Dolphin.PlayWithItemsGoal`: holding something, it tosses it away.
#[derive(Clone, Debug, Default)]
pub struct PlayWithItemsGoal;

impl Goal for PlayWithItemsGoal {
    goal_basics!("PlayWithItemsGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.living(me).item(Slot::MainHand).is_some()
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        drop_item(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        drop_item(sim, me);
    }
}

/// `AbstractBoat.class` for `FollowPlayerRiddenEntityGoal`.
fn is_boat(sim: &Sim, j: usize) -> bool {
    matches!(sim.entities[j].kind, EntityKind::Boat(_))
}

/// `AbstractNautilus.class`.
fn is_nautilus(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && sim.entity_is_class(j, "AbstractNautilus")
}

impl MobKind for Dolphin {
    /// `Dolphin.canDispenserEquipIntoSlot`: only the main hand, and only when it picks up loot.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot == Slot::MainHand && self.can_pick_up_loot(sim, i)
    }

    /// `Dolphin.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, BreathAirGoal::new());
        g.add(0, TryFindLiquidGoal::new("minecraft:dolphin_tries_to_find"));
        g.add(1, DolphinSwimToTreasureGoal::default());
        g.add(2, DolphinSwimWithPlayerGoal::new(4.0));
        g.add(4, RandomStrollGoal::swimming(1.0, 10));
        g.add(4, RandomLookAroundGoal::new());
        g.add(5, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(5, DolphinJumpGoal::new(10));
        g.add(6, MeleeAttackGoal::new(1.2f32 as f64, true));
        g.add(7, MoveToItemGoal::default());
        g.add(8, PlayWithItemsGoal);
        g.add(8, FollowPlayerRiddenEntityGoal::new(is_boat));
        g.add(8, FollowPlayerRiddenEntityGoal::new(is_nautilus));
        g.add(9, AvoidEntityGoal::new(EntityFilter::Class("Guardian"), 8.0, 1.0, 1.0));
        let t = &mut sim.mob_mut(i).targets;
        t.add(1, HurtByTargetGoal::new(vec!["Guardian"]).set_alert_others(Vec::new()));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(DolphinExt { got_fish: false, moistness: DOLPHIN_MOISTNESS, treasure_pos: None }))
    }

    /// `AgeableWaterCreature`'s constructor (water costs nothing), then `Dolphin`'s: it picks up
    /// loot.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::Water, 0.0);
        m.can_pick_up_loot = true;
    }

    /// `WaterBoundPathNavigation`, which lets a dolphin breach.
    fn nav_kind(&self) -> NavKind {
        NavKind::WaterBound { allow_breaching: true }
    }

    /// `SmoothSwimmingMoveControl(this, 85, 10, 0.02F, 0.1F, true)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::SmoothSwimming {
            max_turn_x: 85,
            max_turn_y: 10,
            in_water_speed: 0.02,
            outside_water_speed: 0.1,
            gravity: true,
        }
    }

    /// `SmoothSwimmingLookControl(this, 10)`.
    fn look_kind(&self) -> LookKind {
        LookKind::SmoothSwimming { max_y_rot_from_center: 10 }
    }

    /// `Dolphin.finalizeSpawn`: full air, level, and `AgeableMob`'s with
    /// `AgeableMobGroupData(0.1F)`, which draws nothing for the first of a group.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.living_mut(i).air = DOLPHIN_AIR;
        sim.living_mut(i).x_rot = 0.0;
        sim.default_group(Some(0.1));
        sim.mob_finalize_spawn(i, reason);
    }

    /// `AgeableWaterCreature.getAmbientSoundInterval`.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    /// `Dolphin.tick` after `super.tick()`: with no AI its air stays full; else out of water
    /// and rain it dries out, a moistness a tick, hurt once dry, and
    /// on the ground it flops about, a hop and a turn drawn from its generator.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if sim.mob(i).no_ai {
            sim.living_mut(i).air = DOLPHIN_AIR;
            return;
        }
        if sim.is_in_water_or_rain(i) {
            ext_mut(sim, i).moistness = DOLPHIN_MOISTNESS;
            return;
        }
        ext_mut(sim, i).moistness -= 1;
        if ext(sim, i).moistness <= 0 {
            sim.living_hurt(i, &DamageSource::of("minecraft:dry_out"), 1.0);
        }
        if sim.entities[i].on_ground {
            // RANDOM: `(this.random.nextFloat() * 2.0F - 1.0F) * 0.2F` for x, then for z, then
            // `this.random.nextFloat() * 360.0F` for the yaw.
            let r = &mut sim.entities[i].random;
            let x = (r.next_float() * 2.0 - 1.0) * 0.2;
            let z = (r.next_float() * 2.0 - 1.0) * 0.2;
            let yaw = r.next_float() * 360.0;
            let e = &mut sim.entities[i];
            e.vel[0] += x as f64;
            e.vel[1] += 0.5;
            e.vel[2] += z as f64;
            e.on_ground = false;
            sim.living_mut(i).y_rot = yaw;
            let p = sim.entities[i].block_pos();
            sim.chance(p, "a dolphin on land flops a way drawn by chance");
        }
    }

    /// `Dolphin.canAttack`: not as a baby.
    fn can_attack(&self, sim: &Sim, i: usize, _target: usize) -> bool {
        !sim.living(i).is_baby()
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    /// `Dolphin.getAgeScale`.
    fn age_scale(&self) -> f32 {
        0.65
    }

    /// `BABY_DIMENSIONS`: the adult's scaled by 0.65, with its own eye height.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.9f32 * 0.65f32, 0.6f32 * 0.65f32, 0.09375))
    }

    fn max_air_supply(&self) -> i32 {
        DOLPHIN_AIR
    }

    /// `Dolphin.increaseAirSupply`: out of water a breath fills it at once.
    fn increase_air_supply(&self, _current: i32) -> i32 {
        DOLPHIN_AIR
    }

    /// `Dolphin.travelInWater`: it swims at its own speed, slows by a tenth, and with no target
    /// sinks a little.
    fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        let speed = sim.living(i).speed;
        sim.move_relative(i, speed, input);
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

    /// `AgeableWaterCreature.isPushedByFluid`.
    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Dolphin.pickUpItem`: with an empty mouth, it takes the whole stack, and will drop it
    /// when it dies.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        if sim.living(i).item(Slot::MainHand).is_some() {
            return;
        }
        let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        // `canHoldItem` is true for anything; `onItemPickup` and `take` only tell players.
        let stack = stack.clone();
        set_main_hand(sim, i, Some(stack));
        // `setGuaranteedDrop(MAINHAND)`.
        sim.mob_mut(i).drop_chances[Slot::MainHand as usize] = 2.0;
        sim.remove_entity(item);
    }
}

impl Sim {
    /// A player feeds dolphin `uid` the item `held` (`Dolphin.mobInteract`): a fish
    /// (`#fishes`) grows a baby up a tenth of the way, or gives an adult the fish that sends it
    /// looking for treasure. Returns whether it was eaten; the player's inventory is not
    /// simulated, so the caller takes one away. The eating sound draws nothing.
    pub fn dolphin_feed(&mut self, uid: u64, held: &Stack) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !is_dolphin(self, i) || held.count == 0 || !item_in_tag(self, held, "minecraft:fishes") {
            return false;
        }
        let m = self.mob(i);
        if m.is_baby() && !m.age_locked {
            // `ageUp(getSpeedUpSecondsWhenFeeding(-age), true)`.
            let seconds = ((-m.age / 20) as f32 * 0.1f32) as i32;
            let old = m.age;
            let age = (old + seconds * 20).min(0);
            self.mob_set_age(i, age);
            let m = self.mob_mut(i);
            m.forced_age += age - old;
            if m.forced_age_timer == 0 {
                m.forced_age_timer = 40;
            }
            if self.mob(i).age == 0 {
                let forced = self.mob(i).forced_age;
                self.mob_set_age(i, forced);
            }
        } else {
            ext_mut(self, i).got_fish = true;
        }
        true
    }

    /// A dolphin's own state, by its id.
    pub fn dolphin_ext(&self, uid: u64) -> Option<&DolphinExt> {
        let i = self.index_of(uid)?;
        if !is_dolphin(self, i) {
            return None;
        }
        self.mob_ext::<DolphinExt>(i)
    }

    /// A dolphin's own state to change, by its id.
    pub fn dolphin_ext_mut(&mut self, uid: u64) -> Option<&mut DolphinExt> {
        let i = self.index_of(uid)?;
        if !is_dolphin(self, i) {
            return None;
        }
        self.mob_ext_mut::<DolphinExt>(i)
    }

    /// Sets whether player `uid` is swimming (`isSwimming`), as its client would.
    pub fn set_player_swimming(&mut self, uid: u64, swimming: bool) {
        if let Some(p) = self.player_by_id_mut(uid) {
            p.swimming = swimming;
        }
    }
}
