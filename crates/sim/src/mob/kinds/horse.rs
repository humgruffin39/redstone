use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::goal::{Flags, Goal, Selector};
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, HurtByTargetGoal, LlamaFollowCaravanGoal, LookAtPlayerGoal,
    NearestAttackableTargetGoal, PanicGoal, RandomLookAroundGoal, RandomStandGoal, RandomStrollGoal, RangedAttackGoal,
    RunAroundLikeCrazyGoal, TargetGoal, TemptGoal, item_in_tag,
};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::reduced_tick_delay;
use crate::mob::{MobExt, MobKind, MobOptions, SpawnReason};
use crate::random::LegacyRandom;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use std::any::Any;

mod camel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquineType {
    Horse,
    Donkey,
    Mule,
    SkeletonHorse,
    ZombieHorse,
    Llama,
    TraderLlama,
    Camel,
    CamelHusk,
}

#[derive(Debug)]
pub struct Equine(pub EquineType);

/// Indexed by variant id.
pub const HORSE_VARIANTS: [&str; 7] = ["white", "creamy", "chestnut", "brown", "black", "gray", "dark_brown"];
/// Indexed by markings id.
pub const HORSE_MARKINGS: [&str; 5] = ["none", "white", "white_field", "white_dots", "black_dots"];
/// Indexed by variant id.
pub const LLAMA_VARIANTS: [&str; 4] = ["creamy", "white", "brown", "gray"];

const DEFAULT_DESPAWN_DELAY: i32 = 47999;
const TRAP_MAX_LIFE: i32 = 18000;

#[derive(Clone, Debug)]
pub struct HorseExt {
    pub tamed: bool,
    pub bred: bool,
    pub eating: bool,
    pub standing: bool,
    pub mouth_open: bool,
    pub temper: i32,
    pub eating_counter: i32,
    pub mouth_counter: i32,
    pub stand_counter: i32,
    pub tail_counter: i32,
    pub allow_stand_sliding: bool,
    /// A horse has its variant in the low byte and its markings in the next; a llama its variant.
    pub variant: i32,
    pub chest: bool,
    pub inventory: Vec<Option<Stack>>,
    pub strength: i32,
    pub did_spit: bool,
    pub trap: bool,
    pub trap_time: i32,
    /// Set when the trap goal turns the trap off while its selector runs; the goal goes after it.
    trap_goal_stale: bool,
    pub despawn_delay: i32,
    /// The game time it last stood up, or the negated time it last sat down.
    pub camel_pose_tick: i64,
    pub dashing: bool,
    pub dash_cooldown: i32,
}

impl Default for HorseExt {
    fn default() -> HorseExt {
        HorseExt {
            tamed: false,
            bred: false,
            eating: false,
            standing: false,
            mouth_open: false,
            temper: 0,
            eating_counter: 0,
            mouth_counter: 0,
            stand_counter: 0,
            tail_counter: 0,
            allow_stand_sliding: false,
            variant: 0,
            chest: false,
            inventory: Vec::new(),
            strength: 0,
            did_spit: false,
            trap: false,
            trap_time: 0,
            trap_goal_stale: false,
            despawn_delay: DEFAULT_DESPAWN_DELAY,
            camel_pose_tick: 0,
            dashing: false,
            dash_cooldown: 0,
        }
    }
}

impl MobExt for HorseExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &HorseExt {
    sim.mob_ext::<HorseExt>(i).expect("an equine")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut HorseExt {
    sim.mob_ext_mut::<HorseExt>(i).expect("an equine")
}

fn is_equine(sim: &Sim, i: usize) -> bool {
    sim.is_mob(i) && sim.mob_ext::<HorseExt>(i).is_some()
}

fn equine_type(sim: &Sim, i: usize) -> Option<EquineType> {
    Some(match sim.living(i).id.as_str() {
        "minecraft:horse" => EquineType::Horse,
        "minecraft:donkey" => EquineType::Donkey,
        "minecraft:mule" => EquineType::Mule,
        "minecraft:skeleton_horse" => EquineType::SkeletonHorse,
        "minecraft:zombie_horse" => EquineType::ZombieHorse,
        "minecraft:llama" => EquineType::Llama,
        "minecraft:trader_llama" => EquineType::TraderLlama,
        "minecraft:camel" => EquineType::Camel,
        "minecraft:camel_husk" => EquineType::CamelHusk,
        _ => return None,
    })
}

impl EquineType {
    fn is_llama(self) -> bool {
        matches!(self, EquineType::Llama | EquineType::TraderLlama)
    }

    fn is_chested(self) -> bool {
        matches!(self, EquineType::Donkey | EquineType::Mule | EquineType::Llama | EquineType::TraderLlama)
    }

    fn is_camel(self) -> bool {
        matches!(self, EquineType::Camel | EquineType::CamelHusk)
    }

    fn can_perform_rearing(self) -> bool {
        !self.is_llama() && !self.is_camel()
    }

    fn has_eating_sound(self) -> bool {
        self != EquineType::SkeletonHorse
    }

    fn has_angry_sound(self) -> bool {
        self != EquineType::SkeletonHorse
    }

    fn can_eat_grass(self) -> bool {
        !self.is_llama()
    }

    fn may_age_up(self) -> bool {
        !matches!(self, EquineType::SkeletonHorse | EquineType::ZombieHorse)
    }

    fn max_temper(self) -> i32 {
        if self.is_llama() { 30 } else { 100 }
    }

    fn id(self) -> &'static str {
        match self {
            EquineType::Horse => "minecraft:horse",
            EquineType::Donkey => "minecraft:donkey",
            EquineType::Mule => "minecraft:mule",
            EquineType::SkeletonHorse => "minecraft:skeleton_horse",
            EquineType::ZombieHorse => "minecraft:zombie_horse",
            EquineType::Llama => "minecraft:llama",
            EquineType::TraderLlama => "minecraft:trader_llama",
            EquineType::Camel => "minecraft:camel",
            EquineType::CamelHusk => "minecraft:camel_husk",
        }
    }
}

fn generate_max_health(next_int: &mut impl FnMut(i32) -> i32) -> f32 {
    let a = next_int(8);
    let b = next_int(9);
    15.0f32 + a as f32 + b as f32
}

fn generate_jump_strength(next: &mut impl FnMut() -> f64) -> f64 {
    let a = next();
    let b = next();
    let c = next();
    0.4f32 as f64 + a * 0.2 + b * 0.2 + c * 0.2
}

fn generate_speed(next: &mut impl FnMut() -> f64) -> f64 {
    let a = next();
    let b = next();
    let c = next();
    (0.45f32 as f64 + a * 0.3 + b * 0.3 + c * 0.3) * 0.25
}

fn generate_zombie_horse_jump_strength(next: &mut impl FnMut() -> f64) -> f64 {
    let a = next();
    let b = next();
    let c = next();
    0.5 + a * 0.06666666666666667 + b * 0.06666666666666667 + c * 0.06666666666666667
}

fn generate_zombie_horse_speed(next: &mut impl FnMut() -> f64) -> f64 {
    let a = next();
    let b = next();
    let c = next();
    (9.0 + a * 1.0 + b * 1.0 + c * 1.0) / 42.16f32 as f64
}

