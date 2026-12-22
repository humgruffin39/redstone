//! Farm and wild animals: chickens, pigs, sheep, mooshrooms, rabbits, turtles, polar bears and
//! pandas. Expected draws and outcomes are worked out from the game's Java (named in each
//! test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::kinds::{Gene, RabbitVariant};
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
    /// A sim with no random ticks and a stone floor with grass on top from -16 to 16 at y 0.
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        t.floor("grass_block[snowy=false]");
        t
    }

    fn floor(&mut self, top: &str) {
        for x in -16..=16 {
            for z in -16..=16 {
                self.put((x, -1, z), "stone");
                self.put((x, 0, z), top);
            }
        }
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
        let b = self.sim.data().block_of(s);
        b.id.clone()
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn summon_with(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some_and(|l| l.health > 0.0)
            && self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    /// The living entities of type `id`.
    fn of_type(&self, id: &str) -> Vec<u64> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter(|e| self.sim.living_by_id(e.uid).is_some_and(|l| l.type_id() == id))
            .map(|e| e.uid)
            .collect()
    }

    /// The item entities lying about: item and count.
    fn items(&self) -> Vec<(String, u32)> {
        let mut v = Vec::new();
        for e in self.sim.entities() {
            if let EntityKind::Item { stack, .. } = &e.kind
                && e.alive
            {
                v.push((stack.item.clone(), stack.count));
            }
        }
        v
    }

    fn count(&self, item: &str) -> u32 {
        self.items().iter().filter(|(i, _)| i == item).map(|(_, c)| c).sum()
    }

    fn attr(&self, uid: u64, id: &str) -> f64 {
        self.sim.living_by_id(uid).unwrap().attributes.value(id)
    }
}

/// `Mob.finalizeSpawn`'s own draws on the level's generator: the follow range bonus
/// (`triangle(0, 0.11485)`) and the left hand (`nextFloat() < 0.05`).
fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

// --- chicken -----------------------------------------------------------------------------------

/// `Chicken.finalizeSpawn`: the variant (`nextInt(1)`, only `temperate` fits with no biomes) and
/// the sound variant (`nextInt(2)` over two), then `Mob`'s two draws, all on the level's
/// generator.
#[test]
fn a_spawned_chicken_draws_its_variant_from_the_level() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    t.summon("chicken", [0.5, 1.0, 0.5]);
    r.next_int(1);
    r.next_int(2);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
}

/// `Chicken.aiStep`: `--eggTime <= 0` lays an egg (`chicken_lay` gift loot) and draws a new
/// time, `nextInt(6000) + 6000`; the sound draws two floats first.
#[test]
fn a_chicken_lays_an_egg_when_its_time_runs_out() {
    let mut t = T::new();
    let opts = MobOptions { no_ai: false, ..Default::default() };
    let c = t.summon_with("chicken", [0.5, 1.0, 0.5], opts);
    let time = t.sim.chicken_egg_time(c).unwrap();
    assert!((6000..12000).contains(&time), "{time}");
    t.sim.run((time - 1) as u64);
    assert_eq!(t.count("minecraft:egg"), 0);
    t.sim.run(1);
    assert_eq!(t.count("minecraft:egg"), 1);
    let next = t.sim.chicken_egg_time(c).unwrap();
    assert!((6000..12000).contains(&next), "{next}");
}

/// `Chicken.aiStep`: a chicken jockey's chicken lays no eggs, and `removeWhenFarAway` holds for
/// it.
#[test]
fn a_jockey_chicken_lays_no_eggs() {
    let mut t = T::new();
    let c = t.summon("chicken", [0.5, 1.0, 0.5]);
    assert!(t.sim.set_chicken_jockey(c, true));
    let time = t.sim.chicken_egg_time(c).unwrap();
    t.sim.run(time as u64 + 5);
    assert_eq!(t.count("minecraft:egg"), 0);
}

// --- pig ---------------------------------------------------------------------------------------

/// `Pig.finalizeSpawn`: the variant (`nextInt(1)`) and the sound variant (`nextInt(3)` over
/// `classic`, `big` and `mini`), then `Mob`'s draws.
#[test]
fn a_spawned_pig_draws_its_variant_from_the_level() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    t.summon("pig", [0.5, 1.0, 0.5]);
    r.next_int(1);
    r.next_int(3);
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
}

