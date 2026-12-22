//! Horses, donkeys, mules, skeleton and zombie horses, llamas and trader llamas. Expected draws
//! and values are worked out from the game's Java (named in each test), not recorded from a
//! running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::kinds::{HorseExt, create_offspring_attribute};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, SpawnReason};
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
    /// A sim with no random ticks and a stone floor with grass on top from -16 to 16 at y 0.
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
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

    fn summon_with(&mut self, id: &str, at: [f64; 3], reason: Option<SpawnReason>) -> u64 {
        let opts = MobOptions { reason, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn state(&self, uid: u64) -> &HorseExt {
        self.sim.horse_state(uid).expect("an equine")
    }

    fn base(&self, uid: u64, attr: &str) -> f64 {
        self.sim.living_by_id(uid).unwrap().attributes.base(attr)
    }

    fn player(&mut self, at: [f64; 3], item: Option<&str>, count: u32) -> u64 {
        let main_hand = item.map(|i| stack(i, count));
        self.sim.add_player(at, &PlayerOptions { main_hand, ..Default::default() })
    }

    fn held(&self, player: u64) -> Option<u32> {
        self.sim.living_by_id(player).unwrap().equipment[0].as_ref().map(|s| s.count)
    }

    /// A tamed adult with its health full.
    fn tamed(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let h = self.summon_with(id, at, None);
        self.sim.horse_state_mut(h).unwrap().tamed = true;
        h
    }

    fn count_of(&self, id: &str) -> usize {
        self.sim.entities().iter().filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == id)).count()
    }

    fn items(&self) -> Vec<String> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive => Some(stack.item.clone()),
                _ => None,
            })
            .collect()
    }
}

fn stack(item: &str, count: u32) -> Stack {
    Stack { item: item.into(), count, max: 64, components: None }
}

/// `AbstractHorse.generateSpeed`, `generateJumpStrength`.
fn speed(a: f64, b: f64, c: f64) -> f64 {
    (0.45f32 as f64 + a * 0.3 + b * 0.3 + c * 0.3) * 0.25
}

fn jump(a: f64, b: f64, c: f64) -> f64 {
    0.4f32 as f64 + a * 0.2 + b * 0.2 + c * 0.2
}

/// `Mob.finalizeSpawn`: `triangle(0, 0.11485)` for the follow range, `nextFloat()` for the hand.
fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

/// `Horse.finalizeSpawn` draws the variant (`nextInt(7)`) and markings (`nextInt(5)`) from the
/// level's generator, then `randomizeAttributes`: health `15 + nextInt(8) + nextInt(9)`, speed
/// from three `nextDouble`s, jump strength from three more; then `Mob.finalizeSpawn`.
#[test]
fn summoning_a_horse_draws_its_looks_and_attributes() {
    let mut t = T::new();
    t.sim.seed_level_random(42);
    let mut r = LegacyRandom::new(42);
    let h = t.summon("horse", [0.5, 1.0, 0.5]);
    let variant = r.next_int(7);
    let markings = r.next_int(5);
    let health = 15.0f32 + r.next_int(8) as f32 + r.next_int(9) as f32;
    let (a, b, c) = (r.next_double(), r.next_double(), r.next_double());
    let (d, e, f) = (r.next_double(), r.next_double(), r.next_double());
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.state(h).variant, variant | markings << 8);
    assert_eq!(t.base(h, "minecraft:max_health"), health as f64);
    assert_eq!(t.base(h, "minecraft:movement_speed"), speed(a, b, c));
    assert_eq!(t.base(h, "minecraft:jump_strength"), jump(d, e, f));
    // The health follows the lower maximum at the end of the first tick.
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(h).unwrap().health, health);
}

/// `AbstractChestedHorse.randomizeAttributes` draws only the health.
#[test]
fn summoning_a_donkey_or_mule_draws_its_health() {
    for id in ["donkey", "mule"] {
        let mut t = T::new();
        t.sim.seed_level_random(7);
        let mut r = LegacyRandom::new(7);
        let h = t.summon(id, [0.5, 1.0, 0.5]);
        let health = 15.0f32 + r.next_int(8) as f32 + r.next_int(9) as f32;
        mob_finalize(&mut r);
        assert_eq!(t.sim.level_random().next_long(), r.next_long(), "{id}");
        assert_eq!(t.base(h, "minecraft:max_health"), health as f64);
        assert_eq!(t.base(h, "minecraft:movement_speed"), 0.17499999701976776, "{id} keeps its base speed");
    }
}