/// The bounds are rounded to `f32`, as `AbstractHorse` keeps them as floats.
fn attribute_ranges() -> [(&'static str, f64, f64); 3] {
    let min_health = generate_max_health(&mut |_| 0) as f64;
    let max_health = generate_max_health(&mut |n| n - 1) as f64;
    let min_jump = generate_jump_strength(&mut || 0.0) as f32 as f64;
    let max_jump = generate_jump_strength(&mut || 1.0) as f32 as f64;
    let min_speed = generate_speed(&mut || 0.0) as f32 as f64;
    let max_speed = generate_speed(&mut || 1.0) as f32 as f64;
    [
        ("minecraft:max_health", min_health, max_health),
        ("minecraft:jump_strength", min_jump, max_jump),
        ("minecraft:movement_speed", min_speed, max_speed),
    ]
}

pub fn create_offspring_attribute(a: f64, b: f64, min: f64, max: f64, random: &mut LegacyRandom) -> f64 {
    let a = a.clamp(min, max);
    let b = b.clamp(min, max);
    let margin = 0.15 * (max - min);
    let range = (a - b).abs() + margin * 2.0;
    let average = (a + b) / 2.0;
    let x = random.next_double();
    let y = random.next_double();
    let z = random.next_double();
    let quality = (x + y + z) / 3.0 - 0.5;
    let v = average + range * quality;
    if v > max {
        max - (v - max)
    } else if v < min {
        min + (min - v)
    } else {
        v
    }
}

/// The order of `attribute_ranges` is the order of the draws.
fn set_offspring_attributes(sim: &mut Sim, i: usize, partner: usize, baby: usize) {
    for (attr, min, max) in attribute_ranges() {
        let a = sim.living(i).attributes.base(attr);
        let b = sim.living(partner).attributes.base(attr);
        let mut r = sim.entities[i].random.clone();
        let v = create_offspring_attribute(a, b, min, max, &mut r);
        sim.entities[i].random = r;
        sim.living_mut(baby).attributes.set_base(attr, v);
    }
}

fn randomize_attributes(sim: &mut Sim, i: usize, t: EquineType) {
    let mut r = sim.random.clone();
    let mut set = Vec::new();
    match t {
        EquineType::Horse => {
            set.push(("minecraft:max_health", generate_max_health(&mut |n| r.next_int(n)) as f64));
            set.push(("minecraft:movement_speed", generate_speed(&mut || r.next_double())));
            set.push(("minecraft:jump_strength", generate_jump_strength(&mut || r.next_double())));
        }
        EquineType::Donkey | EquineType::Mule | EquineType::Llama | EquineType::TraderLlama => {
            set.push(("minecraft:max_health", generate_max_health(&mut |n| r.next_int(n)) as f64));
        }
        EquineType::SkeletonHorse => {
            set.push(("minecraft:jump_strength", generate_jump_strength(&mut || r.next_double())));
        }
        EquineType::ZombieHorse => {
            set.push(("minecraft:jump_strength", generate_zombie_horse_jump_strength(&mut || r.next_double())));
            set.push(("minecraft:movement_speed", generate_zombie_horse_speed(&mut || r.next_double())));
        }
        EquineType::Camel | EquineType::CamelHusk => {}
    }
    sim.random = r;
    for (attr, v) in set {
        sim.living_mut(i).attributes.set_base(attr, v);
    }
}

fn set_eating(sim: &mut Sim, i: usize, eating: bool) {
    ext_mut(sim, i).eating = eating;
}

fn set_standing(sim: &mut Sim, i: usize, ticks: i32) {
    let e = ext_mut(sim, i);
    e.eating = false;
    e.standing = true;
    e.stand_counter = ticks;
}

fn clear_standing(sim: &mut Sim, i: usize) {
    let e = ext_mut(sim, i);
    e.standing = false;
    e.stand_counter = 0;
}

fn stand_if_possible(sim: &mut Sim, i: usize, t: EquineType) {
    if t.can_perform_rearing() {
        set_standing(sim, i, 20);
    }
}

fn make_mad(sim: &mut Sim, i: usize, t: EquineType) {
    if !ext(sim, i).standing {
        stand_if_possible(sim, i, t);
        if t.has_angry_sound() {
            sim.voice_pitch(i);
        }
    }
}

fn modify_temper(sim: &mut Sim, i: usize, t: EquineType, amount: i32) -> i32 {
    let e = ext_mut(sim, i);
    e.temper = (e.temper + amount).clamp(0, t.max_temper());
    e.temper
}

fn inventory_columns(sim: &Sim, i: usize, t: EquineType) -> usize {
    let e = ext(sim, i);
    if !t.is_chested() || !e.chest {
        0
    } else if t.is_llama() {
        e.strength.max(0) as usize
    } else {
        5
    }
}

fn create_inventory(sim: &mut Sim, i: usize, t: EquineType) {
    let size = inventory_columns(sim, i, t) * 3;
    let e = ext_mut(sim, i);
    let mut inv = vec![None; size];
    for (k, st) in e.inventory.iter().enumerate().take(size) {
        inv[k] = st.clone();
    }
    e.inventory = inv;
}

fn can_parent(sim: &Sim, i: usize) -> bool {
    let e = &sim.entities[i];
    let l = sim.living(i);
    e.passengers.is_empty()
        && e.vehicle.is_none()
        && ext(sim, i).tamed
        && !sim.mob(i).is_baby()
        && l.health >= l.max_health()
        && sim.animal_in_love(i)
}

fn age_up(sim: &mut Sim, i: usize, seconds: i32, forced: bool) {
    let old = sim.mob(i).age;
    let age = (old + seconds * 20).min(0);
    let delta = age - old;
    sim.mob_set_age(i, age);
    if forced {
        let m = sim.mob_mut(i);
        m.forced_age += delta;
        if m.forced_age_timer == 0 {
            m.forced_age_timer = 40;
        }
    }
    if sim.mob(i).age == 0 {
        let f = sim.mob(i).forced_age;
        sim.mob_set_age(i, f);
    }
}

fn entity_event(sim: &mut Sim, i: usize, event: GameEvent, source: usize) {
    let at = sim.entities[i].pos;
    let uid = sim.entities[source].uid;
    sim.game_event(event, at, Context::of(Some(Source::Entity(uid)), None));
}

#[derive(Clone, Copy)]
pub(super) enum Allowed {
    Tag(&'static str),
    Llamas,
}

impl Allowed {
    pub(super) fn allows(self, sim: &Sim, i: usize) -> bool {
        match self {
            Allowed::Tag(tag) => sim.entity_type_is(i, tag),
            Allowed::Llamas => equine_type(sim, i).is_some_and(|t| t.is_llama()),
        }
    }
}

/// The slot, `equipOnInteract` and who may wear it, hard-coded from `Items` and `Equippable`
/// because the game data has no components.
pub(super) fn equippable(sim: &Sim, st: &Stack) -> Option<(Slot, bool, Allowed)> {
    let id = st.item.as_str();
    if id == "minecraft:saddle" {
        return Some((Slot::Saddle, true, Allowed::Tag("minecraft:can_equip_saddle")));
    }
    if id.ends_with("_horse_armor") {
        return Some((Slot::Body, false, Allowed::Tag("minecraft:can_wear_horse_armor")));
    }
    if id.ends_with("_harness") {
        return Some((Slot::Body, true, Allowed::Tag("minecraft:can_equip_harness")));
    }
    if id.ends_with("nautilus_armor") {
        return Some((Slot::Body, true, Allowed::Tag("minecraft:can_wear_nautilus_armor")));
    }
    if item_in_tag(sim, st, "minecraft:wool_carpets") {
        return Some((Slot::Body, false, Allowed::Llamas));
    }
    None
}

/// The types not listed override `canUseSlot` to take anything.
fn can_use_slot(sim: &Sim, i: usize, t: EquineType, slot: Slot) -> bool {
    if matches!(t, EquineType::Donkey | EquineType::Mule | EquineType::Camel | EquineType::CamelHusk)
        && slot == Slot::Saddle
    {
        return sim.is_alive(i) && !sim.mob(i).is_baby() && ext(sim, i).tamed;
    }
    true
}

fn is_equippable_in_slot(sim: &Sim, i: usize, t: EquineType, st: &Stack, slot: Slot) -> bool {
    match equippable(sim, st) {
        None => slot == Slot::MainHand && can_use_slot(sim, i, t, Slot::MainHand),
        Some((s, _, allowed)) => {
            s == slot
                && can_use_slot(sim, i, t, s)
                && match allowed {
                    Allowed::Tag(tag) => sim.entity_type_is(i, tag),
                    Allowed::Llamas => t.is_llama(),
                }
        }
    }
}

fn has_valid_equippable(sim: &Sim, i: usize, t: EquineType, slot: Slot) -> bool {
    sim.living(i).item(slot).filter(|s| s.count > 0).is_some_and(|s| is_equippable_in_slot(sim, i, t, s, slot))
}

pub(super) fn equip(sim: &mut Sim, i: usize, slot: Slot, st: Stack) {
    let old = sim.living(i).item(slot).cloned();
    sim.living_mut(i).equipment[slot as usize] = Some(st.clone());
    sim.mob_mut(i).drop_chances[slot as usize] = 2.0;
    let same = old.as_ref().is_some_and(|o| o.item == st.item && o.components == st.components);
    if !same && !sim.entities[i].first_tick {
        let eq = equippable(sim, &st);
        if !sim.living(i).silent && eq.is_some_and(|e| e.0 == slot) {
            // The seed of the equip sound.
            sim.entities[i].random.next_long();
        }
        let ev = if eq.is_some() { GameEvent::Equip } else { GameEvent::Unequip };
        entity_event(sim, i, ev, i);
    }
}

pub(super) fn held(sim: &Sim, p: usize, hand: Slot) -> Option<Stack> {
    sim.living(p).item(hand).filter(|s| s.count > 0).cloned()
}

fn consume_held(sim: &mut Sim, p: usize, hand: Slot) {
    if sim.is_creative(p) {
        return;
    }
    split_held(sim, p, hand);
}

/// Takes one even in creative, unlike `consume_held`.
pub(super) fn split_held(sim: &mut Sim, p: usize, hand: Slot) {
    let slot = &mut sim.living_mut(p).equipment[hand as usize];
    if let Some(st) = slot {
        st.count = st.count.saturating_sub(1);
        if st.count == 0 {
            *slot = None;
        }
    }
}

fn holding(sim: &Sim, p: usize, item: &str) -> bool {
    [Slot::MainHand, Slot::OffHand].into_iter().any(|h| held(sim, p, h).is_some_and(|s| s.item == item))
}

fn eating(sim: &mut Sim, i: usize, t: EquineType) {
    let e = ext_mut(sim, i);
    e.mouth_counter = 1;
    e.mouth_open = true;
    if !sim.living(i).silent && t.has_eating_sound() {
        // The pitch of the eating sound.
        let r = &mut sim.entities[i].random;
        r.next_float();
        r.next_float();
    }
}

fn handle_eating(sim: &mut Sim, i: usize, p: usize, t: EquineType, st: &Stack) -> bool {
    let tamed = ext(sim, i).tamed;
    let mut used = false;
    let (heal, age_by, temper, love) = if t.is_llama() {
        match st.item.as_str() {
            "minecraft:wheat" => (2.0, 10, 3, false),
            "minecraft:hay_block" => (10.0, 90, 6, true),
            _ => (0.0, 0, 0, false),
        }
    } else {
        match st.item.as_str() {
            "minecraft:wheat" => (2.0, 20, 3, false),
            "minecraft:sugar" => (1.0, 30, 3, false),
            "minecraft:hay_block" => (20.0, 180, 0, false),
            "minecraft:apple" => (3.0, 60, 3, false),
            "minecraft:red_mushroom" => (3.0, 0, 3, false),
            "minecraft:carrot" => (3.0, 60, 3, false),
            "minecraft:golden_carrot" => (4.0, 60, 5, true),
            "minecraft:golden_apple" | "minecraft:enchanted_golden_apple" => (10.0, 240, 10, true),
            _ => (0.0, 0, 0, false),
        }
    };
    // Only the llama's version asks `canFallInLove`, so a zombie horse is not tested here.
    if love && tamed && sim.mob(i).age == 0 && !sim.animal_in_love(i) {
        used = true;
        sim.animal_set_in_love(i, Some(p));
    }
    let l = sim.living(i);
    if l.health < l.max_health() && heal > 0.0 {
        sim.living_heal(i, heal);
        used = true;
    }
    if sim.mob(i).is_baby() && age_by > 0 && !sim.mob(i).age_locked {
        // The place of the happy villager particle.
        sim.random_xyz(i, 1.0);
        age_up(sim, i, age_by, false);
        used = true;
    }
    if temper > 0 && (used || !tamed) && ext(sim, i).temper < t.max_temper() {
        modify_temper(sim, i, t, temper);
        used = true;
    }
    if used {
        if t.is_llama() {
            if !sim.living(i).silent {
                // The pitch of the eating sound.
                let r = &mut sim.entities[i].random;
                r.next_float();
                r.next_float();
            }
        } else {
            eating(sim, i, t);
            entity_event(sim, i, GameEvent::Eat, i);
        }
    }
    used
}

fn do_player_ride(sim: &mut Sim, i: usize, p: usize, t: EquineType) {
    if t == EquineType::TraderLlama && leashed_to_wandering_trader(sim, i) {
        return;
    }
    set_eating(sim, i, false);
    clear_standing(sim, i);
    let (y, x) = (sim.living(i).y_rot, sim.living(i).x_rot);
    {
        let l = sim.living_mut(p);
        l.y_rot = y;
        l.x_rot = x;
    }
    if sim.entity_start_riding(p, i, false) {
        let l = sim.living_mut(p);
        l.y_rot = y;
        l.y_rot_o = y;
        l.x_rot = x;
        l.x_rot_o = x;
    }
}

fn animal_interact(sim: &mut Sim, i: usize, p: usize, hand: Slot, t: EquineType) -> bool {
    let Some(st) = held(sim, p, hand) else { return false };
    if sim.animal_is_food(i, &st) {
        let age = sim.mob(i).age;
        let can_fall_in_love = !matches!(t, EquineType::ZombieHorse | EquineType::CamelHusk) && sim.mob(i).in_love <= 0;
        if age == 0 && can_fall_in_love {
            consume_held(sim, p, hand);
            sim.animal_set_in_love(i, Some(p));
            return true;
        }
        if t.may_age_up() && sim.mob(i).is_baby() && !sim.mob(i).age_locked {
            consume_held(sim, p, hand);
            let seconds = ((-age / 20) as f32 * 0.1f32) as i32;
            age_up(sim, i, seconds, true);
            return true;
        }
    }
    sim.ageable_mob_interact(i, p, hand)
}

fn abstract_horse_interact(sim: &mut Sim, i: usize, p: usize, hand: Slot, t: EquineType) -> bool {
    let crouching = sim.player_state(p).is_some_and(|s| s.crouching);
    if !sim.entities[i].passengers.is_empty() || sim.mob(i).is_baby() {
        return animal_interact(sim, i, p, hand, t);
    }
    if ext(sim, i).tamed && crouching {
        sim.mount_open_inventory(i, p);
        return true;
    }
    if let Some(st) = held(sim, p, hand) {
        if let Some((slot, true, _)) = equippable(sim, &st)
            && is_equippable_in_slot(sim, i, t, &st, slot)
            && sim.living(i).item(slot).is_none_or(|s| s.count == 0)
            && sim.is_alive(i)
        {
            split_held(sim, p, hand);
            equip(sim, i, slot, Stack { count: 1, ..st });
            return true;
        }
        if is_equippable_in_slot(sim, i, t, &st, Slot::Body) && !has_valid_equippable(sim, i, t, Slot::Body) {
            consume_held(sim, p, hand);
            equip(sim, i, Slot::Body, Stack { count: 1, ..st });
            return true;
        }
    }
    do_player_ride(sim, i, p, t);
    true
}

fn mob_interact(sim: &mut Sim, i: usize, p: usize, hand: Slot, t: EquineType) -> bool {
    if t.is_camel() {
        return camel::mob_interact(sim, i, p, hand, t);
    }
    let tamed = ext(sim, i).tamed;
    if t == EquineType::SkeletonHorse {
        return tamed && abstract_horse_interact(sim, i, p, hand, t);
    }
    let baby = sim.mob(i).is_baby();
    let crouching = sim.player_state(p).is_some_and(|s| s.crouching);
    let open_inventory = !baby && tamed && crouching;
    let dandelion = t != EquineType::ZombieHorse && baby && holding(sim, p, "minecraft:golden_dandelion");
    if sim.entities[i].passengers.is_empty()
        && !open_inventory
        && !dandelion
        && let Some(st) = held(sim, p, hand)
    {
        if sim.animal_is_food(i, &st) {
            let ate = handle_eating(sim, i, p, t, &st);
            if ate {
                consume_held(sim, p, hand);
            }
            return ate;
        }
        if !tamed {
            make_mad(sim, i, t);
            return true;
        }
        if t.is_chested() && !ext(sim, i).chest && st.item == "minecraft:chest" {
            ext_mut(sim, i).chest = true;
            // The pitch of `playChestEquipsSound`.
            let r = &mut sim.entities[i].random;
            r.next_float();
            r.next_float();
            consume_held(sim, p, hand);
            create_inventory(sim, i, t);
            return true;
        }
    }
    abstract_horse_interact(sim, i, p, hand, t)
}

fn leashed_to_wandering_trader(sim: &Sim, i: usize) -> bool {
    sim.mob(i)
        .leash_holder
        .and_then(|u| sim.index_of(u))
        .is_some_and(|h| sim.entity_type_id(h) == "minecraft:wandering_trader")
}

fn spit(sim: &mut Sim, i: usize, target: usize) {
    sim.mob_spit(i, target);
    ext_mut(sim, i).did_spit = true;
}

#[derive(Clone, Debug)]
pub struct LlamaHurtByTargetGoal(pub HurtByTargetGoal);

impl Goal for LlamaHurtByTargetGoal {
    goal_basics!("LlamaHurtByTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).did_spit {
            ext_mut(sim, me).did_spit = false;
            return false;
        }
        self.0.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me);
    }
}

