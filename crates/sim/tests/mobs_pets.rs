//! Pets and their kin: wolves, cats, ocelots, parrots, foxes and bees. Expected draws and
//! outcomes are worked out from the game's Java code paths (named in each test), not recorded
//! from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};

use rdk_sim::mob::goals::CatSitOnBlockGoal;
use rdk_sim::mob::kinds::{feline_ext, fox_ext, parrot_ext, wolf_ext};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// `OwnerHurtTargetGoal`: a tame wolf standing goes for what its owner hit (`getLastHurtMob`).
#[test]
fn a_tame_wolf_goes_for_what_its_owner_hits() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], None);
    let w = tame_wolf(&mut t, [0.5, 1.0, 0.5], p);
    t.set_hand(p, None);
    assert!(t.sim.interact_mob(w, p, Slot::MainHand));
    let c = t.summon("cow", [2.5, 1.0, 2.5]);
    t.sim.run(10);
    assert!(t.sim.player_attack(p, c));
    t.sim.run(2);
    assert_eq!(t.sim.mob_by_id(w).unwrap().target, Some(c));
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

/// `Wolf.mobInteract`: a dye from the owner recolors the collar; one of the collar's colour does
/// what any other click does, which has the wolf sit.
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
    let sits = |t: &T| t.sim.mob_by_id(w).unwrap().ordered_to_sit;
    let before = sits(&t);
    assert!(t.sim.interact_mob(w, p, Slot::MainHand));
    assert_eq!(sits(&t), !before);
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

// Cats and ocelots.

/// `Cat.finalizeSpawn` calls `AgeableMob`'s first (`triangle` and `nextFloat` on the level's
/// generator), then picks a variant: at clock 0 the moon is full, so `all_black` fits beside
/// the other ten (`nextInt(11)`), then the sound variant (`nextInt(2)`).
#[test]
fn summoning_a_cat_draws_its_variant_under_the_full_moon() {
    let mut t = T::new();
    t.sim.seed_level_random(11);
    let mut r = LegacyRandom::new(11);
    let c = t.summon("cat", [0.5, 1.0, 0.5]);
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    let v = r.next_int(11) as usize;
    let s = r.next_int(2) as usize;
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let e = feline_ext(&t.sim, c).unwrap();
    let variants = [
        "all_black",
        "black",
        "british_shorthair",
        "calico",
        "jellie",
        "persian",
        "ragdoll",
        "red",
        "siamese",
        "tabby",
        "white",
    ];
    assert_eq!(e.variant, format!("minecraft:{}", variants[v]));
    assert_eq!(e.sound_variant, ["minecraft:classic", "minecraft:royal"][s]);
}

/// Away from the full moon (clock 24000, a waning gibbous at 0.75), `all_black` does not fit:
/// `nextInt(10)` over the other ten.
#[test]
fn a_cat_is_not_all_black_without_the_full_moon() {
    let mut t = T::new();
    t.sim.set_clock(24000);
    t.sim.seed_level_random(11);
    let mut r = LegacyRandom::new(11);
    let c = t.summon("cat", [0.5, 1.0, 0.5]);
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    r.next_int(10);
    r.next_int(2);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_ne!(feline_ext(&t.sim, c).unwrap().variant, "minecraft:all_black");
}

fn goal_names(t: &T, uid: u64) -> Vec<&'static str> {
    t.sim.mob_by_id(uid).unwrap().goals.goals.iter().map(|g| g.goal.name()).collect()
}

/// `Cat.mobInteract` with fish: `tryToTame`'s `nextInt(3) == 0` on the cat's generator; a
/// tamed cat sits, and `reassessTameGoals` drops its `CatAvoidEntityGoal`.
#[test]
fn fish_tame_a_stray_cat() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], Some(("cod", 64)));
    let c = t.summon("cat", [0.5, 1.0, 0.5]);
    assert!(goal_names(&t, c).contains(&"CatAvoidEntityGoal"));
    loop {
        let mut r = t.sim.entity_random(c).unwrap();
        let expect = r.next_int(3) == 0;
        assert!(t.sim.interact_mob(c, p, Slot::MainHand));
        assert_eq!(t.owner(c).is_some(), expect);
        if expect {
            break;
        }
    }
    assert!(t.sim.mob_by_id(c).unwrap().ordered_to_sit);
    assert!(!goal_names(&t, c).contains(&"CatAvoidEntityGoal"));
    assert!(t.sim.mob_by_id(c).unwrap().persistent);
}

