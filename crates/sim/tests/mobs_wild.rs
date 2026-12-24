//! Expected draws and outcomes follow the game's Java, not a recorded run.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::brain::{Memory, MemoryValue};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn items(&self) -> Vec<Stack> {
        let mut v = Vec::new();
        for e in self.sim.entities() {
            if let EntityKind::Item { stack, .. } = &e.kind
                && e.alive
            {
                v.push(stack.clone());
            }
        }
        v
    }

    fn held(&self, uid: u64, slot: Slot) -> Option<String> {
        self.sim.living_by_id(uid).unwrap().equipment[slot as usize].clone().map(|s| s.item)
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).unwrap().health
    }
}

fn stack(item: &str, count: u32) -> Stack {
    Stack { item: item.into(), count, max: 64, components: None }
}

fn sample(r: &mut LegacyRandom, min: i32, max: i32) -> i32 {
    r.next_int(max - min + 1) + min
}

/// The draws of `Mob.finalizeSpawn` itself.
fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

/// `Goat.finalizeSpawn`: `GoatAi.initMemories` comes before the scream and horn draws.
#[test]
fn a_spawned_goat_draws_its_cooldowns_scream_and_horns_from_the_level() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    let jump = sample(&mut r, 600, 1200);
    let ram = sample(&mut r, 600, 6000);
    let screaming = r.next_double() < 0.02;
    let (mut left, mut right) = (true, true);
    if r.next_float() < 0.1 {
        if r.next_bool() {
            left = false;
        } else {
            right = false;
        }
    }
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let b = t.sim.brain(t.idx(g));
    assert_eq!(b.get_int(Memory::LongJumpCooldownTicks), Some(jump));
    assert_eq!(b.get_int(Memory::RamCooldownTicks), Some(ram));
    assert_eq!(t.sim.goat_state(g), Some((screaming, left, right)));
    // `Goat.ageBoundaryReached` sets an adult's attack damage to 2.
    assert_eq!(t.sim.living_by_id(g).unwrap().attributes.value("minecraft:attack_damage"), 2.0);
}

/// `PrepareRamNearestTarget`, then `RamTarget`.
#[test]
fn a_goat_lines_up_and_rams_the_nearest_mob() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    let i = t.idx(g);
    let b = t.sim.brain_mut(i);
    b.erase(Memory::RamCooldownTicks);
    b.set(Memory::LongJumpCooldownTicks, MemoryValue::Int(100_000));
    let p = t.summon("pig", [6.5, 1.0, 0.5]);
    t.sim.mob_by_id_mut(p).unwrap().no_ai = true;
    let start = t.health(p);
    let mut rammed = false;
    for _ in 0..600 {
        t.sim.run(1);
        if t.health(p) < start {
            rammed = true;
            break;
        }
    }
    assert!(rammed, "the goat rammed the pig");
    assert_eq!(start - t.health(p), 2.0);
    // `RamTarget.finishRam`.
    let cooldown = t.sim.brain(t.idx(g)).get_int(Memory::RamCooldownTicks).expect("a cooldown");
    assert!((600..=6000).contains(&cooldown), "{cooldown}");
    assert!(!t.sim.brain(t.idx(g)).has_memory(Memory::RamTarget));
    let v = t.sim.entities()[t.idx(p)].vel;
    assert!(v[0].abs() + v[2].abs() > 0.3, "{v:?}");
}

/// `Goat.dropHorn`.
#[test]
fn a_goat_drops_its_two_horns_one_at_a_time() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    t.sim.set_goat_screaming(g, false);
    let (_, left, right) = t.sim.goat_state(g).unwrap();
    let horns = left as usize + right as usize;
    for n in 1..=horns {
        assert!(t.sim.goat_drop_horn(g));
        assert_eq!(t.items().len(), n);
    }
    assert!(!t.sim.goat_drop_horn(g));
    assert_eq!(t.sim.goat_state(g), Some((false, false, false)));
    let regular = ["ponder", "sing", "seek", "feel"];
    for horn in t.items() {
        assert_eq!(horn.item, "minecraft:goat_horn");
        let c = horn.components.expect("an instrument");
        assert!(regular.iter().any(|r| c.contains(&format!("minecraft:{r}_goat_horn"))), "{c}");
    }
}

#[test]
fn a_goat_fills_a_bucket_with_milk() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:bucket", 1)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(g, pl, Slot::MainHand));
    assert_eq!(t.held(pl, Slot::MainHand).as_deref(), Some("minecraft:milk_bucket"));
}