#[derive(Clone, Debug)]
pub struct LlamaAttackWolfGoal {
    base: TargetGoal,
    random_interval: i32,
    target: Option<u64>,
}

impl LlamaAttackWolfGoal {
    pub fn new() -> LlamaAttackWolfGoal {
        LlamaAttackWolfGoal {
            base: TargetGoal::new(false, true),
            random_interval: reduced_tick_delay(16),
            target: None,
        }
    }

    fn follow_distance(sim: &Sim, me: usize) -> f64 {
        TargetGoal::follow_distance(sim, me) * 0.25
    }
}

impl Default for LlamaAttackWolfGoal {
    fn default() -> Self {
        LlamaAttackWolfGoal::new()
    }
}

fn untamed_wolf(sim: &Sim, _source: Option<usize>, j: usize) -> bool {
    !(sim.is_mob(j) && sim.mob(j).owner.is_some())
}

impl Goal for LlamaAttackWolfGoal {
    goal_basics!("LlamaAttackWolfGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.random_interval > 0 && sim.entities[me].random.next_int(self.random_interval) != 0 {
            return false;
        }
        let d = LlamaAttackWolfGoal::follow_distance(sim, me);
        let t = Targeting::combat().range(d).selector(untamed_wolf);
        let area = inflate(&sim.entities[me].aabb(), d, d, d);
        let wolves = sim.living_in(&area, EntityFilter::Class("Wolf"));
        let p = sim.entities[me].pos;
        let at = [p[0], sim.eye_y(me), p[2]];
        let found = sim.nearest_of(wolves, &t, Some(me), at);
        self.target = found.map(|j| sim.entities[j].uid);
        self.target.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let target = sim.mob_target(me).or_else(|| self.base.target_mob.and_then(|u| sim.index_of(u)));
        let Some(t) = target else { return false };
        if !sim.can_attack(me, t) {
            return false;
        }
        let within = LlamaAttackWolfGoal::follow_distance(sim, me);
        if sim.dist_sqr_between(me, t) > within * within {
            return false;
        }
        sim.mob_set_target(me, Some(t));
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = self.target.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, t);
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