/// `CatSitOnBlockGoal`: a tame cat not ordered to sit walks to a chest nearby and sits on it.
#[test]
fn a_tame_cat_sits_on_a_chest() {
    let mut t = T::new();
    t.put((4, 1, 0), "chest[facing=north,type=single,waterlogged=false]");
    let p = t.player([0.5, 1.0, 2.5], Some(("cod", 64)));
    let c = t.summon("cat", [0.5, 1.0, 0.5]);
    while t.owner(c).is_none() {
        t.sim.interact_mob(c, p, Slot::MainHand);
    }
    t.set_hand(p, None);
    assert!(t.sim.interact_mob(c, p, Slot::MainHand));
    assert!(!t.sim.mob_by_id(c).unwrap().ordered_to_sit);
    let mut sat = false;
    for _ in 0..1200 {
        t.sim.run(1);
        let at = t.pos(c);
        if t.sim.mob_by_id(c).unwrap().sitting && at[0].floor() as i32 == 4 && at[2].floor() as i32 == 0 {
            sat = true;
            break;
        }
    }
    assert!(sat, "the cat did not sit on the chest: {:?}", t.pos(c));
    assert_eq!(t.block((4, 1, 0)), "minecraft:chest");
}

/// `CatSitOnBlockGoal.isValidTarget`: `ChestBlockEntity.getOpenCount` must be 0.
#[test]
fn a_cat_leaves_an_open_chest_alone() {
    let mut t = T::new();
    t.put((4, 1, 0), "chest[facing=north,type=single,waterlogged=false]");
    let p = t.player([0.5, 1.0, 2.5], None);
    let at = Pos::new(4, 1, 0);
    assert!(CatSitOnBlockGoal::valid(&t.sim, at));
    assert!(t.sim.player_open_container(p, at));
    assert!(!CatSitOnBlockGoal::valid(&t.sim, at));
    t.sim.player_close_container(p);
    assert!(CatSitOnBlockGoal::valid(&t.sim, at));
}

/// `Ocelot.mobInteract`: food from a player within 3 blocks while the ocelot is tempted is
/// used up; `nextInt(3) == 0` makes it trust, and `spawnTrustingParticles` draws seven times
/// three `nextGaussian`s and a place (three `nextDouble`s) either way. A trusting ocelot loses
/// its `OcelotAvoidEntityGoal`.
#[test]
fn feeding_a_tempted_ocelot_makes_it_trust() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.0], Some(("cod", 64)));
    t.sim.player_by_id_mut(p).unwrap().creative = true;
    let o = t.summon("ocelot", [0.5, 1.0, 0.5]);
    assert!(goal_names(&t, o).contains(&"OcelotAvoidEntityGoal"));
    let mut trusting = false;
    for _ in 0..200 {
        t.sim.run(1);
        let at = t.pos(o);
        t.sim.move_player(p, [at[0], 1.0, at[2] + 1.5]);
        let running = t.sim.mob_by_id(o).unwrap().goals.is_running("OcelotTemptGoal");
        if !running {
            continue;
        }
        let mut r = t.sim.entity_random(o).unwrap();
        let expect = r.next_int(3) == 0;
        for _ in 0..7 {
            r.next_gaussian();
            r.next_gaussian();
            r.next_gaussian();
            r.next_double();
            r.next_double();
            r.next_double();
        }
        assert!(t.sim.interact_mob(o, p, Slot::MainHand));
        assert_eq!(t.sim.entity_random(o).unwrap().next_long(), r.next_long());
        assert_eq!(feline_ext(&t.sim, o).unwrap().trusting, expect);
        if expect {
            trusting = true;
            break;
        }
    }
    assert!(trusting, "the ocelot never came to trust");
    assert!(!goal_names(&t, o).contains(&"OcelotAvoidEntityGoal"));
}