/// `Pig.boost` (`ItemBasedSteering.boost`): a boost lasts `nextInt(841) + 140` ticks drawn on the
/// pig's generator. A saddle goes on only once.
#[test]
fn a_saddled_pig_boosts_for_a_drawn_time() {
    let mut t = T::new();
    let p = t.summon("pig", [0.5, 1.0, 0.5]);
    assert!(t.sim.saddle_pig(p));
    assert!(!t.sim.saddle_pig(p));
    let mut r = t.sim.entity_random(p).unwrap();
    assert!(t.sim.pig_boost(p));
    let want = r.next_int(841) + 140;
    assert_eq!(t.sim.pig_boost_state(p), Some((true, want)));
    // A second boost while boosting does nothing.
    assert!(!t.sim.pig_boost(p));
}

/// `Pig.thunderHit`: off peaceful, a struck pig becomes a zombified piglin holding a golden
/// sword (or, one time in 20, a golden spear), drawn from the pig's generator.
#[test]
fn lightning_turns_a_pig_into_a_zombified_piglin() {
    let mut t = T::new();
    if t.sim.data().settings.difficulty == "peaceful" {
        return;
    }
    let p = t.summon("pig", [0.5, 1.0, 0.5]);
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert!(!t.alive(p));
    let piglins = t.of_type("minecraft:zombified_piglin");
    assert_eq!(piglins.len(), 1);
    let held = t.sim.living_by_id(piglins[0]).unwrap().equipment[0].clone().map(|s| s.item);
    assert!(
        matches!(held.as_deref(), Some("minecraft:golden_sword") | Some("minecraft:golden_spear")),
        "{held:?}"
    );
    assert!(t.sim.mob_by_id(piglins[0]).unwrap().persistent);
}

// --- sheep -------------------------------------------------------------------------------------

/// The colour `Sheep.getRandomSheepColor` draws from `level.getRandom()`: `nextInt(100)` over
/// the weights 5 black, 5 gray, 5 light gray, 3 brown, 82 common (then `nextInt(500)`: 499
/// white, 1 pink).
fn sheep_color(r: &mut LegacyRandom) -> &'static str {
    match r.next_int(100) {
        0..5 => "black",
        5..10 => "gray",
        10..15 => "light_gray",
        15..18 => "brown",
        _ => {
            if r.next_int(500) < 499 {
                "white"
            } else {
                "pink"
            }
        }
    }
}

/// `Sheep.finalizeSpawn`: the colour, then `Mob`'s draws, on the level's generator.
#[test]
fn spawned_sheep_draw_their_colour_from_the_level() {
    let mut t = T::new();
    for k in 0..12 {
        let mut r = t.sim.level_random();
        let s = t.summon("sheep", [k as f64 - 5.5, 1.0, 0.5]);
        let want = sheep_color(&mut r);
        mob_finalize(&mut r);
        assert_eq!(t.sim.sheep_wool(s), Some((want, false)));
        assert_eq!(t.sim.level_random().next_long(), r.next_long());
    }
}

/// `Sheep.shear`: wool from `shearing/sheep` drops one at a time at y + 1, each pushed by five
/// floats of the sheep's generator; a sheared sheep cannot be sheared again.
#[test]
fn a_sheared_sheep_drops_wool_of_its_colour() {
    let mut t = T::new();
    let s = t.summon("sheep", [0.5, 1.0, 0.5]);
    assert!(t.sim.set_sheep_wool(s, "red", false));
    let mut r = t.sim.entity_random(s).unwrap();
    assert!(t.sim.shear_mob(s, None, None));
    let n = t.count("minecraft:red_wool");
    assert!((1..=3).contains(&n), "{n}");
    for _ in 0..n * 5 {
        r.next_float();
    }
    assert_eq!(t.sim.entity_random(s).unwrap().next_long(), r.next_long());
    assert_eq!(t.sim.sheep_wool(s), Some(("red", true)));
    assert!(!t.sim.shear_mob(s, None, None));
}