#[derive(Clone, Debug)]
pub struct TraderLlamaDefendWanderingTraderGoal {
    base: TargetGoal,
    owner_last_hurt_by: Option<u64>,
    timestamp: u32,
}

impl TraderLlamaDefendWanderingTraderGoal {
    pub fn new() -> TraderLlamaDefendWanderingTraderGoal {
        TraderLlamaDefendWanderingTraderGoal {
            base: TargetGoal::new(false, false),
            owner_last_hurt_by: None,
            timestamp: 0,
        }
    }

    fn trader(sim: &Sim, me: usize) -> Option<usize> {
        sim.mob(me)
            .leash_holder
            .and_then(|u| sim.index_of(u))
            .filter(|&h| sim.entity_type_id(h) == "minecraft:wandering_trader")
    }
}

impl Default for TraderLlamaDefendWanderingTraderGoal {
    fn default() -> Self {
        TraderLlamaDefendWanderingTraderGoal::new()
    }
}

impl Goal for TraderLlamaDefendWanderingTraderGoal {
    goal_basics!("TraderLlamaDefendWanderingTraderGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(owner) = TraderLlamaDefendWanderingTraderGoal::trader(sim, me) else { return false };
        let l = sim.living(owner);
        self.owner_last_hurt_by = l.last_hurt_by_mob;
        let ts = l.last_hurt_by_mob_time;
        let by = self.owner_last_hurt_by.and_then(|u| sim.index_of(u));
        ts != self.timestamp && self.base.can_attack(sim, me, by, &Targeting::combat())
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let by = self.owner_last_hurt_by.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, by);
        if let Some(owner) = TraderLlamaDefendWanderingTraderGoal::trader(sim, me) {
            self.timestamp = sim.living(owner).last_hurt_by_mob_time;
        }
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

fn trader_llama_maybe_despawn(sim: &mut Sim, i: usize) {
    let to_trader = leashed_to_wandering_trader(sim, i);
    let leashed_elsewhere = sim.mob(i).leash_holder.is_some() && !to_trader;
    let players =
        sim.entities[i].passengers.iter().filter_map(|u| sim.index_of(*u)).filter(|&j| sim.is_player(j)).count();
    let m = sim.mob(i);
    let can_despawn = !ext(sim, i).tamed && !leashed_elsewhere && players != 1 && !m.age_locked && !m.persistent;
    if !can_despawn {
        return;
    }
    let traders = if to_trader { m.leash_holder.and_then(|h| sim.trader_by_id(h)).map(|t| t.despawn_delay) } else { None };
    let e = ext_mut(sim, i);
    e.despawn_delay = traders.unwrap_or(e.despawn_delay) - 1;
    if e.despawn_delay <= 0 {
        sim.remove_leash(i);
        sim.remove_entity(i);
    }
}

/// With `deferred`, while the goal selector runs, the goal is taken away right after it.
fn set_trap(sim: &mut Sim, i: usize, trap: bool, deferred: bool) {
    if ext(sim, i).trap == trap {
        return;
    }
    ext_mut(sim, i).trap = trap;
    if trap {
        sim.mob_mut(i).goals.add(1, SkeletonTrapGoal);
    } else if deferred {
        ext_mut(sim, i).trap_goal_stale = true;
    } else {
        sim.remove_goals(i, Selector::Goals, |g| g.name() == "SkeletonTrapGoal");
    }
}

#[derive(Clone, Debug, Default)]
pub struct SkeletonTrapGoal;

impl SkeletonTrapGoal {
    fn create_horse(sim: &mut Sim, me: usize) -> Option<usize> {
        let at = sim.entities[me].pos;
        let opts = MobOptions { reason: Some(SpawnReason::Triggered), ..Default::default() };
        let uid = sim.summon_mob("minecraft:skeleton_horse", at, &opts)?;
        let h = sim.index_of(uid)?;
        sim.entities[h].invulnerable_time = 60;
        sim.mob_mut(h).persistent = true;
        ext_mut(sim, h).tamed = true;
        sim.mob_set_age(h, 0);
        Some(h)
    }

