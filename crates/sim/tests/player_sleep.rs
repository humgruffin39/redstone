//! A player sleeping: when a bed takes it, what wakes it and the night it skips
//! (`ServerPlayer.startSleepInBed`, `SleepStatus`). Expected values are read from the game's
//! Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::kinds::feline_ext;
use rdk_sim::{EntityKind, Forecast, MobOptions, PlayerOptions, Rules, Sim, Slot, UseResult};
use std::sync::Arc;

/// The game's data with `players_sleeping_percentage` at `percentage`.
fn data(percentage: &str) -> Arc<GameData> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    let mut data = GameData::from_json(&text).expect("game data");
    data.settings.game_rules.insert("players_sleeping_percentage".into(), percentage.into());
    Arc::new(data)
}

const HEAD: Pos = Pos { x: 2, y: 1, z: 0 };
const FOOT: Pos = Pos { x: 1, y: 1, z: 0 };

fn put(sim: &mut Sim, at: Pos, text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at, s);
}

/// A bed facing east beside a player, on stone, at `time` of the day.
fn sim(bed: &str, time: i64) -> (Sim, u64) {
    sim_with(bed, time, "100")
}

/// [`sim`] with `players_sleeping_percentage` at `percentage`.
fn sim_with(bed: &str, time: i64, percentage: &str) -> (Sim, u64) {
    let data = data(percentage);
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    rules.advance_time = true;
    rules.advance_weather = true;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    for x in -16..=16 {
        for z in -16..=16 {
            put(&mut sim, Pos::new(x, 0, z), "stone");
        }
    }
    put(&mut sim, FOOT, &format!("{bed}[facing=east,part=foot]"));
    put(&mut sim, HEAD, &format!("{bed}[facing=east,part=head]"));
    sim.start_at(0, time);
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    sim.run(1);
    (sim, p)
}

fn lie_down(sim: &mut Sim, p: u64) -> bool {
    let hit = [FOOT.x as f64 + 0.5, FOOT.y as f64 + 0.5625, FOOT.z as f64 + 0.5];
    assert_eq!(sim.player_use_item_on(p, Slot::MainHand, FOOT, Dir::Up, hit), UseResult::Success);
    sim.living_by_id(p).unwrap().sleeping.is_some()
}

fn occupied(sim: &Sim) -> bool {
    sim.data().get(sim.get(HEAD), "occupied") == Some("true")
}

/// The player lies on the head of the bed, 9 sixteenths up and an eighth over it, and after 100
/// ticks of sleep the clock is at the next morning, the rain is over and it stands by the bed.
#[test]
fn a_night_is_slept_through() {
    let (mut sim, p) = sim("red_bed", 14000);
    sim.set_weather(Forecast::Rain, Some(10000));
    sim.run(100);
    assert!(lie_down(&mut sim, p));
    assert!(occupied(&sim));
    let at = sim.entities().iter().find(|e| e.uid == p).unwrap().pos;
    assert_eq!(at, [2.5, 1.0 + 0.5625 + 0.125, 0.5]);
    sim.run(100);
    assert!(sim.living_by_id(p).unwrap().sleeping.is_some());
    sim.run(1);
    assert!(sim.living_by_id(p).unwrap().sleeping.is_none());
    assert!(!occupied(&sim));
    let time = sim.day_time();
    assert!((24000..24003).contains(&time), "{time}");
    assert!(!sim.weather().raining);
    let at = sim.entities().iter().find(|e| e.uid == p).unwrap().pos;
    assert_eq!(at[1], 1.0);
    assert!((at[0] - 2.5).abs() <= 2.0 && (at[2] - 0.5).abs() == 1.0, "{at:?}");
}

/// By day nobody sleeps, but the bed is where the player comes back.
#[test]
fn a_bed_by_day_only_sets_the_spawn() {
    let (mut sim, p) = sim("red_bed", 6000);
    assert!(!lie_down(&mut sim, p));
    let respawn = sim.living_by_id(p).unwrap().player.as_ref().unwrap().respawn.expect("a spawn");
    assert_eq!(respawn.pos, HEAD);
}