/// `SkeletonHorse.randomizeAttributes` draws the jump strength; `ZombieHorse`'s its own jump
/// strength (`0.5 + 3 × nextDouble / 15`) and speed (`(9 + 3 × nextDouble) / 42.16F`).
#[test]
fn summoning_undead_horses_draws_their_attributes() {
    let mut t = T::new();
    t.sim.seed_level_random(3);
    let mut r = LegacyRandom::new(3);
    let s = t.summon("skeleton_horse", [0.5, 1.0, 0.5]);
    let (a, b, c) = (r.next_double(), r.next_double(), r.next_double());
    mob_finalize(&mut r);
    assert_eq!(t.base(s, "minecraft:jump_strength"), jump(a, b, c));
    let z = t.summon("zombie_horse", [4.5, 1.0, 0.5]);
    let k = 0.06666666666666667;
    let (a, b, c) = (r.next_double(), r.next_double(), r.next_double());
    let (d, e, f) = (r.next_double(), r.next_double(), r.next_double());
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(t.base(z, "minecraft:jump_strength"), 0.5 + a * k + b * k + c * k);
    assert_eq!(t.base(z, "minecraft:movement_speed"), (9.0 + d + e + f) / 42.16f32 as f64);
    assert!(t.sim.passengers_of(z).is_empty(), "only a natural spawn brings a rider");
}

/// `ZombieHorse.finalizeSpawn` for `NATURAL`: a zombie holding an iron spear rides it.
#[test]
fn a_natural_zombie_horse_brings_a_rider() {
    let mut t = T::new();
    let z = t.summon_with("zombie_horse", [0.5, 1.0, 0.5], Some(SpawnReason::Natural));
    let riders = t.sim.passengers_of(z);
    assert_eq!(riders.len(), 1);
    let rider = t.sim.living_by_id(riders[0]).unwrap();
    assert_eq!(rider.id, "minecraft:zombie");
    assert_eq!(rider.equipment[0].as_ref().unwrap().item, "minecraft:iron_spear");
}

/// `Llama.finalizeSpawn`: `nextFloat() < 0.04F` picks a strength range of 5 or 3, then
/// `1 + nextInt(range)`, then the variant `nextInt(4)`, then the chested health and `Mob`'s.
/// `TraderLlama` makes an `EVENT` spawn an adult first.
#[test]
fn summoning_a_llama_draws_strength_and_variant() {
    for id in ["llama", "trader_llama"] {
        let mut t = T::new();
        t.sim.seed_level_random(11);
        let mut r = LegacyRandom::new(11);
        let opts = MobOptions { reason: Some(SpawnReason::Event), age: Some(-24000), ..Default::default() };
        let l = t.sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).unwrap();
        let max = if r.next_float() < 0.04 { 5 } else { 3 };
        let strength = 1 + r.next_int(max);
        let variant = r.next_int(4);
        let health = 15.0f32 + r.next_int(8) as f32 + r.next_int(9) as f32;
        mob_finalize(&mut r);
        assert_eq!(t.sim.level_random().next_long(), r.next_long(), "{id}");
        assert_eq!(t.state(l).strength, strength);
        assert_eq!(t.state(l).variant, variant);
        assert_eq!(t.base(l, "minecraft:max_health"), health as f64);
        let baby = t.sim.mob_by_id(l).unwrap().is_baby();
        assert_eq!(baby, id == "llama", "only the trader llama grows up for an event");
    }
}

/// `AbstractHorse.createOffspringAttribute`: the parents' average plus their spread and 30% of
/// the range, times three `nextDouble`s averaged less a half; reflected back into the range.
#[test]
fn offspring_attributes_are_drawn_between_the_parents() {
    let mut r = LegacyRandom::new(5);
    let mut q = LegacyRandom::new(5);
    let v = create_offspring_attribute(20.0, 24.0, 15.0, 30.0, &mut r);
    let quality = (q.next_double() + q.next_double() + q.next_double()) / 3.0 - 0.5;
    assert_eq!(v, 22.0 + (4.0 + 0.15 * 15.0 * 2.0) * quality);
    // Out of range, the excess is reflected: parents at the top give at most the top.
    let mut r = LegacyRandom::new(9);
    for _ in 0..50 {
        let v = create_offspring_attribute(30.0, 30.0, 15.0, 30.0, &mut r);
        assert!((15.0..=30.0).contains(&v), "{v}");
    }
}

