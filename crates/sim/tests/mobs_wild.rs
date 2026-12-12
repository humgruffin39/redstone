//! Wild animals with brains: goats. Expected draws and outcomes are worked out from the game's
//! Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::brain::{Memory, MemoryValue};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, Slot};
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
    /// A sim with no random ticks and a stone floor from -16 to 16 at y 0.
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

/// `UniformInt.sample`.
fn sample(r: &mut LegacyRandom, min: i32, max: i32) -> i32 {
    r.next_int(max - min + 1) + min
}

/// `Mob.finalizeSpawn`'s own draws on the level's generator.
fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

// --- goat --------------------------------------------------------------------------------------

/// `Goat.finalizeSpawn` on the level's generator: `GoatAi.initMemories` (the long jump, then
/// the ram), the screaming check, the one-horn check (and which horn), then `Mob`'s.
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
    // `ageBoundaryReached`: an adult rams for 2.
    assert_eq!(t.sim.living_by_id(g).unwrap().attributes.value("minecraft:attack_damage"), 2.0);
}

/// `RamTarget` after `PrepareRamNearestTarget`: with no ram cooldown left, a goat walks to a
/// spot four or more blocks in line with the nearest living thing, waits a second, charges,
/// and hurts it for its attack damage (`mobAttackNoAggro`), then cools down.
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
    // `finishRam`: the next ram is 600 to 6000 ticks away.
    let cooldown = t.sim.brain(t.idx(g)).get_int(Memory::RamCooldownTicks).expect("a cooldown");
    assert!((600..=6000).contains(&cooldown), "{cooldown}");
    assert!(!t.sim.brain(t.idx(g)).has_memory(Memory::RamTarget));
    // The pig is thrown away from where the goat came from.
    let v = t.sim.entities()[t.idx(p)].vel;
    assert!(v[0].abs() + v[2].abs() > 0.3, "{v:?}");
}

/// `Goat.dropHorn`: an adult drops one horn (a goat horn of a regular goat's instrument) and
/// then the other; with none left it drops nothing.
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

/// `Goat.mobInteract`: a bucket on an adult becomes a milk bucket.
#[test]
fn a_goat_fills_a_bucket_with_milk() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:bucket", 1)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(g, pl, Slot::MainHand));
    assert_eq!(t.held(pl, Slot::MainHand).as_deref(), Some("minecraft:milk_bucket"));
}

/// `Goat.mobInteract` then `Animal.mobInteract`: wheat puts it in love, with the eating sound
/// played twice (`Animal`'s call and the goat's own), each pitch from the level's generator.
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

/// `Goat.calculateFallDamage`: ten less than other mobs take, so a fall of ten blocks is free.
#[test]
fn a_goat_takes_ten_less_fall_damage() {
    let mut t = T::new();
    let g = t.summon("goat", [0.5, 11.0, 0.5]);
    let p = t.summon("pig", [4.5, 11.0, 0.5]);
    // (A mob with no AI would hang in the air.)
    t.sim.run(60);
    assert_eq!(t.health(g), 10.0);
    assert!(t.health(p) < 10.0);
}