/// A monster within 8 blocks, or a block over the bed, keeps the player up.
#[test]
fn nobody_sleeps_near_monsters_or_under_a_block() {
    let (mut sim, p) = sim("red_bed", 14000);
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    let zombie = sim.summon_mob("zombie", [9.5, 1.0, 0.5], &opts).expect("a zombie");
    assert!(!lie_down(&mut sim, p));
    sim.living_by_id_mut(zombie).unwrap().health = 0.0;
    sim.run(25);
    put(&mut sim, HEAD.above(), "stone");
    assert!(!lie_down(&mut sim, p));
    put(&mut sim, HEAD.above(), "air");
    assert!(lie_down(&mut sim, p));
}

/// Of two players both must sleep, by `players_sleeping_percentage`'s 100.
#[test]
fn one_of_two_players_skips_no_night() {
    let (mut sim, p) = sim("red_bed", 14000);
    sim.add_player([5.5, 1.0, 5.5], &PlayerOptions::default());
    assert!(lie_down(&mut sim, p));
    sim.run(200);
    assert!(sim.living_by_id(p).unwrap().sleeping.is_some());
    assert!(sim.day_time() < 15000);
    assert!(sim.player_leave_bed(p));
    assert!(!occupied(&sim));
}

/// `SleepStatus.sleepersNeeded`: of three players, 34 percent is two of them and 33 is one.
#[test]
fn a_part_of_the_players_may_be_enough() {
    for (percentage, skips) in [("33", true), ("34", false), ("0", true), ("101", false)] {
        let (mut sim, p) = sim_with("red_bed", 14000, percentage);
        for z in [5.5, 7.5] {
            sim.add_player([5.5, 1.0, z], &PlayerOptions::default());
        }
        assert!(lie_down(&mut sim, p));
        sim.run(101);
        assert_eq!(sim.living_by_id(p).unwrap().sleeping.is_none(), skips, "{percentage}");
        assert_eq!(sim.day_time() >= 24000, skips, "{percentage}");
    }
}

/// `BedRule.DESTROY_ON_LEAVE`: a straw bed falls apart, and sets no spawn.
#[test]
fn a_straw_bed_goes_when_left() {
    let (mut sim, p) = sim("straw_bed", 14000);
    assert!(lie_down(&mut sim, p));
    let at = sim.entities().iter().find(|e| e.uid == p).unwrap().pos;
    assert_eq!(at[1], 1.0 + 0.25 + 0.125);
    assert!(sim.player_leave_bed(p));
    for at in [HEAD, FOOT] {
        assert_eq!(sim.data().name(sim.get(at)), "air");
    }
    assert_eq!(sim.living_by_id(p).unwrap().player.as_ref().unwrap().respawn, None);
}

/// The player asleep with its tame cat, of world `seed`, a few blocks off.
fn asleep_with_a_cat(seed: u64) -> (Sim, u64, u64) {
    let (mut sim, p) = sim("red_bed", 14000);
    sim.seed(seed);
    let cat = sim.summon_mob("cat", [-2.5, 1.0, 3.5], &MobOptions { reason: None, ..Default::default() }).expect("a cat");
    sim.mob_by_id_mut(cat).unwrap().owner = Some(p);
    assert!(lie_down(&mut sim, p));
    (sim, p, cat)
}

/// The items lying about, and where.
fn items(sim: &Sim) -> Vec<(String, [f64; 3])> {
    let of = |e: &rdk_sim::Entity| match &e.kind {
        EntityKind::Item { stack, .. } if e.alive => Some((stack.item.clone(), e.pos)),
        _ => None,
    };
    sim.entities().iter().filter_map(of).collect()
}