/// `Animal.mobInteract` and `Goat.mobInteract` each play the eating sound and draw its pitch.
#[test]
fn a_goat_fed_wheat_falls_in_love_and_draws_two_eating_pitches() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:wheat", 3)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    let mut r = t.sim.level_random();
    assert!(t.sim.interact_mob(g, pl, Slot::MainHand));
    r.next_float();
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].as_ref().unwrap().count, 2);
    assert!(t.sim.mob_by_id(g).unwrap().in_love > 0);
}

/// `Goat.calculateFallDamage`.
#[test]
fn a_goat_takes_ten_less_fall_damage() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 11.0, 0.5]);
    let p = t.summon("pig", [4.5, 11.0, 0.5]);
    t.sim.run(60);
    assert_eq!(t.health(g), 10.0);
    assert!(t.health(p) < 10.0);
}

impl T {
    fn of_type(&self, id: &str) -> Vec<u64> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter(|e| self.sim.living_by_id(e.uid).is_some_and(|l| l.type_id() == id))
            .map(|e| e.uid)
            .collect()
    }
}

/// `Frog.finalizeSpawn`: one variant fits the biome, so its draw is `nextInt(1)`.
#[test]
fn a_spawned_frog_draws_its_variant_and_first_long_jump_from_the_level() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    let f = t.summon("frog", [0.5, 1.0, 0.5]);
    r.next_int(1);
    let jump = sample(&mut r, 100, 140);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.sim.brain(t.idx(f)).get_int(Memory::LongJumpCooldownTicks), Some(jump));
    assert!(!t.sim.living_by_id(f).unwrap().is_baby());
}

/// `ShootTongue`, by way of `FrogAttackablesSensor`.
#[test]
fn a_frog_eats_a_small_slime_with_its_tongue() {
    let mut t = T::new();
    let f = t.summon("frog", [0.5, 1.0, 0.5]);
    let i = t.idx(f);
    t.sim.brain_mut(i).set(Memory::LongJumpCooldownTicks, MemoryValue::Int(100_000));
    let s = t.summon("slime", [4.5, 1.0, 0.5]);
    t.sim.cube_set_size_by_id(s, 1);
    t.sim.mob_by_id_mut(s).unwrap().no_ai = true;
    let mut eaten = false;
    for _ in 0..400 {
        t.sim.run(1);
        if !t.sim.entities().iter().any(|e| e.uid == s && e.alive) {
            eaten = true;
            break;
        }
    }
    assert!(eaten, "the frog ate the slime");
    assert!(t.of_type("minecraft:slime").is_empty());
}

/// `Frog.canEat` takes only cube mobs of size 1.
#[test]
fn a_frog_leaves_a_big_slime_alone() {
    let mut t = T::new();
    let f = t.summon("frog", [0.5, 1.0, 0.5]);
    let i = t.idx(f);
    t.sim.brain_mut(i).set(Memory::LongJumpCooldownTicks, MemoryValue::Int(100_000));
    let s = t.summon("slime", [4.5, 1.0, 0.5]);
    t.sim.cube_set_size_by_id(s, 2);
    t.sim.mob_by_id_mut(s).unwrap().no_ai = true;
    t.sim.run(200);
    assert!(t.sim.entities().iter().any(|e| e.uid == s && e.alive));
    assert!(!t.sim.brain(t.idx(f)).has_memory(Memory::AttackTarget));
}