    fn create_skeleton(sim: &mut Sim, horse: usize) -> Option<usize> {
        let at = sim.entities[horse].pos;
        let opts = MobOptions { reason: Some(SpawnReason::Triggered), ..Default::default() };
        let uid = sim.summon_mob("minecraft:skeleton", at, &opts)?;
        let s = sim.index_of(uid)?;
        sim.entities[s].invulnerable_time = 60;
        sim.mob_mut(s).persistent = true;
        if sim.living(s).item(Slot::Head).is_none() {
            let helmet = sim.stack_of("minecraft:iron_helmet");
            sim.living_mut(s).equipment[Slot::Head as usize] = Some(helmet);
        }
        let special = sim.special_multiplier(sim.entities[horse].block_pos());
        for slot in [Slot::MainHand, Slot::Head] {
            if let Some(st) = sim.living_mut(s).equipment[slot as usize].as_mut() {
                crate::enchant::clear_enchantments(st);
            }
            sim.mob_enchant_from_provider(s, slot, "minecraft:mob_spawn_equipment", special, crate::enchant::Rng::Entity(s));
        }
        Some(s)
    }
}

impl Goal for SkeletonTrapGoal {
    goal_basics!("SkeletonTrapGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let at = sim.entities[me].pos;
        sim.nearest_player(at, 10.0, |s, j| !s.is_spectator(j) && s.is_alive(j)).is_some()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        set_trap(sim, me, false, true);
        ext_mut(sim, me).tamed = true;
        sim.mob_set_age(me, 0);
        let at = sim.entities[me].pos;
        sim.summon_lightning(at, true);
        let Some(skeleton) = SkeletonTrapGoal::create_skeleton(sim, me) else { return };
        sim.entity_start_riding(skeleton, me, false);
        for _ in 0..3 {
            let Some(h) = SkeletonTrapGoal::create_horse(sim, me) else { continue };
            let Some(s) = SkeletonTrapGoal::create_skeleton(sim, h) else { continue };
            sim.entity_start_riding(s, h, false);
            let r = &mut sim.entities[me].random;
            let x = r.triangle(0.0, 1.1485);
            let z = r.triangle(0.0, 1.1485);
            sim.entity_push_by(h, [x, 0.0, z]);
        }
        let p = sim.entities[me].block_pos();
        sim.chance(p, "a skeleton trap pushes its horsemen apart by amounts drawn by chance");
    }
}

fn horse_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:horse_food")
}

fn horse_tempt(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:horse_tempt_items")
}

fn zombie_horse_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:zombie_horse_food")
}

fn llama_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:llama_food")
}

fn llama_tempt(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:llama_tempt_items")
}

fn not_zombified_piglin(sim: &Sim, _source: Option<usize>, j: usize) -> bool {
    sim.entity_type_id(j) != "minecraft:zombified_piglin"
}

fn bred_horse(sim: &Sim, _source: Option<usize>, j: usize) -> bool {
    is_equine(sim, j) && ext(sim, j).bred
}

/// The game makes this path and never follows it.
fn follow_mommy(sim: &mut Sim, i: usize) {
    if !(ext(sim, i).bred && sim.mob(i).is_baby() && !ext(sim, i).eating) {
        return;
    }
    let t = Targeting::non_combat().range(16.0).ignore_line_of_sight().selector(bred_horse);
    let area = inflate(&sim.entities[i].aabb(), 16.0, 16.0, 16.0);
    let horses = sim.living_in(&area, EntityFilter::Class("AbstractHorse"));
    let at = sim.entities[i].pos;
    if let Some(m) = sim.nearest_of(horses, &t, Some(i), at)
        && sim.dist_sqr_between(i, m) > 4.0
    {
        sim.mob_create_path_to(i, m, 0);
    }
}