/// `Horse.getBreedOffspring` with a horse: `nextInt(9)` picks whose variant (else a random one,
/// `nextInt(7)`), `nextInt(5)` whose markings (else `nextInt(5)`), then the three attributes in
/// the order health, jump strength, speed, each from three `nextDouble`s of this parent.
#[test]
fn a_foal_takes_its_parents_looks_and_attributes() {
    let mut t = T::new();
    let a = t.tamed("horse", [0.5, 1.0, 0.5]);
    let b = t.tamed("horse", [2.5, 1.0, 0.5]);
    t.sim.horse_state_mut(a).unwrap().variant = 2 | 1 << 8;
    t.sim.horse_state_mut(b).unwrap().variant = 4 | 3 << 8;
    let (i, j) = (t.sim.entity_index(a).unwrap(), t.sim.entity_index(b).unwrap());
    let mut r = t.sim.entity_random(a).unwrap();
    let kind = t.sim.mob_kind(i);
    let c = kind.breed_offspring(&mut t.sim, i, j).unwrap();
    let skin = r.next_int(9);
    let variant = if skin < 4 {
        2
    } else if skin < 8 {
        4
    } else {
        r.next_int(7)
    };
    let mark = r.next_int(5);
    let markings = if mark < 2 {
        1
    } else if mark < 4 {
        3
    } else {
        r.next_int(5)
    };
    let child = t.sim.entities()[c].uid;
    assert_eq!(t.state(child).variant, variant | markings << 8);
    let base = |t: &T, u: u64, attr: &str| t.base(u, attr);
    let ranges = [
        ("minecraft:max_health", 15.0, 30.0),
        ("minecraft:jump_strength", 0.4000000059604645, 1.0),
        ("minecraft:movement_speed", 0.11249999701976776, 0.3375000059604645),
    ];
    for (attr, min, max) in ranges {
        let want = create_offspring_attribute(base(&t, a, attr), base(&t, b, attr), min, max, &mut r);
        assert_eq!(base(&t, child, attr), want, "{attr}");
    }
    assert_eq!(t.sim.entity_random(a).unwrap().next_long(), r.next_long());
}

/// `canMate`: a horse with a donkey (both tamed, grown, in love and at full health) makes a
/// mule; a mule mates with nothing (`AbstractHorse.canMate`).
#[test]
fn horses_and_donkeys_breed_mules() {
    let mut t = T::new();
    let h = t.tamed("horse", [0.5, 1.0, 0.5]);
    let d = t.tamed("donkey", [2.5, 1.0, 0.5]);
    let m = t.tamed("mule", [-2.5, 1.0, 0.5]);
    t.sim.run(1);
    let (i, j, k) = (t.sim.entity_index(h).unwrap(), t.sim.entity_index(d).unwrap(), t.sim.entity_index(m).unwrap());
    assert!(!t.sim.animal_can_mate(i, j), "not in love");
    for x in [i, j, k] {
        t.sim.animal_set_in_love(x, None);
    }
    assert!(t.sim.animal_can_mate(i, j));
    assert!(t.sim.animal_can_mate(j, i));
    assert!(!t.sim.animal_can_mate(k, i));
    assert!(!t.sim.animal_can_mate(i, k));
    for _ in 0..200 {
        t.sim.run(1);
        if t.count_of("minecraft:mule") == 2 {
            break;
        }
    }
    assert_eq!(t.count_of("minecraft:mule"), 2, "the horse and donkey had a mule");
}

