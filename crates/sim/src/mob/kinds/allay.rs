//! `Allay`: a flier that holds the item it is given, gathers more of the same into its
//! one-slot inventory and throws them to the player it likes or to a note block it heard,
//! dances by a playing jukebox (and then splits in two for an amethyst shard), and heals.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::mob::brain::behavior::DoNothing;
use crate::mob::brain::behaviors::misc::go_to_wanted_item;
use crate::mob::brain::behaviors::{
    animal_panic, count_down_cooldown_ticks, look_at_target_sink, move_to_target_sink, random_stroll_fly,
    set_entity_look_target_sometimes, set_walk_target_from_look_target, swim,
};
use crate::mob::brain::sensors::{NearestItemSensor, PlayerSensor};
use crate::mob::brain::{
    Activity, Behavior, BehaviorControl, Brain, HurtBySensor, Memory, MemoryStatus, MemoryValue,
    NearestLivingEntitySensor, OneShot, PositionTracker, Task, Trigger, WalkTarget, priorities, run_one,
};
use crate::mob::container::SimpleContainer;
use crate::mob::control::LookKind;
use crate::mob::{MobExt, MobKind, MobOptions, MoveKind};
use crate::path::NavKind;
use crate::vibration::{Context, GameEvent, VibrationInfo, containing};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:allay`.
#[derive(Debug)]
pub struct Allay;

/// What an `Allay` keeps: its inventory, `DATA_DANCING`, `jukeboxPos` and its
/// `duplicationCooldown`.
#[derive(Clone, Debug)]
pub struct AllayExt {
    pub inventory: SimpleContainer,
    pub dancing: bool,
    pub jukebox_pos: Option<Pos>,
    pub duplication_cooldown: i64,
}

impl MobExt for AllayExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &AllayExt {
    sim.mob_ext::<AllayExt>(i).expect("an allay")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut AllayExt {
    sim.mob_ext_mut::<AllayExt>(i).expect("an allay")
}

/// `THROW_VELOCITY`.
const THROW_VELOCITY: [f32; 3] = [0.2, 0.3, 0.2];

/// `Allay.THROW_SOUND_PITCHES`: how many there are to draw from.
const THROW_SOUND_PITCHES: i32 = 16;

/// `GameEvent.JUKEBOX_PLAY.notificationRadius()`.
const JUKEBOX_RADIUS: i32 = 10;

fn has_item_in_hand(sim: &Sim, i: usize) -> bool {
    sim.living(i).item(Slot::MainHand).is_some_and(|s| s.count > 0)
}

/// `AllayAi.getLikedPlayer`: the player it likes, while in survival or creative and within 64.
fn liked_player(sim: &Sim, i: usize) -> Option<usize> {
    let Some(MemoryValue::Entity(uid)) = sim.brain(i).get(Memory::LikedPlayer) else { return None };
    let p = sim.index_of(*uid)?;
    let ok = sim.is_player(p) && !sim.is_spectator(p) && sim.closer_than(p, i, 64.0);
    ok.then_some(p)
}

/// `isLikedPlayer`.
fn is_liked_player(sim: &Sim, i: usize, other: Option<u64>) -> bool {
    let Some(uid) = other else { return false };
    let Some(j) = sim.index_of(uid) else { return false };
    sim.is_player(j) && matches!(sim.brain(i).get(Memory::LikedPlayer), Some(MemoryValue::Entity(u)) if *u == uid)
}

fn liked_noteblock(sim: &Sim, i: usize) -> Option<Pos> {
    match sim.brain(i).get(Memory::LikedNoteblockPosition) {
        Some(MemoryValue::Pos(p)) => Some(*p),
        _ => None,
    }
}

/// `GlobalPos.isCloseEnough(dimension, pos, 1024)` in the one dimension: within 1024 blocks
/// on every axis.
fn close_enough(a: Pos, b: Pos) -> bool {
    (a.x - b.x).abs().max((a.y - b.y).abs()).max((a.z - b.z).abs()) <= 1024
}

/// `AllayAi.getItemDepositPosition`: above the note block it likes while that still plays to
/// it, else the player it likes (forgetting the note block if it no longer counts).
fn item_deposit_position(sim: &mut Sim, i: usize) -> Option<PositionTracker> {
    if let Some(p) = liked_noteblock(sim, i) {
        let note_block = sim.id_is(sim.get(p), "minecraft:note_block");
        let cooldown = sim.brain(i).has_memory(Memory::LikedNoteblockCooldownTicks);
        if close_enough(p, sim.entities[i].block_pos()) && note_block && cooldown {
            return Some(PositionTracker::block(p.above()));
        }
        sim.brain_mut(i).erase(Memory::LikedNoteblockPosition);
    }
    let p = liked_player(sim, i)?;
    Some(PositionTracker::entity(sim.entities[p].uid, true))
}

/// `AllayAi.hasItemToThrow`.
fn has_item_to_throw(sim: &Sim, i: usize) -> bool {
    ext(sim, i).inventory.slot(0).is_some_and(|s| s.count > 0)
}

/// `AllayAi.hearNoteblock`: the first note block it hears it likes for 30 seconds; that one
/// again renews them.
fn hear_noteblock(sim: &mut Sim, i: usize, pos: Pos) {
    let b = sim.brain_mut(i);
    match b.get(Memory::LikedNoteblockPosition) {
        None => {
            b.set(Memory::LikedNoteblockPosition, MemoryValue::Pos(pos));
            b.set(Memory::LikedNoteblockCooldownTicks, MemoryValue::Int(600));
        }
        Some(MemoryValue::Pos(p)) if *p == pos => {
            b.set(Memory::LikedNoteblockCooldownTicks, MemoryValue::Int(600));
        }
        _ => {}
    }
}

/// `AllayAi.throwItem`: one of what it gathered, toward a block above the target; on a game
/// time divisible by 7 a throw sound is sometimes drawn.
fn throw_item(sim: &mut Sim, i: usize, target: [f64; 3]) {
    let Some(mut one) = ext(sim, i).inventory.slot(0).cloned().filter(|s| s.count > 0) else { return };
    one.count = 1;
    ext_mut(sim, i).inventory.shrink(0, 1);
    let to = [target[0], target[1] + 1.0, target[2]];
    sim.behavior_throw_item_with(i, one, to, THROW_VELOCITY, 0.2);
    // RANDOM: `level.getRandom().nextDouble() < 0.9`, then `Util.getRandom(THROW_SOUND_PITCHES)`.
    if sim.time.is_multiple_of(7) && sim.random.next_double() < 0.9 {
        sim.random.next_int(THROW_SOUND_PITCHES);
    }
}

/// `allayConsidersItemEqual`: the same item, with the same potion if any.
fn considers_equal(a: &Stack, b: &Stack) -> bool {
    a.item == b.item
        && crate::loot::component(a, "minecraft:potion_contents")
            == crate::loot::component(b, "minecraft:potion_contents")
}

fn set_dancing(sim: &mut Sim, i: usize, dancing: bool) {
    // `isEffectiveAi() && (!isDancing || !isPanicking())`.
    if !sim.mob(i).no_ai && (!dancing || !sim.is_panicking(i)) {
        ext_mut(sim, i).dancing = dancing;
    }
}

/// `setJukeboxPlaying`.
fn set_jukebox_playing(sim: &mut Sim, i: usize, jukebox: Pos, playing: bool) {
    if playing {
        if !ext(sim, i).dancing {
            ext_mut(sim, i).jukebox_pos = Some(jukebox);
            set_dancing(sim, i, true);
        }
    } else {
        let at = ext(sim, i).jukebox_pos;
        if at == Some(jukebox) || at.is_none() {
            ext_mut(sim, i).jukebox_pos = None;
            set_dancing(sim, i, false);
        }
    }
}

/// `shouldStopDancing`: no jukebox, too far from it, or it is gone.
fn should_stop_dancing(sim: &Sim, i: usize) -> bool {
    let Some(j) = ext(sim, i).jukebox_pos else { return true };
    let p = sim.entities[i].pos;
    let c = [j.x as f64 + 0.5, j.y as f64 + 0.5, j.z as f64 + 0.5];
    let d = (c[0] - p[0]).powi(2) + (c[1] - p[1]).powi(2) + (c[2] - p[2]).powi(2);
    d >= (JUKEBOX_RADIUS * JUKEBOX_RADIUS) as f64 || !sim.id_is(sim.get(j), "minecraft:jukebox")
}

// --- behaviors ---------------------------------------------------------------------------------

/// `GoAndGiveItemsToTarget`: with something to give and someone (or somewhere) to give it to,
/// flies there and throws it from within 3 blocks, then rests from picking up.
#[derive(Clone, Debug)]
pub struct GoAndGiveItemsToTarget;

pub fn go_and_give_items_to_target() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::WalkTarget, MemoryStatus::Registered),
        (Memory::ItemPickupCooldownTicks, MemoryStatus::Registered),
    ];
    Behavior::new(GoAndGiveItemsToTarget, entry, 20, 20).boxed()
}

impl GoAndGiveItemsToTarget {
    fn can_throw(sim: &mut Sim, me: usize) -> bool {
        has_item_to_throw(sim, me) && item_deposit_position(sim, me).is_some()
    }
}

impl Task for GoAndGiveItemsToTarget {
    fn name(&self) -> &'static str {
        "GoAndGiveItemsToTarget"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        Self::can_throw(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        Self::can_throw(sim, me)
    }

    /// `BehaviorUtils.setWalkAndLookTargetMemories(body, target, 2.25F, 3)`.
    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(t) = item_deposit_position(sim, me) {
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(t.clone()));
            b.set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget { target: t, speed: 2.25, close_enough: 3 }));
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = item_deposit_position(sim, me) else { return };
        let at = t.current_position(sim);
        let eye = sim.listener_position(me);
        let d = ((at[0] - eye[0]).powi(2) + (at[1] - eye[1]).powi(2) + (at[2] - eye[2]).powi(2)).sqrt();
        if d < 3.0 {
            throw_item(sim, me, at);
            sim.brain_mut(me).set(Memory::ItemPickupCooldownTicks, MemoryValue::Int(60));
        }
    }
}

/// `StayCloseToTarget`: while it sees nothing it wants, it flies back to within 4 of its
/// target once 16 or more away.
#[derive(Clone, Debug)]
pub struct StayCloseToTarget;

impl Trigger for StayCloseToTarget {
    fn name(&self) -> &'static str {
        "StayCloseToTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(t) = item_deposit_position(sim, me) else { return false };
        if sim.brain(me).has_memory(Memory::NearestVisibleWantedItem) {
            return false;
        }
        let at = t.current_position(sim);
        let p = sim.entities[me].pos;
        if (at[0] - p[0]).powi(2) + (at[1] - p[1]).powi(2) + (at[2] - p[2]).powi(2) < 16.0 * 16.0 {
            return false;
        }
        let b = sim.brain_mut(me);
        b.set(Memory::LookTarget, MemoryValue::Look(t.clone()));
        b.set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget { target: t, speed: 2.25, close_enough: 4 }));
        true
    }
}

impl MobKind for Allay {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(AllayExt {
            inventory: SimpleContainer::new(1),
            dancing: false,
            jukebox_pos: None,
            duplication_cooldown: 0,
        }))
    }

    /// The `FlyingPathNavigation`: no doors, floating, and paths of at least 48.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let pm = sim.path_mob(i);
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_open_doors(false);
            n.set_can_float(true);
            n.set_required_path_length(&pm, 48.0);
        }
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Flying
    }

    /// `FlyingMoveControl(this, 20, true)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Flying { max_turn: 20, hovers_in_place: true }
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Default { reset_x_rot: true }
    }

    /// `travel`: `travelFlying` at its speed.
    fn travel(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        let speed = sim.living(i).speed;
        sim.travel_flying(i, input, speed, speed, speed);
        true
    }

    fn checks_fall_damage(&self) -> bool {
        false
    }

    /// `Allay.BRAIN_PROVIDER.makeBrain`: `AllayAi.getActivities()` (the `RunOne` seeding a
    /// generator), then the sensors in order.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                swim(0.8),
                animal_panic(2.5, "minecraft:panic_causes").boxed(),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                count_down_cooldown_ticks(Memory::LikedNoteblockCooldownTicks),
                count_down_cooldown_ticks(Memory::ItemPickupCooldownTicks),
            ],
        );
        let stroll = run_one(
            sim,
            Vec::new(),
            vec![
                (random_stroll_fly(1.0), 2),
                (set_walk_target_from_look_target(1.0, 3), 2),
                (DoNothing::boxed(30, 60), 1),
            ],
        );
        let idle = priorities(
            0,
            vec![
                go_to_wanted_item(|_, _| true, 1.75, true, 32),
                go_and_give_items_to_target(),
                OneShot::boxed(StayCloseToTarget),
                set_entity_look_target_sometimes(None, 6.0, (30, 60)),
                stroll.boxed(),
            ],
        );
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(NearestItemSensor));
        for m in [Memory::LikedPlayer, Memory::LikedNoteblockPosition, Memory::LikedNoteblockCooldownTicks] {
            b.register(m);
        }
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(p, "an allay picks how to idle (`RunOne`) with a generator the game seeds uniquely");
        Some(b)
    }

    /// `Allay.customServerAiStep`: the brain, then `AllayAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Idle]);
    }

    /// `Allay.aiStep` after `Mob`'s: it heals every half second, stops dancing once the music is
    /// gone (checked every second), and its duplication cooldown runs down.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let ticks = sim.entities[i].ticks;
        if sim.entities[i].alive && sim.living(i).health > 0.0 && ticks.is_multiple_of(10) {
            sim.living_heal(i, 1.0);
        }
        if ext(sim, i).dancing && should_stop_dancing(sim, i) && ticks.is_multiple_of(20) {
            set_dancing(sim, i, false);
            ext_mut(sim, i).jukebox_pos = None;
        }
        let e = ext_mut(sim, i);
        if e.duplication_cooldown > 0 {
            e.duplication_cooldown -= 1;
        }
    }

    /// `Allay.tick` on the server after `Mob`'s: the vibration ticker, and no dancing while it
    /// panics.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.entities[i].alive {
            return;
        }
        sim.entity_vibration_tick(i);
        if sim.entities[i].alive && sim.is_panicking(i) {
            set_dancing(sim, i, false);
        }
    }

    /// `hurtServer`: the player it likes cannot hurt it.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if is_liked_player(sim, i, src.causing) {
            return false;
        }
        sim.living_hurt_server(i, src, amount)
    }

    fn considers_entity_as_ally(&self, sim: &Sim, i: usize, other: usize) -> bool {
        is_liked_player(sim, i, Some(sim.entities[other].uid))
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }

    /// `canPickUpLoot`: holding something, and not resting from a throw.
    /// `Allay.canDispenserEquipIntoSlot`: never.
    fn can_dispenser_equip_into_slot(&self, _sim: &Sim, _i: usize, _slot: Slot) -> bool {
        false
    }

    fn can_pick_up_loot(&self, sim: &Sim, i: usize) -> bool {
        !sim.brain(i).has_memory(Memory::ItemPickupCooldownTicks) && has_item_in_hand(sim, i)
    }

    /// `ITEM_PICKUP_REACH`.
    fn pickup_reach(&self) -> [f64; 3] {
        [1.0, 1.0, 1.0]
    }

    /// `wantsToPickUp`: more of what it holds, with mob griefing on and room for it.
    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        let Some(held) = sim.living(i).item(Slot::MainHand).filter(|s| s.count > 0) else { return false };
        sim.rule_on("mob_griefing", true) && ext(sim, i).inventory.can_add_item(stack) && considers_equal(held, stack)
    }

    /// `InventoryCarrier.pickUpItem`.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        let stack = stack.clone();
        if !self.wants_to_pick_up(sim, i, &stack) || !ext(sim, i).inventory.can_add_item(&stack) {
            return;
        }
        match ext_mut(sim, i).inventory.add_item(stack) {
            None => sim.entities[item].alive = false,
            Some(rest) => {
                if let EntityKind::Item { stack, .. } = &mut sim.entities[item].kind {
                    stack.count = rest.count;
                }
            }
        }
    }

    /// `Allay.dropEquipment`: what it gathered, then what it holds (unless cursed to vanish).
    fn drop_equipment(&self, sim: &mut Sim, i: usize) {
        let at = sim.entities[i].pos;
        for st in ext_mut(sim, i).inventory.remove_all_items() {
            sim.spawn_item(at, st, 10);
        }
        if let Some(held) = sim.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0)
            && !sim.ench_has(&held, "minecraft:prevent_equipment_drop")
        {
            sim.spawn_item(at, held, 10);
            sim.mob_set_item_slot(i, Slot::MainHand, None);
        }
    }

    /// `Allay.mobInteract`: a dancing allay splits in two for an amethyst shard; an empty-handed
    /// one takes one of what the player holds and likes the player; a player with an empty main
    /// hand takes back what it holds, and what it gathered drops.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let given = sim.living(player).item(hand).cloned().filter(|s| s.count > 0);
        let held = sim.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let duplicates =
            given.as_ref().is_some_and(|g| crate::mob::goals::item_in_tag(sim, g, "minecraft:duplicates_allays"));
        if ext(sim, i).dancing && duplicates && ext(sim, i).duplication_cooldown == 0 {
            duplicate(sim, i);
            sim.use_player_item(player, hand);
            return true;
        }
        if held.is_none()
            && let Some(mut one) = given.clone()
        {
            one.count = 1;
            sim.mob_set_item_slot(i, Slot::MainHand, Some(one));
            sim.use_player_item(player, hand);
            let uid = sim.entities[player].uid;
            sim.brain_mut(i).set(Memory::LikedPlayer, MemoryValue::Entity(uid));
            return true;
        }
        if let Some(held) = held
            && hand == Slot::MainHand
            && given.is_none()
        {
            sim.mob_set_item_slot(i, Slot::MainHand, None);
            let at = sim.entities[i].pos;
            for st in ext_mut(sim, i).inventory.remove_all_items() {
                sim.behavior_throw_item(i, st, at);
            }
            sim.brain_mut(i).erase(Memory::LikedPlayer);
            // `player.addItem`: into the empty main hand, taken to be the first free slot.
            sim.living_mut(player).equipment[Slot::MainHand as usize] = Some(held);
            let p = sim.entities[i].block_pos();
            sim.note(p, "the item taken from an allay goes to the player's first free slot, here the main hand");
            return true;
        }
        false
    }

    /// Its `VibrationSystem.User`: within 16.
    fn vibration_radius(&self) -> Option<i32> {
        Some(16)
    }

    /// `#minecraft:allay_can_listen`.
    fn listens_to(&self, event: GameEvent) -> bool {
        event == GameEvent::NoteBlockPlay
    }

    /// `VibrationUser.canReceiveVibration`: none with no AI; only from the note block it likes,
    /// once it likes one.
    fn can_receive_vibration(&self, sim: &Sim, i: usize, at: Pos, _event: GameEvent, _ctx: Context) -> bool {
        if sim.mob(i).no_ai {
            return false;
        }
        match liked_noteblock(sim, i) {
            None => true,
            Some(p) => close_enough(p, sim.entities[i].block_pos()) && p == at,
        }
    }

    fn on_receive_vibration(
        &self,
        sim: &mut Sim,
        i: usize,
        at: Pos,
        info: VibrationInfo,
        _distance: f32,
    ) {
        if info.event == GameEvent::NoteBlockPlay {
            hear_noteblock(sim, i, at);
        }
    }

    /// The `JukeboxListener`.
    fn direct_listener_radius(&self) -> Option<i32> {
        Some(JUKEBOX_RADIUS)
    }

    fn handle_game_event(&self, sim: &mut Sim, i: usize, event: GameEvent, at: [f64; 3]) {
        match event {
            GameEvent::JukeboxPlay => set_jukebox_playing(sim, i, containing(at), true),
            GameEvent::JukeboxStopPlay => set_jukebox_playing(sim, i, containing(at), false),
            _ => {}
        }
    }
}

