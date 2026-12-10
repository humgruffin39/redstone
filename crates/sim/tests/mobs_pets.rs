//! Pets and their kin: wolves, cats, ocelots, parrots, foxes and bees. Expected draws and
//! outcomes are worked out from the game's Java code paths (named in each test), not recorded
//! from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::kinds::wolf_ext;
use rdk_sim::world::Stack;
use rdk_sim::{LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A sim with no random ticks, and a stone floor with grass on top from -16 to 16 at y 0.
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

    fn block(&self, at: (i32, i32, i32)) -> String {
        let s = self.sim.get(Pos::new(at.0, at.1, at.2));
        self.sim.data().block_of(s).id.clone()
    }

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn teleport(&mut self, uid: u64, at: [f64; 3]) {
        let e = self.sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == uid).expect("the entity");
        e.pos = at;
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some_and(|l| l.health > 0.0)
    }

    fn player(&mut self, at: [f64; 3], item: Option<(&str, u32)>) -> u64 {
        let main_hand = item.map(|(id, n)| stack(id, n));
        self.sim.add_player(at, &PlayerOptions { main_hand, ..Default::default() })
    }

    fn hand(&self, player: u64) -> Option<Stack> {
        self.sim.living_by_id(player).and_then(|l| l.item(Slot::MainHand).cloned())
    }

    fn set_hand(&mut self, player: u64, item: Option<(&str, u32)>) {
        let l = self.sim.living_by_id_mut(player).expect("the player");
        l.equipment[Slot::MainHand as usize] = item.map(|(id, n)| stack(id, n));
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("the mob").health
    }

    fn owner(&self, uid: u64) -> Option<u64> {
        self.sim.mob_by_id(uid).expect("the mob").owner
    }
}

fn stack(id: &str, count: u32) -> Stack {
    Stack { item: format!("minecraft:{id}"), count, max: 64, components: None }
}

// Wolves.

/// `/summon` makes the wolf, then `Wolf.finalizeSpawn` draws from the level's generator:
/// `selectVariantToSpawn`'s `nextInt(1)` (only `pale` fits without biomes), the sound variant's
/// `nextInt(7)`, then `Mob.finalizeSpawn`'s follow range `triangle` and left hand `nextFloat`.
#[test]
fn summoning_a_wolf_draws_its_variants_from_the_level() {
    let mut t = T::new();
    t.sim.seed_level_random(7);
    let mut r = LegacyRandom::new(7);
    let w = t.summon("wolf", [0.5, 1.0, 0.5]);
    r.next_int(1);
    let sound = r.next_int(7) as usize;
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let e = wolf_ext(&t.sim, w).unwrap();
    assert_eq!(e.variant, "minecraft:pale");
    let sounds = ["angry", "big", "classic", "cute", "grumpy", "puglin", "sad"];
    assert_eq!(e.sound_variant, format!("minecraft:{}", sounds[sound]));
    assert_eq!(t.health(w), 8.0);
}

/// `Wolf.mobInteract` with a bone: one is used up and `tryToTame` tames on the wolf's own
/// `nextInt(3) == 0`; a tamed wolf gets 40 health and is ordered to sit.
#[test]
fn a_bone_tames_a_wolf_one_time_in_three() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], Some(("bone", 64)));
    let mut tamed = 0;
    for k in 0..12 {
        let w = t.summon("wolf", [k as f64 - 5.5, 1.0, 0.5]);
        let mut r = t.sim.entity_random(w).unwrap();
        let expect = r.next_int(3) == 0;
        assert!(t.sim.interact_mob(w, p, Slot::MainHand));
        assert_eq!(t.owner(w).is_some(), expect, "wolf {k}");
        assert_eq!(t.sim.entity_random(w).unwrap().next_long(), r.next_long());
        if expect {
            tamed += 1;
            assert_eq!(t.owner(w), Some(p));
            assert_eq!(t.health(w), 40.0);
            assert!(t.sim.mob_by_id(w).unwrap().ordered_to_sit);
        }
    }
    assert!(tamed > 0, "no wolf was tamed");
    assert_eq!(t.hand(p).unwrap().count, 64 - 12);
}

/// Taming a wolf for the tests: bones until one takes.
fn tame_wolf(t: &mut T, at: [f64; 3], p: u64) -> u64 {
    let w = t.summon("wolf", at);
    t.set_hand(p, Some(("bone", 64)));
    while t.owner(w).is_none() {
        t.sim.interact_mob(w, p, Slot::MainHand);
    }
    w
}