/// `Horse.mobInteract`: wheat is food (`fedFood`, `handleEating`: +3 temper on an untamed horse,
/// the eating sound's pitch from two `nextFloat`s), used up from the hand; anything else makes
/// an untamed horse rear and make its angry sound (`makeMad`: `getVoicePitch`).
#[test]
fn feeding_and_angering_an_untamed_horse() {
    let mut t = T::new();
    let h = t.summon_with("horse", [0.5, 1.0, 0.5], None);
    t.sim.run(1);
    let p = t.player([1.5, 1.0, 0.5], Some("minecraft:wheat"), 3);
    let mut r = t.sim.entity_random(h).unwrap();
    assert!(t.sim.horse_interact(h, p));
    r.next_float();
    r.next_float();
    assert_eq!(t.state(h).temper, 3);
    assert!(t.state(h).mouth_open);
    assert_eq!(t.held(p), Some(2));
    assert_eq!(t.sim.entity_random(h).unwrap().next_long(), r.clone().next_long());

    let q = t.player([1.5, 1.0, 1.5], Some("minecraft:stick"), 1);
    assert!(t.sim.horse_interact(h, q));
    r.next_float();
    r.next_float();
    assert!(t.state(h).standing);
    assert_eq!(t.sim.entity_random(h).unwrap().next_long(), r.next_long());
    // Rearing makes it immobile for 20 ticks.
    t.sim.run(25);
    assert!(!t.state(h).standing);
}

/// `RunAroundLikeCrazyGoal`: a player on an untamed horse is tamed in once `nextInt(maxTemper)`
/// falls under the temper; at full temper always.
#[test]
fn riding_an_untamed_horse_tames_it_at_full_temper() {
    let mut t = T::new();
    let h = t.summon_with("horse", [0.5, 1.0, 0.5], None);
    t.sim.horse_state_mut(h).unwrap().temper = 100;
    let p = t.player([1.5, 1.0, 0.5], None, 0);
    assert!(t.sim.horse_interact(h, p), "an empty hand gets on");
    assert_eq!(t.sim.vehicle_of(p), Some(h));
    for _ in 0..1000 {
        t.sim.run(1);
        if t.state(h).tamed {
            break;
        }
    }
    assert!(t.state(h).tamed);
    assert_eq!(t.sim.mob_by_id(h).unwrap().owner, Some(p));
    assert_eq!(t.sim.vehicle_of(p), Some(h), "a tamed horse keeps its rider");
}

/// At temper 0 the horse throws its rider off (`ejectPassengers`), gains 5 temper and rears.
#[test]
fn an_untamed_horse_throws_its_rider() {
    let mut t = T::new();
    let h = t.summon_with("horse", [0.5, 1.0, 0.5], None);
    let p = t.player([1.5, 1.0, 0.5], None, 0);
    assert!(t.sim.horse_interact(h, p));
    for _ in 0..1000 {
        t.sim.run(1);
        if t.sim.vehicle_of(p).is_none() {
            break;
        }
    }
    assert_eq!(t.sim.vehicle_of(p), None);
    assert_eq!(t.state(h).temper, 5);
    assert!(!t.state(h).tamed);
}