/// `DyeItem.interactLivingEntity`: a sheep takes a new colour, but not one it has.
#[test]
fn a_dyed_sheep_changes_colour() {
    let mut t = T::new();
    let s = t.summon("sheep", [0.5, 1.0, 0.5]);
    assert!(t.sim.set_sheep_wool(s, "white", false));
    assert!(t.sim.dye_sheep(s, "blue"));
    assert!(!t.sim.dye_sheep(s, "blue"));
    assert_eq!(t.sim.sheep_wool(s), Some(("blue", false)));
}

/// `EatBlockGoal` and `Sheep.ate`: a sheared sheep on grass, given time, eats it down to dirt
/// and grows its wool back.
#[test]
fn a_sheared_sheep_eats_grass_and_regrows_its_wool() {
    let mut t = T::new();
    let s = t.summon("sheep", [0.5, 1.0, 0.5]);
    t.sim.set_sheep_wool(s, "white", true);
    let mut ate = false;
    for _ in 0..200 {
        t.sim.run(20);
        if t.sim.sheep_wool(s) == Some(("white", false)) {
            ate = true;
            break;
        }
    }
    assert!(ate, "the sheep never ate");
    let dirt = (-16..=16).flat_map(|x| (-16..=16).map(move |z| (x, 0, z))).filter(|&p| t.block(p) == "minecraft:dirt");
    assert_eq!(dirt.count(), 1);
}

// --- mooshroom ---------------------------------------------------------------------------------

/// `MushroomCow.thunderHit`: a bolt swaps red and brown, once per bolt.
#[test]
fn lightning_swaps_a_mooshrooms_colour() {
    let mut t = T::new();
    let m = t.summon("mooshroom", [0.5, 1.0, 0.5]);
    assert_eq!(t.sim.mooshroom_state(m).map(|s| s.0), Some("red"));
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert_eq!(t.sim.mooshroom_state(m).map(|s| s.0), Some("brown"));
    // The same bolt strikes again on its later ticks, but swaps no more.
    t.sim.run(3);
    assert_eq!(t.sim.mooshroom_state(m).map(|s| s.0), Some("brown"));
}

/// `MushroomCow.shear`: the mooshroom becomes a cow and drops five red mushrooms
/// (`shearing/mooshroom/red`).
#[test]
fn a_sheared_mooshroom_becomes_a_cow() {
    let mut t = T::new();
    let m = t.summon("mooshroom", [0.5, 1.0, 0.5]);
    assert!(t.sim.shear_mob(m, None, None));
    assert!(!t.alive(m));
    assert_eq!(t.of_type("minecraft:cow").len(), 1);
    assert_eq!(t.count("minecraft:red_mushroom"), 5);
}

/// `MushroomCow.mobInteract`: a brown mooshroom fed a flower gives suspicious stew with the
/// flower's effect once, then plain mushroom stew.
#[test]
fn a_brown_mooshroom_fed_a_flower_gives_suspicious_stew() {
    let mut t = T::new();
    let m = t.summon("mooshroom", [0.5, 1.0, 0.5]);
    assert!(!t.sim.feed_mooshroom_flower(m, "minecraft:allium"));
    assert!(t.sim.set_mooshroom_variant(m, "brown"));
    assert!(t.sim.feed_mooshroom_flower(m, "minecraft:allium"));
    assert!(!t.sim.feed_mooshroom_flower(m, "minecraft:poppy"));
    let stew: Stack = t.sim.milk_mooshroom(m).unwrap();
    assert_eq!(stew.item, "minecraft:suspicious_stew");
    let c = stew.components.unwrap();
    assert!(c.contains("fire_resistance") && c.contains("60"), "{c}");
    assert_eq!(t.sim.milk_mooshroom(m).unwrap().item, "minecraft:mushroom_stew");
}