/// `Cat.CatRelaxOnOwnerGoal`: the cat comes to the foot of the bed and lies down, and seven
/// mornings in ten (`CAT_WAKING_UP_GIFT_CHANCE`) leaves something from `cat_morning_gift`.
#[test]
fn a_cat_sleeps_on_the_bed_and_brings_a_gift() {
    let table = ["rabbit_hide", "rabbit_foot", "chicken", "feather", "rotten_flesh", "string", "phantom_membrane"];
    let mut gifts = 0;
    for seed in 1..=20 {
        let (mut sim, p, cat) = asleep_with_a_cat(seed);
        sim.run(100);
        assert!(feline_ext(&sim, cat).unwrap().lying, "seed {seed}");
        let at = sim.entities().iter().find(|e| e.uid == cat).unwrap().pos;
        assert_eq!([at[0], at[2]].map(|v| v.floor() as i32), [FOOT.x, FOOT.z], "seed {seed}: {at:?}");
        assert!(items(&sim).is_empty());
        sim.run(4);
        assert!(sim.living_by_id(p).unwrap().sleeping.is_none());
        assert!(!feline_ext(&sim, cat).unwrap().relax_state_one);
        let found = items(&sim);
        for (item, at) in &found {
            assert!(table.contains(&item.trim_start_matches("minecraft:")), "{item}");
            assert!((at[0] - 1.5).abs() < 8.0 && (at[2] - 0.5).abs() < 8.0, "{at:?}");
        }
        // One that falls by the player is picked up at once.
        let taken = sim.player_inventory(p).iter().flatten().count();
        assert!(found.len() + taken < 2);
        gifts += found.len() + taken;
    }
    assert!((8..20).contains(&gifts), "{gifts} of 20");
}

/// Before the morning the chance is 0, and a cat told to sit stays where it is.
#[test]
fn no_gift_comes_at_night_nor_from_a_sitting_cat() {
    for seed in 1..=5 {
        let (mut sim, p, cat) = asleep_with_a_cat(seed);
        sim.run(60);
        assert!(feline_ext(&sim, cat).unwrap().lying, "seed {seed}");
        assert!(sim.player_leave_bed(p));
        sim.run(4);
        assert!(!feline_ext(&sim, cat).unwrap().lying);
        assert!(items(&sim).is_empty());

        let (mut sim, _, cat) = asleep_with_a_cat(seed);
        sim.mob_by_id_mut(cat).unwrap().ordered_to_sit = true;
        sim.run(104);
        assert!(!feline_ext(&sim, cat).unwrap().lying && items(&sim).is_empty());
    }
}

/// `DismountHelper.findSafeDismountLocation` measures the floor from the block, however high it is:
/// who gets out of a bed or a minecart stands on the ground beside it.
#[test]
fn getting_out_finds_the_ground_at_any_height() {
    for y in [-40, 60, 200] {
        let (mut sim, p) = sim("red_bed", 14000);
        for x in -4..=4 {
            for z in -4..=4 {
                put(&mut sim, Pos::new(x, y - 1, z), "stone");
            }
        }
        put(&mut sim, Pos::new(0, y, 0), "red_bed[facing=east,part=foot]");
        put(&mut sim, Pos::new(1, y, 0), "red_bed[facing=east,part=head]");
        let up = y as f64;
        let at = |sim: &Sim| sim.entities().iter().find(|e| e.uid == p).unwrap().pos;
        assert_eq!(sim.run_command(Pos::new(0, y, 0), &format!("tp @a 1.5 {up:.1} 1.5")), []);
        let foot = Pos::new(0, y, 0);
        assert_eq!(sim.player_use_item_on(p, Slot::MainHand, foot, Dir::Up, [0.5, up + 0.5625, 0.5]), UseResult::Success);
        assert!(sim.living_by_id(p).unwrap().sleeping.is_some());
        sim.run(102);
        assert!(sim.living_by_id(p).unwrap().sleeping.is_none());
        assert_eq!(at(&sim)[1], up, "{:?}", at(&sim));

        assert_eq!(sim.run_command(Pos::new(0, y, 0), &format!("summon minecart -2.5 {up:.1} -2.5")), []);
        assert_eq!(sim.run_command(Pos::new(0, y, 0), "ride @p mount @e[type=minecart,limit=1]"), []);
        assert_eq!(sim.run_command(Pos::new(0, y, 0), "ride @p dismount"), []);
        let got = at(&sim);
        assert_eq!(got[1], up, "{got:?}");
        assert!((got[0] + 2.5).abs() >= 1.0 || (got[2] + 2.5).abs() >= 1.0, "{got:?}");
    }
}