/// `Frog.spawnChildFromBreeding`.
#[test]
fn breeding_frogs_make_one_pregnant_and_no_child() {
    let mut t = T::new();
    let a = t.summon("frog", [0.5, 1.0, 0.5]);
    let b = t.summon("frog", [1.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:slime_ball", 2)), ..Default::default() };
    let pl = t.sim.add_player([3.5, 1.0, 3.5], &opts);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert!(t.sim.interact_mob(b, pl, Slot::MainHand));
    let pregnant = |t: &T| [a, b].into_iter().filter(|&u| t.sim.brain(t.idx(u)).has_memory(Memory::IsPregnant)).count();
    for _ in 0..400 {
        t.sim.run(1);
        if pregnant(&t) > 0 {
            break;
        }
    }
    assert_eq!(pregnant(&t), 1);
    assert_eq!(t.of_type("minecraft:frog").len(), 2);
    assert!(t.of_type("minecraft:tadpole").is_empty());
    // 6000, less the tick a frog may have aged since breeding.
    for u in [a, b] {
        assert!((5999..=6000).contains(&t.sim.mob_by_id(u).unwrap().age));
    }
}

/// `TryLaySpawnOnFluidNearLand`.
#[test]
fn a_pregnant_frog_lays_frogspawn_on_water_by_land() {
    let mut t = T::new();
    for z in -16..=16 {
        t.put((3, 0, z), "water");
    }
    let f = t.summon("frog", [2.5, 1.0, 0.5]);
    let i = t.idx(f);
    let b = t.sim.brain_mut(i);
    b.set(Memory::LongJumpCooldownTicks, MemoryValue::Int(100_000));
    b.set(Memory::IsPregnant, MemoryValue::Unit);
    let spawn = |t: &T| (-16..=16).filter(|&z| t.sim.get(Pos::new(3, 1, z)) == t.s("frogspawn")).count();
    for _ in 0..1200 {
        t.sim.run(1);
        if spawn(&t) > 0 {
            break;
        }
    }
    assert_eq!(spawn(&t), 1);
    assert!(!t.sim.brain(t.idx(f)).has_memory(Memory::IsPregnant));
}

/// `FrogspawnBlock.hatchFrogspawn`.
#[test]
fn frogspawn_hatches_into_tadpoles() {
    let mut t = T::new();
    t.put((0, 0, 0), "water");
    t.put((0, 1, 0), "frogspawn");
    t.sim.schedule_tick(Pos::new(0, 1, 0), 1);
    t.sim.run(1);
    assert_eq!(t.sim.get(Pos::new(0, 1, 0)), t.s("air"));
    let tadpoles = t.of_type("minecraft:tadpole");
    assert!((2..=5).contains(&tadpoles.len()), "{}", tadpoles.len());
    for u in tadpoles {
        assert!(t.sim.mob_by_id(u).unwrap().persistent);
    }
}

/// `Tadpole.setAge` turns it into a frog at 24000.
#[test]
fn a_tadpole_grows_up_into_a_frog() {
    let mut t = T::new();
    t.put((0, 0, 0), "water");
    let p = t.summon("tadpole", [0.5, 0.1, 0.5]);
    t.sim.set_tadpole_age(p, 23_998);
    t.sim.run(1);
    assert_eq!(t.sim.tadpole_age(p), Some((23_999, false)));
    t.sim.run(1);
    assert!(t.of_type("minecraft:tadpole").is_empty());
    let frogs = t.of_type("minecraft:frog");
    assert_eq!(frogs.len(), 1);
    assert!(t.sim.mob_by_id(frogs[0]).unwrap().persistent);
}

/// `Tadpole.mobInteract`: each slime ball takes off a tenth of the time left.
#[test]
fn a_tadpole_is_fed_locked_and_scooped_up() {
    let mut t = T::new();
    t.put((0, 0, 0), "water");
    let p = t.summon("tadpole", [0.5, 0.1, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:slime_ball", 1)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
    // 24000 ticks are 1200 seconds: a tenth is 120 seconds, 2400 ticks.
    assert_eq!(t.sim.tadpole_age(p), Some((2400, false)));
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] =
        Some(stack("minecraft:golden_dandelion", 1));
    assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
    assert_eq!(t.sim.tadpole_age(p), Some((0, true)));
    t.sim.run(5);
    assert_eq!(t.sim.tadpole_age(p), Some((0, true)));
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] = Some(stack("minecraft:water_bucket", 1));
    assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
    let bucket = t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].clone().unwrap();
    assert_eq!(bucket.item, "minecraft:tadpole_bucket");
    assert!(bucket.components.unwrap().contains("AgeLocked:1b"));
    assert!(t.of_type("minecraft:tadpole").is_empty());
}

impl T {
    fn pool(&mut self, top: i32) {
        for x in -4..=4 {
            for z in -4..=4 {
                for y in 1..=top {
                    self.put((x, y, z), "water");
                }
            }
        }
    }
}

/// `Axolotl.finalizeSpawn`: two of the four common variants for the group, then one of them.
#[test]
fn a_spawned_axolotl_draws_its_group_variants_from_the_level() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    let v1 = r.next_int(4);
    let v2 = r.next_int(4);
    let v = if r.next_int(2) == 0 { v1 } else { v2 };
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let names = ["lucy", "wild", "gold", "cyan"];
    assert_eq!(t.sim.axolotl_state(a), Some((names[v as usize], false, false)));
}

/// `Axolotl.handleAirSupply`: at -20 the air returns to 0 and the axolotl takes 2 damage.
#[test]
fn an_axolotl_dries_out_on_land_and_breathes_in_water() {
    let mut t = T::new();
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    t.sim.mob_by_id_mut(a).unwrap().no_ai = false;
    t.sim.living_by_id_mut(a).unwrap().air = -18;
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(a).unwrap().air, -19);
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 14.0);
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(a).unwrap().air, 0);
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 12.0);
    let mut t = T::new();
    t.pool(2);
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(a).unwrap().air = 10;
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(a).unwrap().air, 6000);
}