/// `duplicateAllay`: a new allay where it is, kept for good, both resting from duplicating
/// for five minutes.
fn duplicate(sim: &mut Sim, i: usize) {
    let at = sim.entities[i].pos;
    let Some(uid) = sim.summon_mob("minecraft:allay", at, &MobOptions { reason: None, ..Default::default() }) else {
        return;
    };
    let Some(j) = sim.index_of(uid) else { return };
    sim.mob_mut(j).persistent = true;
    ext_mut(sim, j).duplication_cooldown = 6000;
    ext_mut(sim, i).duplication_cooldown = 6000;
}

impl Sim {
    /// Allay `uid`'s gathered items, whether it dances, and its duplication cooldown.
    pub fn allay_state(&self, uid: u64) -> Option<(Vec<Stack>, bool, i64)> {
        let i = self.index_of(uid)?;
        let a = self.mob_ext::<AllayExt>(i)?;
        let items = (0..1).filter_map(|k| a.inventory.slot(k).cloned()).filter(|s| s.count > 0).collect();
        Some((items, a.dancing, a.duplication_cooldown))
    }

    /// `BehaviorUtils.throwItem(entity, stack, targetPos, throwVelocity, handYDistanceFromEye)`.
    pub fn behavior_throw_item_with(&mut self, i: usize, st: Stack, target: [f64; 3], vel: [f32; 3], hand: f32) {
        let p = self.entities[i].pos;
        let at = [p[0], self.eye_y(i) - hand as f64, p[2]];
        let k = self.spawn_item(at, st, 10);
        self.set_owner_ref(k, Some(self.entities[i].uid));
        let d = [target[0] - p[0], target[1] - p[1], target[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
        self.entities[k].vel = [n[0] * vel[0] as f64, n[1] * vel[1] as f64, n[2] * vel[2] as f64];
    }
}