/// A saddle goes on a tamed horse (`Equippable.equipOnTarget`: one split off the stack, a
/// guaranteed drop, the equip sound's seed from `nextLong`); then a player gets on and steers
/// it: its AI stops and it stays where the absent client would move it, facing the rider's way.
#[test]
fn saddling_and_riding_a_tamed_horse() {
    let mut t = T::new();
    let h = t.tamed("horse", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    let p = t.player([1.5, 1.0, 0.5], Some("minecraft:saddle"), 1);
    let mut r = t.sim.entity_random(h).unwrap();
    assert!(t.sim.horse_interact(h, p));
    r.next_long();
    assert_eq!(t.sim.entity_random(h).unwrap().next_long(), r.next_long());
    let saddle = &t.sim.living_by_id(h).unwrap().equipment[7];
    assert_eq!(saddle.as_ref().unwrap().item, "minecraft:saddle");
    assert_eq!(t.held(p), None);
    assert!(t.sim.horse_interact(h, p), "an empty hand gets on");
    assert_eq!(t.sim.vehicle_of(p), Some(h));
    t.sim.living_by_id_mut(p).unwrap().y_rot = 90.0;
    let at = t.sim.entities().iter().find(|e| e.uid == h).unwrap().pos;
    t.sim.run(40);
    let e = t.sim.entities().iter().find(|e| e.uid == h).unwrap();
    assert_eq!([e.pos[0], e.pos[2]], [at[0], at[2]]);
    assert_eq!(t.sim.living_by_id(h).unwrap().y_rot, 90.0);
    // Killed, it drops its saddle (a preserved drop, after a `nextFloat`).
    assert!(t.sim.damage_entity(h, "generic_kill", 1000.0));
    assert!(t.items().contains(&"minecraft:saddle".to_string()), "{:?}", t.items());
}

/// An untamed donkey refuses a chest (it rears); a tamed one takes it (`equipChest`: two
/// `nextFloat`s for the sound) and gets 15 slots; a llama gets three per strength. On death the
/// chest and the inventory drop.
#[test]
fn chests_on_donkeys_and_llamas() {
    let mut t = T::new();
    let wild = t.summon_with("donkey", [-4.5, 1.0, 0.5], None);
    let d = t.tamed("donkey", [0.5, 1.0, 0.5]);
    let l = t.tamed("llama", [4.5, 1.0, 0.5]);
    t.sim.horse_state_mut(l).unwrap().strength = 3;
    t.sim.run(1);
    let p = t.player([1.5, 1.0, 0.5], Some("minecraft:chest"), 5);
    assert!(t.sim.horse_interact(wild, p));
    assert!(!t.state(wild).chest);
    assert!(t.state(wild).standing);
    let mut r = t.sim.entity_random(d).unwrap();
    assert!(t.sim.horse_interact(d, p));
    r.next_float();
    r.next_float();
    assert_eq!(t.sim.entity_random(d).unwrap().next_long(), r.next_long());
    assert!(t.state(d).chest);
    assert_eq!(t.state(d).inventory.len(), 15);
    assert!(t.sim.horse_interact(l, p));
    assert_eq!(t.state(l).inventory.len(), 9);
    assert_eq!(t.held(p), Some(3));
    t.sim.horse_state_mut(d).unwrap().inventory[4] = Some(stack("minecraft:diamond", 2));
    assert!(t.sim.damage_entity(d, "generic_kill", 1000.0));
    let items = t.items();
    assert!(items.contains(&"minecraft:chest".to_string()), "{items:?}");
    assert!(items.contains(&"minecraft:diamond".to_string()), "{items:?}");
}

/// Carpets go on llamas (`Equippable.llamaSwag`, the body slot) and horse armor on horses, not
/// the other way round.
#[test]
fn carpets_on_llamas_and_armor_on_horses() {
    let mut t = T::new();
    let l = t.tamed("llama", [4.5, 1.0, 0.5]);
    let h = t.tamed("horse", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    let p = t.player([2.5, 1.0, 0.5], Some("minecraft:red_carpet"), 2);
    assert!(t.sim.horse_interact(l, p));
    assert_eq!(t.sim.living_by_id(l).unwrap().equipment[6].as_ref().unwrap().item, "minecraft:red_carpet");
    // On a horse a carpet is not armor: the player gets on instead.
    assert!(t.sim.horse_interact(h, p));
    assert!(t.sim.living_by_id(h).unwrap().equipment[6].is_none());
    assert_eq!(t.sim.vehicle_of(p), Some(h));
    let q = t.player([0.5, 1.0, 2.5], Some("minecraft:iron_horse_armor"), 1);
    let h2 = t.tamed("horse", [0.5, 1.0, 4.5]);
    t.sim.run(1);
    assert!(t.sim.horse_interact(h2, q));
    assert_eq!(t.sim.living_by_id(h2).unwrap().equipment[6].as_ref().unwrap().item, "minecraft:iron_horse_armor");
}

/// `AbstractHorse.hurtServer`: a hurt that takes draws `nextInt(3)` after the hurt sound's
/// pitch, and rears on 0.
#[test]
fn a_hurt_horse_may_rear() {
    let mut reared = 0;
    for seed in 0..12 {
        let mut t = T::new();
        t.sim.seed(seed);
        let h = t.summon_with("horse", [0.5, 1.0, 0.5], None);
        t.sim.run(1);
        let mut r = t.sim.entity_random(h).unwrap();
        assert!(t.sim.damage_entity(h, "magic", 1.0));
        r.next_float();
        r.next_float();
        let stands = r.next_int(3) == 0;
        assert_eq!(t.state(h).standing, stands);
        assert_eq!(t.sim.entity_random(h).unwrap().next_long(), r.next_long());
        reared += stands as i32;
    }
    assert!(reared > 0);
}

/// `AbstractHorse.aiStep`: on grass a horse now and then grazes (`nextInt(300)`), stands still
/// for 50 ticks, and gets up again; a llama never does (`canEatGrass`).
#[test]
fn horses_graze_and_llamas_do_not() {
    let mut t = T::new();
    let h = t.summon("horse", [0.5, 1.0, 0.5]);
    let l = t.summon("llama", [6.5, 1.0, 0.5]);
    let (mut grazed, mut ended) = (false, false);
    for _ in 0..3000 {
        t.sim.run(1);
        assert!(!t.state(l).eating);
        if t.state(h).eating {
            grazed = true;
        } else if grazed {
            ended = true;
        }
    }
    assert!(grazed && ended);
}

/// `Llama.spit`: a spit leaves just in front of the llama and flies toward its target, and
/// `didSpit` makes `LlamaHurtByTargetGoal` let go.
#[test]
fn a_llama_spits_at_its_target() {
    let mut t = T::new();
    let l = t.summon_with("llama", [0.5, 1.0, 0.5], None);
    let target = t.summon_with("cow", [8.5, 1.0, 0.5], None);
    t.sim.run(1);
    let (i, j) = (t.sim.entity_index(l).unwrap(), t.sim.entity_index(target).unwrap());
    let kind = t.sim.mob_kind(i);
    kind.perform_ranged_attack(&mut t.sim, i, j, 1.0);
    assert!(t.state(l).did_spit);
    let spit = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::LlamaSpit)).expect("a spit");
    assert!(spit.vel[0] > 1.0, "it flies toward the cow: {:?}", spit.vel);
}