/// `Axolotl.hurtServer`: `nextInt(3) == 0`, then `nextInt(3) < damage` or below half health.
#[test]
fn a_hurt_axolotl_in_water_plays_dead_as_drawn() {
    let mut t = T::new();
    t.pool(3);
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    let pig = t.summon("pig", [6.5, 1.0, 6.5]);
    let mut played = false;
    for _ in 0..200 {
        let mut r = t.sim.entity_random(a).unwrap();
        let health = t.sim.living_by_id(a).unwrap().health;
        let expect = r.next_int(3) == 0 && ((r.next_int(3) as f32) < 1.0 || health / 14.0 < 0.5);
        t.sim.damage_entity_by(a, "minecraft:mob_attack", 1.0, pig);
        let has = t.sim.brain(t.idx(a)).has_memory(Memory::PlayDeadTicks);
        assert_eq!(has, expect);
        if has {
            played = true;
            break;
        }
        t.sim.living_by_id_mut(a).unwrap().health = 14.0;
        t.sim.run(1);
    }
    assert!(played);
    t.sim.run(1);
    let (_, dead, _) = t.sim.axolotl_state(a).unwrap();
    assert!(dead, "it plays dead the tick after");
    assert_eq!(t.sim.brain(t.idx(a)).get_int(Memory::PlayDeadTicks), Some(199));
    // `PlayDead` waits for `HURT_BY_ENTITY`, which `HurtBySensor` sets every 20 ticks.
    let mut waited = 0;
    while t.sim.living_by_id(a).unwrap().effect("minecraft:regeneration").is_none() {
        assert!(waited < 21, "it plays dead within a sensor scan");
        t.sim.run(1);
        waited += 1;
    }
    assert!(t.sim.brain(t.idx(a)).has_memory(Memory::HurtByEntity));
    let e = t.sim.living_by_id(a).unwrap().effect("minecraft:regeneration").unwrap().clone();
    assert_eq!((e.duration, e.amplifier), (200, 0));
    assert_eq!(t.sim.axolotl_state(a).map(|s| s.1), Some(true));
}

/// `AxolotlAttackablesSensor`, `StartAttacking` and `MeleeAttack`.
#[test]
fn an_axolotl_hunts_a_cod_then_rests() {
    let mut t = T::new();
    t.pool(3);
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    let cod = t.summon("cod", [3.5, 2.0, 0.5]);
    t.sim.mob_by_id_mut(cod).unwrap().no_ai = true;
    let mut dead = false;
    for _ in 0..600 {
        t.sim.run(1);
        if !t.sim.entities().iter().any(|e| e.uid == cod && e.alive) {
            dead = true;
            break;
        }
    }
    assert!(dead, "the axolotl killed the cod");
    t.sim.run(2);
    let b = t.sim.brain(t.idx(a));
    assert!(b.has_memory(Memory::HasHuntingCooldown));
    assert!(!b.has_memory(Memory::AttackTarget));
}

/// `Bucketable.bucketMobPickup` and `Axolotl.saveToBucketTag`.
#[test]
fn an_axolotl_is_fed_from_a_fish_bucket_and_scooped_up() {
    let mut t = T::new();
    t.pool(2);
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    t.sim.set_axolotl_variant(a, "gold");
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:tropical_fish_bucket", 1)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert!(t.sim.mob_by_id(a).unwrap().in_love > 0);
    let held = t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].clone().unwrap();
    assert_eq!(held.item, "minecraft:water_bucket");
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    let bucket = t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].clone().unwrap();
    assert_eq!(bucket.item, "minecraft:axolotl_bucket");
    let c = bucket.components.unwrap();
    assert!(c.contains("gold") && c.contains("Age:0"), "{c}");
    assert!(t.sim.axolotl_state(a).is_none());
}

/// `AbstractThrownPotion.affectEntitiesAround` gives an axolotl 1800 air.
#[test]
fn splash_water_rehydrates_an_axolotl() {
    let mut t = T::new();
    let a = t.summon("axolotl", [0.5, 1.0, 0.5]);
    t.sim.mob_by_id_mut(a).unwrap().no_ai = true;
    t.sim.living_by_id_mut(a).unwrap().air = 100;
    let mut water = stack("minecraft:splash_potion", 1);
    water.components = Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}".into());
    t.sim.summon_projectile(water, [-0.5, 1.2, 0.5], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    // The axolotl ticks first, and with no AI it breathes like any living entity (+4).
    assert_eq!(t.sim.living_by_id(a).unwrap().air, 1904);
}

impl T {
    fn main_hand(&self, uid: u64) -> Option<Stack> {
        self.sim.living_by_id(uid).unwrap().equipment[Slot::MainHand as usize].clone()
    }