/// `OcelotAvoidEntityGoal`: a wary ocelot runs from a player who comes near with nothing it
/// likes.
#[test]
fn an_ocelot_runs_from_a_player() {
    let mut t = T::new();
    let o = t.summon("ocelot", [0.5, 1.0, 0.5]);
    t.player([2.5, 1.0, 0.5], None);
    let mut fled = false;
    for _ in 0..40 {
        t.sim.run(1);
        fled |= t.sim.mob_by_id(o).unwrap().goals.is_running("OcelotAvoidEntityGoal");
    }
    assert!(fled);
}

// Parrots.

/// `Parrot.finalizeSpawn`: `Util.getRandom(Variant.values(), level.getRandom())` is a
/// `nextInt(5)`, then `AgeableMob`'s (no baby: `AgeableMobGroupData(false)`) and `Mob`'s
/// `triangle` and `nextFloat`.
#[test]
fn summoning_a_parrot_draws_its_variant_from_the_level() {
    let mut t = T::new();
    t.sim.seed_level_random(5);
    let mut r = LegacyRandom::new(5);
    let p = t.summon("parrot", [0.5, 1.0, 0.5]);
    let v = r.next_int(5) as usize;
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert_eq!(parrot_ext(&t.sim, p).unwrap().variant, v);
}

/// `Parrot.mobInteract` with seeds: the eating sound's pitch (two `nextFloat`s), then
/// `nextInt(10) == 0` tames it; all on the parrot's own generator.
#[test]
fn seeds_tame_a_parrot_one_time_in_ten() {
    let mut t = T::new();
    let pl = t.player([0.5, 1.0, 2.5], Some(("wheat_seeds", 64)));
    let p = t.summon("parrot", [0.5, 1.0, 0.5]);
    let mut n = 0;
    while t.owner(p).is_none() {
        let mut r = t.sim.entity_random(p).unwrap();
        r.next_float();
        r.next_float();
        let expect = r.next_int(10) == 0;
        assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
        assert_eq!(t.owner(p).is_some(), expect);
        assert_eq!(t.sim.entity_random(p).unwrap().next_long(), r.next_long());
        n += 1;
        assert!(n < 200);
    }
    assert_eq!(t.hand(pl).unwrap().count, 64 - n);
}

/// `Parrot.mobInteract` with a cookie (`#parrot_poisonous_food`): poison, then damage of
/// `Float.MAX_VALUE` from the player.
#[test]
fn a_cookie_kills_a_parrot() {
    let mut t = T::new();
    let pl = t.player([0.5, 1.0, 2.5], Some(("cookie", 1)));
    let p = t.summon("parrot", [0.5, 1.0, 0.5]);
    assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
    assert!(!t.alive(p));
    assert!(t.hand(pl).is_none());
}

/// `Parrot.calculateFlapping`: off the ground and falling, its fall is cut to 0.6 each tick.
/// One tick in the air from rest, with the air drag of an `omnidirectionalAirMover` (0.91 up
/// and down): `(0 - 0.08) * 0.91 * 0.6`.
#[test]
fn a_parrot_flaps_to_slow_its_fall() {
    let mut t = T::new();
    let p = t.summon("parrot", [0.5, 8.0, 0.5]);
    t.sim.run(1);
    let vy = t.sim.entities().iter().find(|e| e.uid == p).unwrap().vel[1];
    assert!((vy - -0.08 * 0.91 * 0.6).abs() < 1e-6, "{vy}");
}

/// `ShoulderRidingEntity.tick` counts ticks up before `super.tick()`: a parrot may sit on a
/// shoulder after 100.
#[test]
fn a_parrot_counts_its_ride_cooldown() {
    let mut t = T::new();
    let p = t.summon("parrot", [0.5, 1.0, 0.5]);
    t.sim.run(101);
    assert_eq!(parrot_ext(&t.sim, p).unwrap().ride_cooldown_counter, 101);
}

// Foxes.

fn items_of(t: &T, id: &str) -> u32 {
    t.sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Item { stack, .. } if e.alive && stack.item == format!("minecraft:{id}") => Some(stack.count),
            _ => None,
        })
        .sum()
}