/// A llama joins a caravan behind a leashed llama (`LlamaFollowCaravanGoal`).
#[test]
fn llamas_follow_a_leashed_llama() {
    let mut t = T::new();
    let lead = t.summon("llama", [0.5, 1.0, 0.5]);
    let follower = t.summon("llama", [5.5, 1.0, 0.5]);
    let p = t.player([0.5, 1.0, -2.5], None, 0);
    t.sim.mob_by_id_mut(lead).unwrap().leash_holder = Some(p);
    for _ in 0..40 {
        t.sim.run(1);
    }
    assert_eq!(t.sim.mob_by_id(follower).unwrap().caravan_head, Some(lead));
    assert_eq!(t.sim.mob_by_id(lead).unwrap().caravan_tail, Some(follower));
}

/// `TraderLlama.maybeDespawn`: untamed and unled, it counts its delay down and goes at 0; tamed
/// it stays.
#[test]
fn a_trader_llama_despawns_when_its_time_is_up() {
    let mut t = T::new();
    let a = t.summon("trader_llama", [0.5, 1.0, 0.5]);
    let b = t.summon("trader_llama", [4.5, 1.0, 0.5]);
    assert_eq!(t.state(a).despawn_delay, 47999);
    t.sim.horse_state_mut(a).unwrap().despawn_delay = 5;
    t.sim.horse_state_mut(b).unwrap().despawn_delay = 5;
    t.sim.horse_state_mut(b).unwrap().tamed = true;
    t.sim.run(4);
    assert!(t.sim.living_by_id(a).is_some());
    t.sim.run(1);
    assert!(t.sim.living_by_id(a).is_none());
    assert!(t.sim.living_by_id(b).is_some());
    assert_eq!(t.state(b).despawn_delay, 5);
}