/// `AbstractCow.mobInteract`: a bucket on an adult cow becomes a milk bucket; one of a stack is
/// used up and the milk goes elsewhere.
#[test]
fn a_cow_fills_a_bucket_with_milk() {
    let mut t = T::new();
    let c = t.summon("cow", [0.5, 1.0, 0.5]);
    let one = Stack { item: "minecraft:bucket".into(), count: 1, max: 16, components: None };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(one.clone()), ..Default::default() });
    assert!(t.sim.interact_mob(c, pl, Slot::MainHand));
    let hand = |t: &T| t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].clone().unwrap();
    assert_eq!(hand(&t).item, "minecraft:milk_bucket");
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] = Some(Stack { count: 3, ..one });
    assert!(t.sim.interact_mob(c, pl, Slot::MainHand));
    assert_eq!((hand(&t).item.as_str(), hand(&t).count), ("minecraft:bucket", 2));
}

/// `MushroomCow.mobInteract` from a player's hand: a brown mooshroom eats a flower, a bowl
/// takes the suspicious stew, and shears turn it into a cow.
#[test]
fn a_player_feeds_milks_and_shears_a_mooshroom() {
    let mut t = T::new();
    let m = t.summon("mooshroom", [0.5, 1.0, 0.5]);
    t.sim.set_mooshroom_variant(m, "brown");
    let st = |item: &str| Stack { item: item.into(), count: 1, max: 64, components: None };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(st("minecraft:allium")), ..Default::default() });
    assert!(t.sim.interact_mob(m, pl, Slot::MainHand));
    assert!(t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].is_none());
    assert_eq!(t.sim.mooshroom_state(m), Some(("brown", true)));
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] = Some(st("minecraft:bowl"));
    assert!(t.sim.interact_mob(m, pl, Slot::MainHand));
    let hand = t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].clone().unwrap();
    assert_eq!(hand.item, "minecraft:suspicious_stew");
    t.sim.living_by_id_mut(pl).unwrap().equipment[Slot::MainHand as usize] = Some(st("minecraft:shears"));
    assert!(t.sim.interact_mob(m, pl, Slot::MainHand));
    assert_eq!(t.of_type("minecraft:cow").len(), 1);
}

// --- rabbit ------------------------------------------------------------------------------------

/// `Rabbit.finalizeSpawn` and `getRandomRabbitVariant`: `nextInt(100)` on the level's generator,
/// under 50 brown, under 90 salt, else black (no biome makes white or gold), then `Mob`'s.
#[test]
fn spawned_rabbits_draw_their_variant_from_the_level() {
    let mut t = T::new();
    for k in 0..12 {
        let mut r = t.sim.level_random();
        let b = t.summon("rabbit", [k as f64 - 5.5, 1.0, 0.5]);
        let want = match r.next_int(100) {
            0..50 => RabbitVariant::Brown,
            50..90 => RabbitVariant::Salt,
            _ => RabbitVariant::Black,
        };
        mob_finalize(&mut r);
        assert_eq!(t.sim.rabbit_variant(b), Some(want));
        assert_eq!(t.sim.level_random().next_long(), r.next_long());
    }
}

/// `Rabbit.setVariant(EVIL)`: the killer bunny has 8 armour and 5 more attack damage
/// (`minecraft:evil`); setting it back takes the damage away.
#[test]
fn the_killer_bunny_is_armoured_and_hits_harder() {
    let mut t = T::new();
    let b = t.summon("rabbit", [0.5, 1.0, 0.5]);
    let base = t.attr(b, "minecraft:attack_damage");
    assert!(t.sim.set_rabbit_variant(b, "evil"));
    assert_eq!(t.sim.rabbit_variant(b), Some(RabbitVariant::Evil));
    assert_eq!(t.attr(b, "minecraft:armor"), 8.0);
    assert_eq!(t.attr(b, "minecraft:attack_damage"), base + 5.0);
    assert!(t.sim.set_rabbit_variant(b, "white"));
    assert_eq!(t.attr(b, "minecraft:attack_damage"), base);
}

/// The killer bunny's goals: it hunts a survival player near it down and hurts them.
#[test]
fn the_killer_bunny_attacks_players() {
    let mut t = T::new();
    let b = t.summon("rabbit", [0.5, 1.0, 0.5]);
    t.sim.set_rabbit_variant(b, "evil");
    let p = t.sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    let full = t.sim.living_by_id(p).unwrap().health;
    t.sim.run(200);
    // Hurt, or gone: the player's own tick ends each hit's cooldown, so it may be killed.
    assert!(t.sim.living_by_id(p).is_none_or(|l| l.health < full));
}