fn mouth(t: &T, uid: u64) -> Option<Stack> {
    t.sim.living_by_id(uid).and_then(|l| l.item(Slot::MainHand).cloned())
}

/// `Fox.finalizeSpawn` takes red (no biomes), then `populateDefaultEquipmentSlots` draws from
/// the level's generator: `nextFloat() < 0.2F`, then `nextFloat()` for the item (and
/// `nextBoolean()` between a rabbit's foot and hide), then `Mob.finalizeSpawn`'s `triangle` and
/// `nextFloat`.
#[test]
fn summoning_a_fox_draws_what_it_holds_from_the_level() {
    let mut held = 0;
    // Spread seeds: the first draws of nearby seeds are nearly the same.
    for seed in (0..40).map(|n: i64| n.wrapping_mul(0x5DEECE66D_i64 * 7919)) {
        let mut t = T::new();
        t.sim.seed_level_random(seed);
        let mut r = LegacyRandom::new(seed);
        let f = t.summon("fox", [0.5, 1.0, 0.5]);
        let expect = if r.next_float() < 0.2 {
            let odds = r.next_float();
            Some(if odds < 0.05 {
                "emerald"
            } else if odds < 0.2 {
                "egg"
            } else if odds < 0.4 {
                if r.next_bool() { "rabbit_foot" } else { "rabbit_hide" }
            } else if odds < 0.6 {
                "wheat"
            } else if odds < 0.8 {
                "leather"
            } else {
                "feather"
            })
        } else {
            None
        };
        r.triangle(0.0, 0.11485000000000001);
        r.next_float();
        assert_eq!(t.sim.level_random().next_long(), r.next_long(), "seed {seed}");
        assert_eq!(mouth(&t, f).map(|s| s.item), expect.map(|i| format!("minecraft:{i}")), "seed {seed}");
        assert_eq!(fox_ext(&t.sim, f).unwrap().variant, "red");
        held += expect.is_some() as i32;
    }
    assert!(held > 0);
}

/// `Mob.aiStep`'s pickup with `Fox.canHoldItem` and `Fox.pickUpItem`: one of the stack goes in
/// its mouth and the rest is dropped as a new item.
#[test]
fn a_fox_picks_up_one_of_a_stack() {
    let mut t = T::new();
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(f).unwrap().equipment[Slot::MainHand as usize] = None;
    t.sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:sweet_berries", 5, 900_001);
    t.sim.run(1);
    assert_eq!(mouth(&t, f).map(|s| (s.item, s.count)), Some(("minecraft:sweet_berries".to_string(), 1)));
    assert_eq!(items_of(&t, "sweet_berries"), 4);
    assert_eq!(fox_ext(&t.sim, f).unwrap().ticks_since_eaten, 0);
}

/// `Fox.aiStep`: food in its mouth is eaten once `ticksSinceEaten` passes 600 (`canEat`: on the
/// ground, no target, awake), and one is used up.
#[test]
fn a_fox_eats_the_food_in_its_mouth() {
    let mut t = T::new();
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(f).unwrap().equipment[Slot::MainHand as usize] = Some(stack("sweet_berries", 2));
    t.sim.run(601);
    assert_eq!(mouth(&t, f).map(|s| s.count), Some(1));
    assert_eq!(fox_ext(&t.sim, f).unwrap().ticks_since_eaten, 0);
}

/// `Fox.dropAllDeathLoot`: the item in its mouth is dropped when it dies.
#[test]
fn a_dying_fox_drops_what_it_holds() {
    let mut t = T::new();
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(f).unwrap().equipment[Slot::MainHand as usize] = Some(stack("emerald", 1));
    assert!(t.sim.damage_entity(f, "minecraft:generic_kill", 1000.0));
    assert!(!t.alive(f));
    assert_eq!(items_of(&t, "emerald"), 1);
    assert!(mouth(&t, f).is_none());
}