/// `SkeletonTrapGoal`: a player within 10 blocks of a trap sets it off: visual lightning, the
/// trap horse tamed with a skeleton on it, and three more skeleton horses (finalized with
/// `TRIGGERED`, persistent, tamed) with skeletons, pushed off by `triangle(0, 1.1485)` twice each
/// from the trap horse's generator.
#[test]
fn a_skeleton_trap_springs_on_a_player() {
    let mut t = T::new();
    let h = t.summon("skeleton_horse", [0.5, 1.0, 0.5]);
    t.sim.horse_set_skeleton_trap(h, true);
    t.player([12.5, 1.0, 0.5], None, 0);
    t.sim.run(10);
    assert!(t.state(h).trap, "the player is too far");
    t.player([6.5, 1.0, 0.5], None, 0);
    for _ in 0..4 {
        t.sim.run(1);
        if !t.state(h).trap {
            break;
        }
    }
    assert!(!t.state(h).trap);
    assert!(t.state(h).tamed);
    assert_eq!(t.count_of("minecraft:skeleton_horse"), 4);
    assert_eq!(t.count_of("minecraft:skeleton"), 4);
    let bolts = t
        .sim
        .entities()
        .iter()
        .filter(|e| matches!(e.kind, EntityKind::LightningBolt { visual_only: true, .. }))
        .count();
    assert!(bolts <= 1);
    let rider = t.sim.passengers_of(h);
    assert_eq!(rider.len(), 1);
    assert_eq!(t.sim.living_by_id(rider[0]).unwrap().id, "minecraft:skeleton");
    let horses: Vec<u64> = t
        .sim
        .entities()
        .iter()
        .filter(|e| e.uid != h && matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:skeleton_horse"))
        .map(|e| e.uid)
        .collect();
    // Each rider is a full skeleton: `createSkeleton` gives it a helmet if it has none.
    for u in horses.iter().map(|&o| t.sim.passengers_of(o)[0]).chain([rider[0]]) {
        let l = t.sim.living_by_id(u).unwrap();
        let has = |s: rdk_sim::Slot| l.equipment[s as usize].as_ref().map(|s| s.item.clone());
        assert_eq!(has(rdk_sim::Slot::MainHand).as_deref(), Some("minecraft:bow"));
        assert!(has(rdk_sim::Slot::Head).is_some());
        assert!(t.sim.mob_by_id(u).unwrap().persistent);
    }
    for o in horses {
        assert!(t.state(o).tamed);
        assert!(t.sim.mob_by_id(o).unwrap().persistent);
        assert_eq!(t.sim.passengers_of(o).len(), 1);
    }
    // The goal is gone with the trap.
    assert!(!t.sim.mob_by_id(h).unwrap().goals.running().contains(&"SkeletonTrapGoal"));
}

/// An untamed trap horse that nobody comes near goes after `TRAP_MAX_LIFE` (18000) ticks.
#[test]
fn an_unsprung_skeleton_trap_goes_away() {
    let mut t = T::new();
    let h = t.summon("skeleton_horse", [0.5, 1.0, 0.5]);
    t.sim.horse_set_skeleton_trap(h, true);
    t.sim.horse_state_mut(h).unwrap().trap_time = 17990;
    t.sim.run(10);
    assert!(t.sim.living_by_id(h).is_some());
    t.sim.run(2);
    assert!(t.sim.living_by_id(h).is_none());
}

/// The skeleton horse ignores a player until tamed (`SkeletonHorse.mobInteract`), and the
/// undead horses grow up only with time (`canAgeUp`).
#[test]
fn skeleton_horses_ignore_untamed_clicks() {
    let mut t = T::new();
    let h = t.summon_with("skeleton_horse", [0.5, 1.0, 0.5], None);
    let p = t.player([1.5, 1.0, 0.5], None, 0);
    assert!(!t.sim.horse_interact(h, p));
    assert_eq!(t.sim.vehicle_of(p), None);
    t.sim.horse_state_mut(h).unwrap().tamed = true;
    assert!(t.sim.horse_interact(h, p));
    assert_eq!(t.sim.vehicle_of(p), Some(h));
}

// --- camels ------------------------------------------------------------------------------------

fn height(t: &T, uid: u64) -> f32 {
    let i = t.sim.entity_index(uid).unwrap();
    t.sim.entities()[i].size().1
}

/// `Camel.finalizeSpawn`: `CamelAi.initMemories` and `AbstractHorse.randomizeAttributes` draw
/// nothing, so only `Mob`'s draws come from the level. It starts as if it stood up long ago,
/// which at the start of the world is still mid-transition; a camel is always tamed.
#[test]
fn summoning_a_camel_draws_only_the_mob_finalize() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    let c = t.summon("camel", [0.5, 1.0, 0.5]);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert!(t.state(c).tamed);
    assert_eq!(height(&t, c), 2.375);
    t.sim.run(60);
    assert_eq!(t.sim.camel_pose(c), Some((false, false)));
}