impl Equine {
    fn register_horse_goals(&self, sim: &mut Sim, i: usize) {
        let mut breed = BreedGoal::new(1.0);
        breed.partner_class = Some("AbstractHorse");
        let stand = RandomStandGoal::new(sim, i);
        {
            let g = &mut sim.mob_mut(i).goals;
            g.add(1, RunAroundLikeCrazyGoal::new(1.2));
            g.add(2, breed);
            g.add(4, FollowParentGoal::new(1.0));
            g.add(6, RandomStrollGoal::water_avoiding(0.7));
            g.add(7, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
            g.add(8, RandomLookAroundGoal::new());
            g.add(9, stand);
        }
        match self.0 {
            EquineType::SkeletonHorse => {}
            EquineType::ZombieHorse => {
                let float = FloatGoal::new(sim, i);
                let g = &mut sim.mob_mut(i).goals;
                g.add(0, float);
                g.add(3, TemptGoal::new(1.25, zombie_horse_food, false));
            }
            _ => {
                let float = FloatGoal::new(sim, i);
                let g = &mut sim.mob_mut(i).goals;
                g.add(0, float);
                // `MountPanicGoal` is a `PanicGoal` unless `isMobControlled`, never true for these types.
                g.add(1, PanicGoal::new(1.2));
                g.add(3, TemptGoal::new(1.25, horse_tempt, false));
            }
        }
    }

    fn register_llama_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        let g = &mut m.goals;
        g.add(0, float);
        g.add(1, RunAroundLikeCrazyGoal::new(1.2));
        g.add(2, LlamaFollowCaravanGoal::new(2.1f32 as f64));
        g.add(3, RangedAttackGoal::new(1.25, 40, 20.0));
        g.add(3, PanicGoal::new(1.2));
        g.add(4, BreedGoal::new(1.0));
        g.add(5, TemptGoal::new(1.25, llama_tempt, false));
        g.add(6, FollowParentGoal::new(1.0));
        g.add(7, RandomStrollGoal::water_avoiding(0.7));
        g.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(9, RandomLookAroundGoal::new());
        m.targets.add(1, LlamaHurtByTargetGoal(HurtByTargetGoal::new(Vec::new())));
        m.targets.add(2, LlamaAttackWolfGoal::new());
        if self.0 == EquineType::TraderLlama {
            m.goals.add(1, PanicGoal::new(2.0));
            m.targets.add(1, TraderLlamaDefendWanderingTraderGoal::new());
            m.targets.add(
                2,
                NearestAttackableTargetGoal::with(
                    EntityFilter::Class("Zombie"),
                    10,
                    true,
                    false,
                    Some(not_zombified_piglin),
                ),
            );
            m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractIllager"), true));
        }
    }

    fn offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let partner_type = equine_type(sim, partner);
        let child_type = match self.0 {
            EquineType::Horse if partner_type == Some(EquineType::Donkey) => EquineType::Mule,
            EquineType::Donkey if partner_type == Some(EquineType::Horse) => EquineType::Mule,
            t => t,
        };
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob(child_type.id(), at, &opts)?;
        let c = sim.index_of(uid)?;
        match self.0 {
            EquineType::Horse if child_type == EquineType::Horse => {
                let mine = ext(sim, i).variant;
                let theirs = ext(sim, partner).variant;
                let r = &mut sim.entities[i].random;
                let skin = r.next_int(9);
                let variant = if skin < 4 {
                    mine & 0xFF
                } else if skin < 8 {
                    theirs & 0xFF
                } else {
                    r.next_int(7)
                };
                let mark = r.next_int(5);
                let markings = if mark < 2 {
                    (mine & 0xFF00) >> 8
                } else if mark < 4 {
                    (theirs & 0xFF00) >> 8
                } else {
                    r.next_int(5)
                };
                ext_mut(sim, c).variant = variant & 0xFF | markings << 8 & 0xFF00;
                set_offspring_attributes(sim, i, partner, c);
            }
            EquineType::Horse | EquineType::Donkey => set_offspring_attributes(sim, i, partner, c),
            EquineType::Llama | EquineType::TraderLlama => {
                if self.0 == EquineType::TraderLlama {
                    sim.mob_mut(c).persistent = true;
                }
                set_offspring_attributes(sim, i, partner, c);
                let mine = ext(sim, i).strength;
                let theirs = ext(sim, partner).strength;
                let r = &mut sim.entities[i].random;
                let mut strength = r.next_int(mine.max(theirs)) + 1;
                if r.next_float() < 0.03 {
                    strength += 1;
                }
                let variant = if r.next_bool() { ext(sim, i).variant } else { ext(sim, partner).variant };
                let e = ext_mut(sim, c);
                e.strength = strength.clamp(1, 5);
                e.variant = variant;
            }
            _ => {}
        }
        Some(c)
    }
}

impl MobKind for Equine {
    fn llama_strength(&self, sim: &Sim, i: usize) -> i32 {
        ext(sim, i).strength
    }

    fn sun_protection_slot(&self) -> Slot {
        if self.0 == EquineType::ZombieHorse { Slot::Body } else { Slot::Head }
    }

    fn water_slow_down(&self) -> f32 {
        if self.0 == EquineType::SkeletonHorse { 0.96 } else { 0.8 }
    }

    fn pushable(&self, _m: &crate::mob::MobState, ridden: bool, _base: bool) -> bool {
        !ridden
    }