/// `RabbitMoveControl` and `Rabbit.customServerAiStep`: a rabbit only moves by hopping; going
/// somewhere it leaves the ground. (A creative player far off keeps `noActionTime` down, so
/// that it strolls.)
#[test]
fn a_rabbit_hops_where_it_goes() {
    let mut t = T::new();
    let b = t.summon("rabbit", [0.5, 1.0, 0.5]);
    t.sim.add_player([14.5, 1.0, 14.5], &PlayerOptions { creative: true, ..Default::default() });
    let mut airborne = 0;
    let start = t.sim.entities().iter().find(|e| e.uid == b).unwrap().pos;
    for _ in 0..600 {
        t.sim.run(1);
        let e = t.sim.entities().iter().find(|e| e.uid == b).unwrap();
        if e.pos[1] > 1.0 + 1e-6 {
            airborne += 1;
        }
    }
    let end = t.sim.entities().iter().find(|e| e.uid == b).unwrap().pos;
    let moved = ((end[0] - start[0]).powi(2) + (end[2] - start[2]).powi(2)).sqrt();
    assert!(moved > 1.0, "{moved}");
    assert!(airborne > 0);
}

/// `RaidGardenGoal`: a rabbit at grown carrots on farmland nibbles them a stage down (age 7 to
/// 6) and sets `moreCarrotTicks` to 40 (less the `nextInt(3)` of that tick's
/// `customServerAiStep`). As in the game, the goal's `isValidTarget` fails once `canRaid` is set,
/// so it gives up a tick after starting: only a rabbit already at the carrots gets to eat.
#[test]
fn a_rabbit_raids_grown_carrots() {
    let mut t = T::new();
    for x in 3..=4 {
        for z in 0..=1 {
            t.put((x, 0, z), "farmland[moisture=7]");
            t.put((x, 1, z), "carrots[age=7]");
        }
    }
    let b = t.summon("rabbit", [3.5, 1.0, 0.5]);
    let mut nibbled = false;
    for _ in 0..4000 {
        t.sim.run(1);
        let ages: Vec<_> = [(3, 0), (3, 1), (4, 0), (4, 1)].iter().map(|&(x, z)| t.prop((x, 1, z), "age")).collect();
        if ages.iter().any(|s| s == "6") {
            nibbled = true;
            break;
        }
    }
    assert!(nibbled, "no carrot was eaten");
    let more = t.sim.rabbit_more_carrot_ticks(b).unwrap();
    assert!((38..=40).contains(&more), "{more}");
}

// --- turtle ------------------------------------------------------------------------------------

/// `Turtle.finalizeSpawn`: home is the block it spawns at.
#[test]
fn a_turtles_home_is_where_it_spawns() {
    let mut t = T::new();
    let u = t.summon("turtle", [2.5, 1.0, -3.5]);
    let (home, egg, laying, going) = t.sim.turtle_state(u).unwrap();
    assert_eq!(home, Pos::new(2, 1, -4));
    assert!(!egg && !laying && !going);
}

/// `TurtleLayEggGoal`: a turtle with an egg near home goes to sand with air above, digs for
/// over 200 ticks, then lays `nextInt(4) + 1` eggs and has its egg no more.
#[test]
fn a_turtle_with_an_egg_lays_it_in_the_sand_at_home() {
    let mut t = T::new();
    t.floor("sand");
    let u = t.summon("turtle", [0.5, 1.0, 0.5]);
    assert!(t.sim.set_turtle_home(u, Pos::new(0, 1, 0), true));
    let mut laid = None;
    for _ in 0..2000 {
        t.sim.run(1);
        if t.sim.turtle_state(u).is_some_and(|s| !s.1) {
            laid = Some(());
            break;
        }
    }
    assert!(laid.is_some(), "no egg laid");
    let eggs: Vec<String> = (-16..=16)
        .flat_map(|x| (-16..=16).map(move |z| (x, 1, z)))
        .filter(|&p| t.block(p) == "minecraft:turtle_egg")
        .map(|p| t.prop(p, "eggs"))
        .collect();
    assert_eq!(eggs.len(), 1, "{eggs:?}");
    assert!(["1", "2", "3", "4"].contains(&eggs[0].as_str()), "{eggs:?}");
}