/// `Camel.sitDown`: the sound's pitch is drawn, it is 1.43 lower, and for two seconds it is
/// sitting down; hurt, it stands up at once (`actuallyHurt`'s `standUpInstantly`).
#[test]
fn a_sitting_camel_is_lower_and_stands_up_when_hurt() {
    let mut t = T::new();
    let c = t.summon("camel", [0.5, 1.0, 0.5]);
    t.sim.run(60);
    let mut r = t.sim.entity_random(c).unwrap();
    t.sim.camel_set_sitting(c, true);
    r.next_float();
    r.next_float();
    assert_eq!(t.sim.entity_random(c).unwrap().next_long(), r.next_long());
    assert_eq!(t.sim.camel_pose(c), Some((true, true)));
    assert!((height(&t, c) - (2.375 - 1.43f32)).abs() < 1e-6);
    t.sim.run(41);
    assert_eq!(t.sim.camel_pose(c), Some((true, false)));
    assert!(t.sim.damage_entity(c, "generic", 1.0));
    assert_eq!(t.sim.camel_pose(c).map(|p| p.0), Some(false));
    assert_eq!(height(&t, c), 2.375);
}

/// `Camel.tick`: a sitting camel in water stands up at once.
#[test]
fn a_sitting_camel_stands_up_in_water() {
    let mut t = T::new();
    let c = t.summon("camel", [0.5, 1.0, 0.5]);
    t.sim.run(60);
    t.sim.camel_set_sitting(c, true);
    t.put((0, 1, 0), "water");
    t.sim.run(2);
    assert_eq!(t.sim.camel_pose(c).map(|p| p.0), Some(false));
}

/// `Camel.handleEating`: a grown camel (always tamed) fed a cactus falls in love, the eating
/// sound's pitch drawn; two in love make a baby camel.
#[test]
fn camels_fed_cactus_breed() {
    let mut t = T::new();
    let a = t.summon("camel", [0.5, 1.0, 0.5]);
    let b = t.summon("camel", [3.5, 1.0, 0.5]);
    let p = t.player([2.0, 1.0, 4.5], Some("minecraft:cactus"), 2);
    let mut r = t.sim.entity_random(a).unwrap();
    assert!(t.sim.horse_interact(a, p));
    r.next_float();
    r.next_float();
    assert_eq!(t.sim.entity_random(a).unwrap().next_long(), r.next_long());
    assert_eq!(t.held(p), Some(1));
    assert!(t.sim.horse_interact(b, p));
    for _ in 0..600 {
        t.sim.run(1);
        if t.count_of("minecraft:camel") == 3 {
            break;
        }
    }
    assert_eq!(t.count_of("minecraft:camel"), 3);
}

/// `Camel.mobInteract`: a saddle goes on, then two players get on and a third does not.
#[test]
fn a_saddled_camel_carries_two() {
    let mut t = T::new();
    let c = t.summon("camel", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    let p = t.player([1.5, 1.0, 0.5], Some("minecraft:saddle"), 1);
    assert!(t.sim.horse_interact(c, p));
    assert_eq!(t.sim.living_by_id(c).unwrap().equipment[7].as_ref().unwrap().item, "minecraft:saddle");
    let q = t.player([1.5, 1.0, 1.5], None, 0);
    let s = t.player([1.5, 1.0, 2.5], None, 0);
    assert!(t.sim.horse_interact(c, p));
    assert!(t.sim.horse_interact(c, q));
    assert!(!t.sim.horse_interact(c, s));
    assert_eq!(t.sim.vehicle_of(p), Some(c));
    assert_eq!(t.sim.vehicle_of(q), Some(c));
    assert_eq!(t.sim.vehicle_of(s), None);
}

/// `CamelHusk`: never a baby, never in love, kept once a player clicks it, and gone when far
/// from players.
#[test]
fn a_camel_husk_never_breeds_and_is_kept_once_clicked() {
    let mut t = T::new();
    let c = t.summon("camel_husk", [0.5, 1.0, 0.5]);
    let p = t.player([2.0, 1.0, 4.5], Some("minecraft:rabbit_foot"), 2);
    t.sim.horse_interact(c, p);
    assert!(t.sim.mob_by_id(c).unwrap().in_love <= 0);
    assert!(t.sim.mob_by_id(c).unwrap().persistent);
    assert!(!t.sim.mob_by_id(c).unwrap().is_baby());
}