/// `Fox.SleepGoal`: by day, under cover, with nothing alarming within 12, after its drawn wait
/// (`nextInt(reducedTickDelay(140))`) and standing still, the fox falls asleep.
#[test]
fn a_fox_sleeps_under_cover_by_day() {
    let mut t = T::new();
    for x in -16..=16 {
        for z in -16..=16 {
            t.put((x, 3, z), "stone");
        }
    }
    t.sim.set_clock(6000);
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    let mut slept = false;
    for _ in 0..2000 {
        t.sim.run(1);
        if fox_ext(&t.sim, f).unwrap().is_sleeping() {
            slept = true;
            break;
        }
    }
    assert!(slept);
}

/// `Fox.SleepGoal.canSleep` is false at night (`isBrightOutside`), so a fox under cover stays
/// awake.
#[test]
fn a_fox_stays_awake_at_night() {
    let mut t = T::new();
    for x in -16..=16 {
        for z in -16..=16 {
            t.put((x, 3, z), "stone");
        }
    }
    t.sim.set_clock(18000);
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    for _ in 0..600 {
        t.sim.run(1);
        assert!(!fox_ext(&t.sim, f).unwrap().is_sleeping());
    }
}

/// `Fox.FoxBreedGoal.breed`: the cub trusts the player whose sweet berries made its parents
/// fall in love (`addTrustedEntity(loveCause)`, once for the same player).
#[test]
fn a_fox_cub_trusts_the_player_who_bred_it() {
    let mut t = T::new();
    let pl = t.player([0.5, 1.0, 6.5], Some(("sweet_berries", 64)));
    let a = t.summon("fox", [0.5, 1.0, 0.5]);
    let b = t.summon("fox", [1.5, 1.0, 0.5]);
    assert!(t.sim.interact_mob(a, pl, Slot::MainHand));
    assert!(t.sim.interact_mob(b, pl, Slot::MainHand));
    let mut cub = None;
    for _ in 0..400 {
        t.sim.run(1);
        cub = t.sim.entities().iter().map(|e| e.uid).find(|&u| u != a && u != b && fox_ext(&t.sim, u).is_some());
        if cub.is_some() {
            break;
        }
    }
    let cub = cub.expect("a cub");
    assert_eq!(fox_ext(&t.sim, cub).unwrap().trusted, [Some(pl), None]);
    assert!(t.sim.living_by_id(cub).unwrap().is_baby());
}

/// `Player.doSweepAttack` leaves out what `isAlliedTo` the player: its tame wolf, which
/// `TamableAnimal.considersEntityAsAlly`.
#[test]
fn a_sweep_spares_the_players_wolf() {
    let mut t = T::new();
    let p = t.player([0.5, 1.0, 2.5], None);
    let w = tame_wolf(&mut t, [2.5, 1.0, 1.3], p);
    let still = MobOptions { reason: None, no_ai: true, ..Default::default() };
    let target = t.sim.summon_mob("cow", [2.5, 1.0, 2.5], &still).unwrap();
    let beside = t.sim.summon_mob("cow", [2.5, 1.0, 3.7], &still).unwrap();
    t.set_hand(p, Some(("diamond_sword", 1)));
    t.sim.run(20);
    let health = |t: &T, u: u64| t.sim.living_by_id(u).unwrap().health;
    let before = health(&t, w);
    assert!(t.sim.player_attack(p, target));
    assert_eq!(health(&t, beside), 9.0);
    assert_eq!(health(&t, w), before);
}

/// `Fox.spitOutItem`: `setThrower(this)` on what it lets go of for food.
#[test]
fn a_fox_is_the_thrower_of_what_it_spits_out() {
    let mut t = T::new();
    let f = t.summon("fox", [0.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(f).unwrap().equipment[Slot::MainHand as usize] = Some(stack("stick", 1));
    t.sim.run(2);
    let at = t.pos(f);
    t.sim.summon_item(at, [0.0; 3], "minecraft:sweet_berries", 1, 900_001);
    t.sim.run(1);
    assert_eq!(mouth(&t, f).map(|s| s.item), Some("minecraft:sweet_berries".to_string()));
    let stick = |e: &&rdk_sim::Entity| matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:stick");
    let uid = t.sim.entities().iter().find(stick).expect("the stick").uid;
    assert_eq!(t.sim.owner_of(uid), Some(f));
}