/// `Turtle.thunderHit`: lightning kills a turtle outright.
#[test]
fn lightning_kills_a_turtle() {
    let mut t = T::new();
    let u = t.summon("turtle", [0.5, 1.0, 0.5]);
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert!(!t.alive(u));
}

/// `Turtle.ageBoundaryReached`: a baby turtle growing up drops a scute
/// (`gameplay/turtle_grow`).
#[test]
fn a_turtle_growing_up_drops_a_scute() {
    let mut t = T::new();
    t.floor("sand");
    let opts = MobOptions { age: Some(-2), ..Default::default() };
    t.summon_with("turtle", [0.5, 1.0, 0.5], opts);
    t.sim.run(3);
    assert_eq!(t.count("minecraft:turtle_scute"), 1);
}

// --- polar bear --------------------------------------------------------------------------------

/// `PolarBearAttackPlayersGoal`: an adult bear with a cub near goes for a survival player
/// within half its follow range, rears up (`setStanding`) and hurts them.
#[test]
fn a_polar_bear_with_a_cub_attacks_a_nearby_player() {
    let mut t = T::new();
    let bear = t.summon("polar_bear", [0.5, 1.0, 0.5]);
    let opts = MobOptions { age: Some(-24000), ..Default::default() };
    t.summon_with("polar_bear", [-2.5, 1.0, 0.5], opts);
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    let full = t.sim.living_by_id(p).unwrap().health;
    let mut stood = false;
    for _ in 0..400 {
        t.sim.run(1);
        stood |= t.sim.polar_bear_state(bear).unwrap().0;
    }
    assert!(stood, "the bear never stood up");
    assert!(t.sim.living_by_id(p).is_none_or(|l| l.health < full));
}