/// A tame wolf's owner clicking with an empty hand toggles `orderedToSit`; it sits
/// (`SitWhenOrderedToGoal`) and stands again.
#[test]
fn the_owner_makes_a_tame_wolf_sit_and_stand() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], None);
    let w = tame_wolf(&mut t, [0.5, 1.0, 0.5], p);
    t.set_hand(p, None);
    t.sim.run(3);
    assert!(t.sim.mob_by_id(w).unwrap().sitting);
    assert!(t.sim.interact_mob(w, p, Slot::MainHand));
    assert!(!t.sim.mob_by_id(w).unwrap().ordered_to_sit);
    t.sim.run(3);
    assert!(!t.sim.mob_by_id(w).unwrap().sitting);
}

/// `Wolf.mobInteract`: wolf armor goes on a tame wolf of its owner's, and `actuallyHurt` lets
/// the armor take the damage (by its ceiling) instead of the wolf.
#[test]
fn wolf_armor_takes_the_damage() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], None);
    let w = tame_wolf(&mut t, [0.5, 1.0, 0.5], p);
    t.set_hand(p, Some(("wolf_armor", 1)));
    assert!(t.sim.interact_mob(w, p, Slot::MainHand));
    assert!(t.hand(p).is_none());
    assert!(t.sim.living_by_id(w).unwrap().item(Slot::Body).is_some());
    assert!(t.sim.damage_entity(w, "minecraft:generic", 2.5));
    assert_eq!(t.health(w), 40.0);
    let armor = t.sim.living_by_id(w).unwrap().item(Slot::Body).cloned().unwrap();
    assert_eq!(armor.components.as_deref(), Some("{\"minecraft:damage\":3}"));
}

/// `Wolf.mobInteract`: a dye from the owner recolors the collar.
#[test]
fn the_owner_dyes_a_wolf_collar() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], None);
    let w = tame_wolf(&mut t, [0.5, 1.0, 0.5], p);
    assert_eq!(wolf_ext(&t.sim, w).unwrap().collar, "red");
    t.set_hand(p, Some(("blue_dye", 2)));
    assert!(t.sim.interact_mob(w, p, Slot::MainHand));
    assert_eq!(wolf_ext(&t.sim, w).unwrap().collar, "blue");
    assert_eq!(t.hand(p).unwrap().count, 1);
}

/// `Wolf.tick`: a wolf in water gets wet; out of it and on the ground, `aiStep` starts the
/// shake, whose first tick draws the sound's pitch (two `nextFloat`s), and after `shakeAnimO`
/// reaches 2 (41 ticks) the wolf is dry.
#[test]
fn a_wet_wolf_shakes_itself_dry() {
    let mut t = T::new();
    t.put((8, 0, 8), "water[level=0]");
    let w = t.summon("wolf", [8.5, 0.2, 8.5]);
    t.sim.run(2);
    assert!(wolf_ext(&t.sim, w).unwrap().is_wet);
    t.teleport(w, [0.5, 1.0, 0.5]);
    let mut shook = false;
    for _ in 0..400 {
        t.sim.run(1);
        shook |= wolf_ext(&t.sim, w).unwrap().is_shaking;
    }
    assert!(shook, "the wolf never shook");
    let e = wolf_ext(&t.sim, w).unwrap();
    assert!(!e.is_wet && !e.is_shaking);
}

/// Hurt by a player, a wild wolf (`HurtByTargetGoal`) targets it and stays angry for
/// `PERSISTENT_ANGER_TIME`, 400 to 780 ticks.
#[test]
fn a_hurt_wolf_turns_on_the_player() {
    let mut t = T::new();
    let p = t.player([3.5, 1.0, 0.5], None);
    let w = t.summon("wolf", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    assert!(t.sim.damage_entity_by(w, "minecraft:player_attack", 1.0, p));
    t.sim.run(2);
    let m = t.sim.mob_by_id(w).unwrap();
    assert_eq!(m.target, Some(p));
    assert_eq!(m.anger_target, Some(p));
    let left = m.anger_end_time - t.sim.game_time() as i64;
    assert!((390..=780).contains(&left), "{left}");
    assert!(t.alive(w));
}