    fn item_entities(&self) -> Vec<(u64, [f64; 3], Stack)> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } => Some((e.uid, e.pos, stack.clone())),
                _ => None,
            })
            .collect()
    }
}

/// `Allay.mobInteract`.
#[test]
fn an_allay_takes_an_item_likes_the_player_and_gives_it_back() {
    let mut t = T::new();
    let a = t.summon("allay", [0.5, 2.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:diamond", 2)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert_eq!(t.main_hand(a).map(|s| (s.item, s.count)), Some(("minecraft:diamond".into(), 1)));
    assert_eq!(t.main_hand(pl).map(|s| s.count), Some(1));
    assert_eq!(t.sim.brain(t.idx(a)).get(Memory::LikedPlayer), Some(&MemoryValue::Entity(pl)));
    // `Allay.hurtServer`.
    assert!(!t.sim.damage_entity_by(a, "minecraft:player_attack", 2.0, pl));
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 20.0);
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] = None;
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert!(t.main_hand(a).is_none());
    assert_eq!(t.main_hand(pl).map(|s| s.item), Some("minecraft:diamond".into()));
    assert_eq!(t.sim.brain(t.idx(a)).get(Memory::LikedPlayer), None);
}

/// `GoToWantedItem`, `InventoryCarrier.pickUpItem` and `GoAndGiveItemsToTarget`.
#[test]
fn an_allay_gathers_a_matching_item_and_throws_it_to_its_player() {
    let mut t = T::new();
    let a = t.summon("allay", [0.5, 2.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:diamond", 1)), ..Default::default() };
    let pl = t.sim.add_player([-6.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    t.sim.summon_item([6.5, 1.0, 0.5], [0.0; 3], "minecraft:diamond", 1, 9000);
    let mut gathered = false;
    let mut thrown = false;
    for _ in 0..600 {
        t.sim.run(1);
        let (inv, _, _) = t.sim.allay_state(a).unwrap();
        if !inv.is_empty() {
            gathered = true;
        }
        if gathered && inv.is_empty() {
            thrown = true;
            break;
        }
    }
    assert!(gathered, "it took the diamond");
    assert!(thrown, "it threw the diamond");
    let items = t.item_entities();
    assert_eq!(items.len(), 1);
    assert_ne!(items[0].0, 9000, "a new item, thrown");
    assert!(t.sim.brain(t.idx(a)).has_memory(Memory::ItemPickupCooldownTicks));
}

/// `Allay.VibrationUser` listens within 16 blocks; the vibration travels a block a tick.
#[test]
fn an_allay_hears_and_likes_a_note_block() {
    let mut t = T::new();
    let a = t.summon("allay", [0.5, 2.0, 0.5]);
    t.put((6, 1, 0), "note_block");
    assert!(t.sim.use_block(Pos::new(6, 1, 0), Dir::North));
    let mut liked = None;
    for _ in 0..20 {
        t.sim.run(1);
        if let Some(MemoryValue::Pos(p)) = t.sim.brain(t.idx(a)).get(Memory::LikedNoteblockPosition) {
            liked = Some(*p);
            break;
        }
    }
    assert_eq!(liked, Some(Pos::new(6, 1, 0)));
    assert!(t.sim.brain(t.idx(a)).get_int(Memory::LikedNoteblockCooldownTicks).is_some_and(|c| c > 590));
}

/// `Allay.JukeboxListener` and `Allay.duplicateAllay`.
#[test]
fn a_dancing_allay_duplicates_for_an_amethyst_shard() {
    let mut t = T::new();
    let a = t.summon("allay", [0.5, 2.0, 0.5]);
    t.sim.mob_by_id_mut(a).unwrap().no_ai = false;
    t.put((3, 1, 0), "jukebox[has_record=false]");
    let disc = stack("minecraft:music_disc_cat", 1);
    assert!(t.sim.use_item_on(Pos::new(3, 1, 0), &disc, Dir::Up, [3.5, 2.0, 0.5], Dir::North));
    t.sim.run(2);
    assert_eq!(t.sim.allay_state(a).map(|s| s.1), Some(true), "it dances");
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:amethyst_shard", 3)), ..Default::default() };
    let pl = t.sim.add_player([-2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert_eq!(t.main_hand(pl).map(|s| s.count), Some(2));
    let allays: Vec<u64> = t
        .sim
        .entities()
        .iter()
        .filter(|e| e.alive && t.sim.living_by_id(e.uid).is_some_and(|l| l.type_id() == "minecraft:allay"))
        .map(|e| e.uid)
        .collect();
    assert_eq!(allays.len(), 2);
    for u in allays {
        assert_eq!(t.sim.allay_state(u).unwrap().2, 6000);
    }
    assert!(!t.sim.interact_mob(a, pl, Slot::MainHand) || t.main_hand(a).is_some());
}

/// `Allay.aiStep` heals 1 every ten ticks.
#[test]
fn an_allay_heals_every_half_second() {
    let mut t = T::new();
    let a = t.summon("allay", [0.5, 2.0, 0.5]);
    t.sim.damage_entity(a, "minecraft:generic", 5.0);
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 15.0);
    t.sim.run(20);
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 17.0);
}

/// `SnifferEggBlock.tick`: the hatch sound's pitch is drawn before the baby's yaw.
#[test]
fn a_sniffer_egg_cracks_then_hatches_a_baby() {
    let mut t = T::new();
    t.put((0, 1, 0), "sniffer_egg[hatch=1]");
    t.sim.schedule_tick(Pos::new(0, 1, 0), 1);
    t.sim.run(1);
    assert_eq!(t.sim.get(Pos::new(0, 1, 0)), t.s("sniffer_egg[hatch=2]"));
    assert!(t.of_type("minecraft:sniffer").is_empty());
    t.put((0, 1, 2), "sniffer_egg[hatch=2]");
    t.sim.schedule_tick(Pos::new(0, 1, 2), 1);
    let mut r = t.sim.level_random();
    t.sim.run(1);
    assert_eq!(t.sim.get(Pos::new(0, 1, 2)), t.s("air"));
    let s = t.of_type("minecraft:sniffer");
    assert_eq!(s.len(), 1);
    let m = t.sim.mob_by_id(s[0]).unwrap();
    assert!((-48000..=-47999).contains(&m.age), "{}", m.age);
    r.next_float();
    let yaw = r.next_float() * 360.0;
    let yaw = if yaw >= 180.0 { yaw - 360.0 } else { yaw };
    assert_eq!(t.sim.living_by_id(s[0]).unwrap().y_rot, yaw);
}

/// `Sniffer.spawnChildFromBreeding`.
#[test]
fn breeding_sniffers_drop_an_egg() {
    let mut t = T::new();
    let a = t.summon("sniffer", [0.5, 1.0, 0.5]);
    let b = t.summon("sniffer", [3.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:torchflower_seeds", 2)), ..Default::default() };
    let pl = t.sim.add_player([2.0, 1.0, 4.5], &opts);
    let mut r = t.sim.level_random();
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    // `Animal` and `Sniffer` each play the eating sound and draw its pitch.
    r.next_float();
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert!(t.sim.interact_mob(b, pl, Slot::MainHand));
    let eggs = |t: &T| t.items().iter().filter(|s| s.item == "minecraft:sniffer_egg").count();
    for _ in 0..600 {
        t.sim.run(1);
        if eggs(&t) > 0 {
            break;
        }
    }
    assert_eq!(eggs(&t), 1);
    assert_eq!(t.of_type("minecraft:sniffer").len(), 2);
    for u in [a, b] {
        assert!((5999..=6000).contains(&t.sim.mob_by_id(u).unwrap().age));
    }
}

/// `SnifferAi.Digging` and `SnifferAi.FinishedDigging`.
#[test]
fn a_sniffer_digs_up_a_seed_and_remembers_the_spot() {
    use rdk_sim::mob::brain::Activity;
    use rdk_sim::mob::kinds::SnifferState;
    let mut t = T::new();
    for x in -16..=16 {
        for z in -16..=16 {
            t.put((x, 0, z), "grass_block");
        }
    }
    let s = t.summon("sniffer", [0.5, 1.0, 0.5]);
    let i = t.idx(s);
    let b = t.sim.brain_mut(i);
    b.set(Memory::SnifferDigging, MemoryValue::Bool(true));
    b.set_active_activity_to_first_valid(&[Activity::Dig, Activity::Sniff, Activity::Idle]);
    let mut lowered = false;
    let mut seeds = 0;
    for _ in 0..260 {
        t.sim.run(1);
        let i = t.idx(s);
        if t.sim.sniffer_state(i).unwrap().0 == SnifferState::Digging {
            lowered |= (t.sim.entities()[i].size().1 - 1.35).abs() < 1e-6;
        }
        seeds = t
            .items()
            .iter()
            .filter(|st| st.item == "minecraft:torchflower_seeds" || st.item == "minecraft:pitcher_pod")
            .count();
        if !t.sim.sniffer_state(i).unwrap().1.is_empty() {
            break;
        }
    }
    let i = t.idx(s);
    assert!(lowered);
    assert_eq!(seeds, 1);
    assert_eq!(t.sim.sniffer_state(i).unwrap().1, vec![Pos::new(0, 0, 0)]);
    let b = t.sim.brain(i);
    assert!(b.has_memory(Memory::SniffCooldown));
    assert_eq!(b.get(Memory::SnifferHappy), Some(&MemoryValue::Bool(true)));
    assert!(!b.has_memory(Memory::SnifferDigging));
}

impl T {
    fn hand_player(&mut self, at: [f64; 3], item: Option<&str>, count: u32) -> u64 {
        let main_hand = item.map(|i| stack(i, count));
        self.sim.add_player(at, &PlayerOptions { main_hand, ..Default::default() })
    }

    fn hand_count(&self, player: u64) -> Option<u32> {
        self.sim.living_by_id(player).unwrap().equipment[0].as_ref().map(|s| s.count)
    }
}

/// `NautilusAi.initMemories` draws the hunting wait; a zombie nautilus draws its variant first.
#[test]
fn a_spawned_nautilus_draws_its_first_hunting_wait_from_the_level() {
    let mut t = T::new();
    t.pool(3);
    let mut r = t.sim.level_random();
    let n = t.summon("nautilus", [0.5, 1.0, 0.5]);
    let wait = sample(&mut r, 2400, 3600);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.sim.brain(t.idx(n)).get_int(Memory::AttackTargetCooldown), Some(wait));
    let mut r = t.sim.level_random();
    let z = t.summon("zombie_nautilus", [2.5, 1.0, 0.5]);
    r.next_int(1);
    let wait = sample(&mut r, 2400, 3600);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.sim.brain(t.idx(z)).get_int(Memory::AttackTargetCooldown), Some(wait));
    assert_eq!(t.sim.zombie_nautilus_is_warm(z), Some(false));
}

/// `AbstractNautilus.tryToTame`: `nextInt(3) == 0` tames; the eating sound draws its pitch after.
#[test]
fn a_wild_nautilus_is_tamed_by_pufferfish_one_time_in_three() {
    let mut t = T::new();
    t.pool(3);
    let n = t.summon("nautilus", [0.5, 1.0, 0.5]);
    let cod = t.hand_player([1.5, 1.0, 0.5], Some("minecraft:cod"), 4);
    assert!(!t.sim.interact_mob(n, cod, Slot::MainHand));
    assert_eq!(t.hand_count(cod), Some(4));
    let p = t.hand_player([1.5, 1.0, 1.5], Some("minecraft:pufferfish"), 40);
    let mut fed = 0;
    loop {
        let mut r = t.sim.entity_random(n).unwrap();
        let tames = r.next_int(3) == 0;
        r.next_float();
        r.next_float();
        assert!(t.sim.interact_mob(n, p, Slot::MainHand));
        fed += 1;
        assert_eq!(t.sim.entity_random(n).unwrap().next_long(), r.next_long());
        assert_eq!(t.hand_count(p), Some(40 - fed));
        assert_eq!(t.sim.mob_by_id(n).unwrap().owner == Some(p), tames);
        if tames {
            break;
        }
        assert!(fed < 39, "never tamed");
    }
    assert!(t.sim.mob_by_id(n).unwrap().persistent);
}

/// `AbstractNautilus.applyEffects` and `AbstractNautilus.checkRestriction`.
#[test]
fn a_tame_nautilus_takes_a_saddle_and_its_rider_breathes() {
    let mut t = T::new();
    t.pool(3);
    let n = t.summon("nautilus", [0.5, 1.0, 0.5]);
    let p = t.hand_player([1.5, 1.0, 0.5], Some("minecraft:saddle"), 1);
    t.sim.mob_by_id_mut(n).unwrap().owner = Some(p);
    assert!(t.sim.interact_mob(n, p, Slot::MainHand));
    assert_eq!(t.held(n, Slot::Saddle).as_deref(), Some("minecraft:saddle"));
    assert_eq!(t.hand_count(p), None);
    t.sim.run(1);
    let m = t.sim.mob_by_id(n).unwrap();
    assert_eq!(m.home_radius, 16, "a saddled one stays within 16 blocks");
    assert!(t.sim.interact_mob(n, p, Slot::MainHand));
    assert_eq!(t.sim.vehicle_of(p), Some(n));
    t.sim.run(1);
    let e = t.sim.living_by_id(p).unwrap().effect("minecraft:breath_of_the_nautilus").cloned();
    assert!(e.is_some_and(|e| e.duration > 50 && e.amplifier == 0));
}

/// `Nautilus.handleAirSupply`. It is night for the zombie nautilus, which would burn by day.
#[test]
fn a_nautilus_dries_out_on_land() {
    let mut t = T::new();
    let n = t.summon("nautilus", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(n).unwrap().air = -18;
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(n).unwrap().air, -19);
    assert_eq!(t.health(n), 15.0);
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(n).unwrap().air, 0);
    assert_eq!(t.health(n), 13.0);
    t.sim.set_clock(18000);
    let z = t.summon("zombie_nautilus", [4.5, 1.0, 0.5]);
    t.sim.run(40);
    assert_eq!(t.health(z), 15.0);
}

/// `AbstractNautilus.hurtServer`, `NautilusAi.setAngerTarget` and `ChargeAttack`.
#[test]
fn a_hurt_nautilus_charges_its_attacker_in_the_water() {
    let mut t = T::new();
    t.pool(4);
    let n = t.summon("nautilus", [0.5, 2.0, 0.5]);
    let cod = t.summon("cod", [3.5, 2.0, 0.5]);
    t.sim.mob_by_id_mut(cod).unwrap().no_ai = true;
    t.sim.run(1);
    assert!(t.sim.damage_entity_by(n, "minecraft:mob_attack", 1.0, cod));
    let b = t.sim.brain(t.idx(n));
    assert_eq!(b.get_entity(Memory::AngryAt), Some(cod));
    let mut hit = false;
    for _ in 0..200 {
        t.sim.run(1);
        if !t.sim.entities().iter().any(|e| e.uid == cod && e.alive) || t.health(cod) < 3.0 {
            hit = true;
            break;
        }
    }
    assert!(hit, "the nautilus charged the cod");
    let b = t.sim.brain(t.idx(n));
    assert!(b.has_memory(Memory::ChargeCooldownTicks));
}

/// `ZombieNautilus.sunProtectionSlot` is the body slot.
#[test]
fn a_zombie_nautilus_burns_in_daylight_unless_armored() {
    let mut t = T::new();
    t.sim.set_clock(6000);
    let bare = t.summon("zombie_nautilus", [0.5, 1.0, 0.5]);
    let opts = MobOptions {
        living: LivingOptions {
            equipment: vec![(Slot::Body, stack("minecraft:iron_nautilus_armor", 1))],
            ..Default::default()
        },
        ..Default::default()
    };
    let armored = t.sim.summon_mob("zombie_nautilus", [6.5, 1.0, 0.5], &opts).unwrap();
    let mut burned = false;
    for _ in 0..300 {
        t.sim.run(1);
        burned |= t.sim.entity_fire(bare) > 0;
        assert_eq!(t.sim.entity_fire(armored), 0);
    }
    assert!(burned);
    assert!(!t.sim.mob_by_id(bare).unwrap().is_baby());
}

/// `Allay.wantsToPickUp`, `InventoryCarrier.pickUpItem` and `Allay.dropEquipment`.
#[test]
fn an_allay_fills_its_one_slot_and_gives_it_up() {
    for dies in [false, true] {
        let mut t = T::new();
        let opts = MobOptions { no_ai: true, ..MobOptions::default() };
        let a = t.sim.summon_mob("allay", [0.5, 1.0, 0.5], &opts).unwrap();
        let opts = PlayerOptions { main_hand: Some(stack("minecraft:diamond", 1)), ..Default::default() };
        let pl = t.sim.add_player([-6.5, 1.0, 0.5], &opts);
        assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
        for (item, count, uid) in [("diamond", 40, 9000), ("emerald", 5, 9001), ("diamond", 40, 9002)] {
            t.sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], &format!("minecraft:{item}"), count, uid);
            t.sim.run(12);
        }
        let ground = |t: &T| {
            let mut v: Vec<(String, u32)> = Vec::new();
            for e in t.sim.entities().iter().filter(|e| e.alive) {
                if let EntityKind::Item { stack, .. } = &e.kind {
                    v.push((stack.item.trim_start_matches("minecraft:").to_string(), stack.count));
                }
            }
            v.sort();
            v
        };
        let some = |items: &[(&str, u32)]| items.iter().map(|&(s, n)| (s.to_string(), n)).collect::<Vec<_>>();
        let kept = t.sim.allay_state(a).unwrap().0;
        assert_eq!(kept.iter().map(|s| (s.item.as_str(), s.count)).collect::<Vec<_>>(), [("minecraft:diamond", 64)]);
        assert_eq!(ground(&t), some(&[("diamond", 16), ("emerald", 5)]));
        if dies {
            assert!(t.sim.damage_entity(a, "minecraft:magic", 100.0));
            assert_eq!(ground(&t), some(&[("diamond", 1), ("diamond", 16), ("diamond", 64), ("emerald", 5)]));
        } else {
            assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
            assert!(t.sim.allay_state(a).unwrap().0.is_empty());
            assert_eq!(ground(&t), some(&[("diamond", 16), ("diamond", 64), ("emerald", 5)]));
        }
    }
}