    fn on_climbable(&self, _m: &crate::mob::MobState) -> Option<bool> {
        Some(false)
    }

    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        equine_type(sim, i).is_some_and(|t| mob_interact(sim, i, player, hand, t))
    }

    fn on_elastic_leash_pull(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).eating {
            set_eating(sim, i, false);
        }
        if sim.entity_is_class(i, "Camel") {
            camel::leash_pull(sim, i);
        }
    }

    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        can_use_slot(sim, i, self.0, slot)
    }

    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        matches!(slot, Slot::Body | Slot::Saddle) && ext(sim, i).tamed || self.can_pick_up_loot(sim, i)
    }

    fn register_goals(&self, sim: &mut Sim, i: usize) {
        if self.0.is_camel() {
            return;
        }
        if self.0.is_llama() {
            self.register_llama_goals(sim, i);
        } else {
            self.register_horse_goals(sim, i);
        }
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(HorseExt::default()))
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<crate::mob::brain::Brain> {
        if self.0.is_camel() { camel::make_brain(sim, i) } else { None }
    }

    fn move_kind(&self) -> crate::mob::MoveKind {
        if self.0.is_camel() { crate::mob::MoveKind::Custom } else { crate::mob::MoveKind::Default }
    }

    fn look_kind(&self) -> crate::mob::control::LookKind {
        if self.0.is_camel() {
            crate::mob::control::LookKind::Custom
        } else {
            crate::mob::control::LookKind::Default { reset_x_rot: true }
        }
    }

    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        camel::move_tick(sim, i);
    }

    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        camel::look_tick(sim, i);
    }

    fn body_control_enabled(&self, sim: &Sim, i: usize) -> bool {
        !self.0.is_camel() || !camel::refuse_to_move(sim, i)
    }

    fn travel(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        if !self.0.is_camel() {
            return false;
        }
        camel::travel(sim, i, input);
        true
    }

    fn replaces_actually_hurt(&self, sim: &mut Sim, i: usize, _src: &DamageSource, _damage: f32) -> bool {
        if self.0.is_camel() {
            camel::stand_up_instantly(sim, i);
        }
        false
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        if self.0.is_camel() {
            ext_mut(sim, i).tamed = true;
            if let Some(n) = sim.mob_mut(i).nav.as_mut() {
                n.set_can_float(true);
                n.set_can_walk_over_fences(true);
            }
        }
        if self.0.is_llama() {
            let pm = sim.path_mob(i);
            if let Some(n) = sim.mob_mut(i).nav.as_mut() {
                n.set_required_path_length(&pm, 40.0);
            }
        }
    }

    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if self.0.is_camel() {
            // A camel's attributes are not random.
            camel::reset_to_full_stand(sim, i);
            sim.default_group(Some(0.2));
            sim.mob_finalize_spawn(i, reason);
            return;
        }
        match self.0 {
            EquineType::Horse => {
                let variant = match sim.group_data().map(|g| g.kind) {
                    Some(GroupKind::Horse(v)) => v,
                    _ => {
                        let v = sim.random.next_int(7);
                        sim.start_group(GroupData::new(GroupKind::Horse(v), Some(0.05)));
                        v
                    }
                };
                let markings = sim.random.next_int(5);
                ext_mut(sim, i).variant = variant & 0xFF | markings << 8 & 0xFF00;
            }
            EquineType::Llama | EquineType::TraderLlama => {
                if self.0 == EquineType::TraderLlama && reason == SpawnReason::Event {
                    sim.mob_set_age(i, 0);
                }
                let max = if sim.random.next_float() < 0.04 { 5 } else { 3 };
                let strength = 1 + sim.random.next_int(max);
                let variant = match sim.group_data().map(|g| g.kind) {
                    Some(GroupKind::Llama(v)) => v,
                    _ => {
                        let v = sim.random.next_int(4);
                        sim.start_group(GroupData::new(GroupKind::Llama(v), Some(0.05)));
                        v
                    }
                };
                let e = ext_mut(sim, i);
                e.strength = strength.clamp(1, 5);
                e.variant = variant;
            }
            EquineType::ZombieHorse if reason == SpawnReason::Natural => {
                // The game creates the rider as `JOCKEY` but finalises it with the horse's reason.
                let at = sim.entities[i].pos;
                let opts = MobOptions { reason: Some(reason), ..Default::default() };
                if let Some(z) = sim.summon_mob("minecraft:zombie", at, &opts).and_then(|u| sim.index_of(u)) {
                    let y = sim.living(i).y_rot;
                    let l = sim.living_mut(z);
                    l.y_rot = y;
                    l.y_rot_o = y;
                    l.x_rot = 0.0;
                    l.x_rot_o = 0.0;
                    let spear = sim.stack_of("minecraft:iron_spear");
                    sim.living_mut(z).equipment[Slot::MainHand as usize] = Some(spear);
                    sim.entity_start_riding(z, i, false);
                }
            }
            _ => {}
        }
        sim.default_group(Some(0.2));
        randomize_attributes(sim, i, self.0);
        sim.mob_finalize_spawn(i, reason);
        let p = sim.entities[i].block_pos();
        sim.chance(p, "a spawned horse's health, speed and jump strength are drawn by chance");
    }

    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        400
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        if sim.entities[i].random.next_int(200) == 0 {
            ext_mut(sim, i).tail_counter = 1;
        }
    }

    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        if sim.is_alive(i) {
            if sim.entities[i].random.next_int(900) == 0 && sim.living(i).death_time == 0 {
                sim.living_heal(i, 1.0);
            }
            if self.0.can_eat_grass() {
                if !ext(sim, i).eating
                    && sim.entities[i].passengers.is_empty()
                    && sim.entities[i].random.next_int(300) == 0
                {
                    let below = sim.entities[i].block_pos().below();
                    if sim.id_is(sim.get(below), "minecraft:grass_block") {
                        set_eating(sim, i, true);
                    }
                }
                let e = ext_mut(sim, i);
                if e.eating {
                    e.eating_counter += 1;
                    if e.eating_counter > 50 {
                        e.eating_counter = 0;
                        e.eating = false;
                    }
                }
            }
            if !self.0.is_llama() || (!sim.llama_in_caravan(i) && sim.mob(i).is_baby()) {
                follow_mommy(sim, i);
            }
        }
        match self.0 {
            EquineType::SkeletonHorse => {
                let persistent = sim.mob(i).persistent;
                let e = ext_mut(sim, i);
                if !persistent && e.trap {
                    let t = e.trap_time;
                    e.trap_time += 1;
                    if t >= TRAP_MAX_LIFE {
                        sim.remove_entity(i);
                    }
                }
            }
            EquineType::TraderLlama => trader_llama_maybe_despawn(sim, i),
            _ => {}
        }
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        if self.0.is_camel() {
            camel::server_ai_step(sim, i);
            return;
        }
        if ext(sim, i).trap_goal_stale {
            ext_mut(sim, i).trap_goal_stale = false;
            if !ext(sim, i).trap {
                sim.remove_goals(i, Selector::Goals, |g| g.name() == "SkeletonTrapGoal");
            }
        }
    }

    fn tick_post(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        if e.mouth_counter > 0 {
            e.mouth_counter += 1;
            if e.mouth_counter > 30 {
                e.mouth_counter = 0;
                e.mouth_open = false;
            }
        }
        if e.stand_counter > 0 {
            e.stand_counter -= 1;
            if e.stand_counter <= 0 {
                e.standing = false;
                e.stand_counter = 0;
            }
        }
        if e.tail_counter > 0 {
            e.tail_counter += 1;
            if e.tail_counter > 8 {
                e.tail_counter = 0;
            }
        }
        if !e.standing {
            e.allow_stand_sliding = false;
        }
        if self.0.is_camel() {
            camel::tick(sim, i);
        }
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt && sim.entities[i].random.next_int(3) == 0 {
            stand_if_possible(sim, i, self.0);
        }
        hurt
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        match self.0 {
            EquineType::ZombieHorse => zombie_horse_food(sim, stack),
            EquineType::Llama | EquineType::TraderLlama => llama_food(sim, stack),
            EquineType::Camel => item_in_tag(sim, stack, "minecraft:camel_food"),
            EquineType::CamelHusk => item_in_tag(sim, stack, "minecraft:camel_husk_food"),
            _ => horse_food(sim, stack),
        }
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        matches!(self.0, EquineType::ZombieHorse | EquineType::CamelHusk)
    }

    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        if self.0 == EquineType::CamelHusk {
            return None;
        }
        self.offspring(sim, i, partner)
    }

    fn age_scale(&self) -> f32 {
        if self.0.is_camel() {
            camel::BABY_SCALE
        } else if self.0.is_chested() {
            0.5
        } else {
            0.7
        }
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        self.0.is_camel().then_some(camel::BABY_STANDING)
    }

    fn dims(&self, m: &crate::mob::MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        if !self.0.is_camel() {
            return base;
        }
        let sitting = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<HorseExt>()).is_some_and(|h| h.camel_pose_tick < 0);
        if !sitting {
            return base;
        }
        camel::dims_for(m.is_baby(), true, base)
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        if self.0.is_camel() { 30.0 } else { 75.0 }
    }

    fn can_be_a_baby(&self) -> bool {
        self.0 != EquineType::CamelHusk
    }

    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        !matches!(self.0, EquineType::CamelHusk | EquineType::ZombieHorse) && sim.mob(i).in_love <= 0
    }

    fn own_fall_damage(&self, sim: &mut Sim, i: usize, fall: f64, modifier: f32, src: &DamageSource) -> Option<bool> {
        let dmg = sim.calculate_fall_damage(i, fall, modifier);
        if dmg <= 0 {
            return Some(false);
        }
        if !self.0.is_llama() || fall >= 6.0 {
            sim.hurt_with(i, src, dmg as f32);
            sim.propagate_fall(i, fall, modifier, src);
        }
        Some(true)
    }

    /// As in the game, the check comes before the rider is added, so a third one fits on a camel.
    fn can_add_passenger(&self, sim: &Sim, i: usize, _passenger: usize) -> bool {
        if self.0.is_camel() { sim.entities[i].passengers.len() <= 2 } else { sim.entities[i].passengers.is_empty() }
    }

    fn charge_speed_modifier(&self, _sim: &Sim, _i: usize) -> f32 {
        match self.0 {
            EquineType::CamelHusk => 4.0,
            EquineType::ZombieHorse => 1.4,
            _ => 1.0,
        }
    }

    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        if partner == i || !is_equine(sim, partner) {
            return false;
        }
        let ok = match self.0 {
            EquineType::Horse | EquineType::Donkey => {
                matches!(equine_type(sim, partner), Some(EquineType::Horse | EquineType::Donkey))
            }
            EquineType::Llama | EquineType::TraderLlama => sim.entity_is_class(partner, "Llama"),
            // A camel husk is a `Camel` too, though it never mates itself.
            EquineType::Camel => equine_type(sim, partner).is_some_and(EquineType::is_camel),
            _ => false,
        };
        ok && can_parent(sim, i) && can_parent(sim, partner)
    }

    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, _power: f32) {
        if self.0.is_llama() {
            spit(sim, i, target);
        }
    }

    fn drop_equipment(&self, sim: &mut Sim, i: usize) {
        let inv: Vec<Stack> = ext(sim, i).inventory.iter().flatten().filter(|s| s.count > 0).cloned().collect();
        for st in inv {
            if !sim.ench_has(&st, "minecraft:prevent_equipment_drop") {
                sim.mob_spawn_at_location(i, st, 0.0);
            }
        }
        if self.0.is_chested() && ext(sim, i).chest {
            let chest = sim.stack_of("minecraft:chest");
            sim.mob_spawn_at_location(i, chest, 0.0);
            ext_mut(sim, i).chest = false;
        }
    }

    fn horse_is_tamed(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).tamed
    }

    fn horse_temper(&self, sim: &Sim, i: usize) -> (i32, i32) {
        (ext(sim, i).temper, self.0.max_temper())
    }

    fn horse_modify_temper(&self, sim: &mut Sim, i: usize, amount: i32) {
        modify_temper(sim, i, self.0, amount);
    }

    fn horse_tame_with_name(&self, sim: &mut Sim, i: usize, player: usize) {
        let uid = sim.entities[player].uid;
        sim.mob_mut(i).owner = Some(uid);
        ext_mut(sim, i).tamed = true;
    }

    fn horse_make_mad(&self, sim: &mut Sim, i: usize) {
        make_mad(sim, i, self.0);
    }

    fn horse_stand_if_possible(&self, sim: &mut Sim, i: usize) {
        stand_if_possible(sim, i, self.0);
    }

    fn horse_ambient_stand_interval(&self) -> i32 {
        400
    }

    /// As in `AbstractHorse.isImmobile`, a dead horse is immobile only while ridden and saddled.
    fn is_immobile(&self, sim: &Sim, i: usize) -> bool {
        let e = ext(sim, i);
        let dead = sim.living(i).dead_or_dying();
        if self.0.is_llama() {
            return dead || e.eating;
        }
        (dead && !sim.entities[i].passengers.is_empty() && has_valid_equippable(sim, i, self.0, Slot::Saddle))
            || e.eating
            || e.standing
    }

    fn horse_is_mob_controlled(&self, sim: &Sim, i: usize) -> bool {
        matches!(self.0, EquineType::ZombieHorse | EquineType::CamelHusk)
            && sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u)).is_some_and(|j| sim.is_mob(j))
    }

    fn controlling_player(&self, sim: &Sim, i: usize) -> Option<usize> {
        let p = sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u))?;
        (sim.is_player(p) && has_valid_equippable(sim, i, self.0, Slot::Saddle)).then_some(p)
    }

    /// In `LivingEntity.travelRidden` only the rider's client moves the horse.
    fn travel_ridden(&self, sim: &mut Sim, i: usize, player: usize) {
        let (y, x) = (sim.living(player).y_rot, sim.living(player).x_rot * 0.5);
        let l = sim.living_mut(i);
        l.y_rot = y % 360.0;
        l.x_rot = x % 360.0;
        l.y_rot_o = l.y_rot;
        l.y_body_rot = l.y_rot;
        l.y_head_rot = l.y_rot;
        sim.entities[i].vel = [0.0; 3];
        let p = sim.entities[i].block_pos();
        sim.note(p, "a horse a player rides in the saddle moves as the player's client steers it, which the simulator does not have");
    }
}