/// With no cub around, an adult bear leaves a player alone.
#[test]
fn a_polar_bear_without_a_cub_leaves_players_alone() {
    let mut t = T::new();
    let bear = t.summon("polar_bear", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    let full = t.sim.living_by_id(p).unwrap().health;
    t.sim.run(200);
    assert_eq!(t.sim.living_by_id(p).unwrap().health, full);
    assert!(t.sim.mob_by_id(bear).unwrap().target.is_none());
}

// --- panda -------------------------------------------------------------------------------------

/// `Panda.Gene.getRandom`: `nextInt(16)`: 0 lazy, 1 worried, 2 playful, 4 aggressive, under 9
/// weak, under 11 brown, else normal.
fn gene(r: &mut LegacyRandom) -> Gene {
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

/// `Panda.finalizeSpawn`: the main gene, then the hidden gene, from the level's generator, then
/// `setAttributes` (a weak panda has 10 health, a lazy one 0.07 speed) and `Mob`'s draws.
#[test]
fn spawned_pandas_draw_their_genes_from_the_level() {
    let mut t = T::new();
    for k in 0..12 {
        let mut r = t.sim.level_random();
        let u = t.summon("panda", [k as f64 * 2.0 - 11.5, 1.0, 0.5]);
        let (main, hidden) = (gene(&mut r), gene(&mut r));
        mob_finalize(&mut r);
        assert_eq!(t.sim.panda_genes(u), Some((main, hidden)));
        assert_eq!(t.sim.level_random().next_long(), r.next_long());
        let v = Gene::variant(main, hidden);
        let health = t.attr(u, "minecraft:max_health");
        assert_eq!(health, if v == Gene::Weak { 10.0 } else { 20.0 });
        let speed = t.attr(u, "minecraft:movement_speed");
        assert_eq!(speed, if v == Gene::Lazy { 0.07f32 as f64 } else { 0.15f32 as f64 });
    }
}

/// `Gene.getVariantFromGenes`: a recessive gene shows only when both genes carry it.
#[test]
fn a_recessive_gene_shows_only_when_doubled() {
    assert_eq!(Gene::variant(Gene::Brown, Gene::Normal), Gene::Normal);
    assert_eq!(Gene::variant(Gene::Brown, Gene::Brown), Gene::Brown);
    assert_eq!(Gene::variant(Gene::Weak, Gene::Lazy), Gene::Normal);
    assert_eq!(Gene::variant(Gene::Lazy, Gene::Weak), Gene::Lazy);
}

/// `Panda.pickUpItem` and `PandaSitGoal`/`handleEating`: an adult panda picks bamboo up off the
/// ground, sits, and eats it in the end.
#[test]
fn a_panda_picks_up_bamboo_and_eats_it() {
    let mut t = T::new();
    let u = t.summon("panda", [0.5, 1.0, 0.5]);
    t.sim.set_panda_genes(u, Gene::Normal, Gene::Normal);
    t.sim.summon_item([2.5, 1.0, 0.5], [0.0; 3], "minecraft:bamboo", 1, 1_000_000);
    let mut sat = false;
    let mut ate = false;
    for _ in 0..3000 {
        t.sim.run(1);
        let s = t.sim.panda_state(u).unwrap();
        sat |= s.sitting;
        let held = t.sim.living_by_id(u).unwrap().equipment[0].is_some();
        if sat && !held && t.count("minecraft:bamboo") == 0 {
            ate = true;
            break;
        }
    }
    assert!(sat, "the panda never sat");
    assert!(ate, "the panda never ate the bamboo");
}

/// `PandaRollGoal`: a playful panda at a drop rolls (`roll(true)`), and stops after 32 ticks.
#[test]
fn a_playful_panda_rolls() {
    let mut t = T::new();
    let u = t.summon("panda", [0.5, 1.0, 0.5]);
    t.sim.set_panda_genes(u, Gene::Playful, Gene::Normal);
    let mut rolled = false;
    for _ in 0..2000 {
        t.sim.run(1);
        if t.sim.panda_state(u).unwrap().rolling {
            rolled = true;
            break;
        }
    }
    assert!(rolled, "the panda never rolled");
    t.sim.run(40);
    let s = t.sim.panda_state(u).unwrap();
    assert!(!s.rolling || s.roll_counter <= 32);
}

/// `PandaSneezeGoal` and `afterSneeze`: a weak cub sneezes now and then
/// (`nextInt(reducedTickDelay(500)) == 1`), which ends after 20 ticks.
#[test]
fn a_weak_cub_sneezes() {
    let mut t = T::new();
    let opts = MobOptions { age: Some(-24000), ..Default::default() };
    let u = t.summon_with("panda", [0.5, 1.0, 0.5], opts);
    t.sim.set_panda_genes(u, Gene::Weak, Gene::Weak);
    let mut sneezed = false;
    for _ in 0..4000 {
        t.sim.run(1);
        if t.sim.panda_state(u).unwrap().sneezing {
            sneezed = true;
            break;
        }
    }
    assert!(sneezed, "the cub never sneezed");
    t.sim.run(22);
    assert!(!t.sim.panda_state(u).unwrap().sneezing);
}

/// `ANIMALS_BRED`: the breeding goals of turtles and foxes count it on their own, for the player
/// that fed the one breeding or else its partner.
#[test]
fn turtles_and_foxes_count_as_bred() {
    for id in ["turtle", "fox"] {
        for fed in 0..2 {
            let mut t = T::new();
            let p = t.sim.add_player([12.5, 1.0, 12.5], &PlayerOptions { creative: true, ..Default::default() });
            let pair = [0.5, 1.5].map(|x| t.summon(id, [x, 1.0, 0.5]));
            for (k, uid) in pair.into_iter().enumerate() {
                t.sim.mob_by_id_mut(uid).unwrap().persistent = true;
                let (i, j) = (t.sim.entity_index(uid).unwrap(), t.sim.entity_index(p).unwrap());
                t.sim.animal_set_in_love(i, Some(j).filter(|_| k == fed));
            }
            t.sim.run(200);
            assert!(t.sim.mob_by_id(pair[0]).unwrap().age > 0, "{id} bred");
            assert_eq!(t.sim.player_stat(p, "minecraft.custom:minecraft.animals_bred"), 1, "{id} {fed}");
        }
    }
}