impl Sim {
    /// Returns whether the click was used.
    pub fn horse_interact(&mut self, horse: u64, player: u64) -> bool {
        let (Some(i), Some(p)) = (self.index_of(horse), self.index_of(player)) else { return false };
        if !self.is_player(p) || !is_equine(self, i) {
            return false;
        }
        [Slot::MainHand, Slot::OffHand].into_iter().any(|hand| self.interact_mob(horse, player, hand))
    }

    pub fn horse_tame(&mut self, horse: u64, player: u64) {
        let (Some(i), Some(p)) = (self.index_of(horse), self.index_of(player)) else { return };
        if is_equine(self, i) {
            let kind = self.mob_kind(i);
            kind.horse_tame_with_name(self, i, p);
        }
    }

    pub fn horse_set_skeleton_trap(&mut self, horse: u64, trap: bool) {
        let Some(i) = self.index_of(horse) else { return };
        if equine_type(self, i) == Some(EquineType::SkeletonHorse) {
            set_trap(self, i, trap, false);
        }
    }

    pub(crate) fn load_horse_trap(&mut self, i: usize, trap: bool) {
        set_trap(self, i, trap, false);
    }

    pub(crate) fn load_horse_chest(&mut self, i: usize, chest: bool, items: Vec<(usize, Stack)>) {
        let Some(t) = equine_type(self, i) else { return };
        ext_mut(self, i).chest = chest;
        create_inventory(self, i, t);
        for (k, st) in items {
            if chest && let Some(slot) = ext_mut(self, i).inventory.get_mut(k) {
                *slot = Some(st);
            }
        }
    }

    pub fn horse_state(&self, horse: u64) -> Option<&HorseExt> {
        let i = self.index_of(horse)?;
        if !self.is_mob(i) {
            return None;
        }
        self.mob_ext::<HorseExt>(i)
    }

    pub fn horse_state_mut(&mut self, horse: u64) -> Option<&mut HorseExt> {
        let i = self.index_of(horse)?;
        if !self.is_mob(i) {
            return None;
        }
        self.mob_ext_mut::<HorseExt>(i)
    }

    /// Whether it has a chest, and whether it is tamed.
    pub(crate) fn chested_horse(&self, i: usize) -> Option<(bool, bool)> {
        equine_type(self, i).filter(|t| t.is_chested())?;
        let e = ext(self, i);
        Some((e.chest, e.tamed))
    }

    pub fn horse_set_chest(&mut self, horse: u64, chest: bool) {
        let Some(i) = self.index_of(horse) else { return };
        let Some(t) = equine_type(self, i).filter(|t| t.is_chested()) else { return };
        ext_mut(self, i).chest = chest;
        create_inventory(self, i, t);
    }
}
