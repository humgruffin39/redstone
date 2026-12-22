//! Minecarts in a world with the `minecart_improvements` experiment (`NewMinecartBehavior`).
//! `data/minecart_improved.txt` holds what the game's own class does on rails alone; the rest is worked
//! out from its code and from `AbstractMinecart`'s.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, PlayerInput, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn text() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(&text()).expect("game data"))).clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// An empty world where minecarts go at most `speed` blocks a second.
    fn new(speed: i32) -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        (rules.minecart_improvements, rules.max_minecart_speed) = (true, speed);
        T { sim: Sim::new(data, rules) }
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s: StateId = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// A rail on a stone.
    fn rail(&mut self, at: (i32, i32, i32), text: &str) {
        self.put((at.0, at.1 - 1, at.2), "stone");
        self.put(at, text);
    }

    /// Rails from `x0` to `x1` along x, at y 1 and z 0.
    fn rails(&mut self, x0: i32, x1: i32) {
        for x in x0..=x1 {
            self.rail((x, 1, 0), "rail[shape=east_west]");
        }
    }

    fn summon(&mut self, id: &str, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.sim.summon_minecart(id, at, vel).expect("a minecart")
    }

    fn entity(&self, uid: u64) -> &rdk_sim::Entity {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity")
    }

    fn entity_mut(&mut self, uid: u64) -> &mut rdk_sim::Entity {
        self.sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == uid).expect("the entity")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.entity(uid).pos
    }

    fn vel(&self, uid: u64) -> [f64; 3] {
        self.entity(uid).vel
    }

    fn command(&mut self, command: &str) {
        let errors = self.sim.run_command(Pos::new(0, 20, 0), command);
        assert!(errors.is_empty(), "{command}: {errors:?}");
    }

    fn carts(&self) -> Vec<[f64; 3]> {
        self.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Minecart(_))).map(|e| e.pos).collect()
    }

    fn riders(&self, uid: u64) -> usize {
        match path(&self.sim.entity_data(uid).expect("saved"), &["Passengers"]) {
            Some(Nbt::List(l)) => l.len(),
            _ => 0,
        }
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }
}

fn close(a: [f64; 3], b: [f64; 3], by: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= by)
}

/// Yaw and pitch, as the entity saves them.
fn rotation(t: &T, uid: u64) -> [f32; 2] {
    let tag = t.sim.entity_data(uid).expect("saved");
    match path(&tag, &["Rotation"]) {
        Some(Nbt::List(l)) => [0, 1].map(|k| match l[k] {
            Nbt::Float(f) => f,
            _ => panic!("{l:?}"),
        }),
        other => panic!("{other:?}"),
    }
}

/// Speeds, places and turns on flat rails, round corners, over hills, through a dip, along powered
/// rails and off the end.
#[test]
fn minecarts_go_along_their_rails_as_the_game_s_own_class_takes_them() {
    let mut cart: Option<(T, u64, String)> = None;
    let mut checked = 0;
    for line in include_str!("data/minecart_improved.txt").lines().filter(|l| !l.starts_with('#')) {
        let w: Vec<&str> = line.split(' ').collect();
        let int = |k: usize| w[k].parse::<i32>().unwrap();
        let vec = |k: usize| [0, 1, 2].map(|j| w[k + j].parse::<f64>().unwrap());
        match w[0] {
            "case" => {
                let mut t = T::new(int(2));
                let uid = t.summon("minecart", vec(3), vec(6));
                cart = Some((t, uid, w[1].to_string()));
            }
            "rail" => {
                let t = &mut cart.as_mut().unwrap().0;
                let at = (int(1), int(2), int(3));
                match w.get(6) {
                    Some(on) => t.rail(at, &format!("{}[shape={},powered={on}]", w[4], w[5])),
                    None => t.rail(at, &format!("{}[shape={}]", w[4], w[5])),
                }
            }
            "solid" => cart.as_mut().unwrap().0.put((int(1), int(2), int(3)), "stone"),
            _ => {
                let (t, uid, name) = cart.as_mut().unwrap();
                let tick = w[1].parse::<u64>().unwrap();
                t.sim.run((tick - t.sim.ticks_run()) as _);
                let (p, v) = (t.pos(*uid), t.vel(*uid));
                assert!(close(p, vec(2), 1.0e-12), "{name}, tick {tick}: at {p:?}, not {:?}", vec(2));
                assert!(close(v, vec(5), 1.0e-12), "{name}, tick {tick}: goes {v:?}, not {:?}", vec(5));
                let turn = [w[8], w[9]].map(|r| r.parse::<f32>().unwrap());
                assert_eq!(rotation(t, *uid), turn, "{name}, tick {tick}: turned");
                let c = t.sim.minecart_mut(*uid).unwrap();
                assert_eq!((c.flipped, c.on_rails), (w[10] == "true", w[11] == "true"), "{name}, tick {tick}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 150);
}

/// The same minecart without the experiment: 0.4 blocks a tick at most, whatever the rule says.
#[test]
fn the_experiment_is_off_unless_the_data_or_the_rules_say_so() {
    // As the bench mod writes it for a world without and with the experiment. Data from before it
    // was dumped lacks the field.
    let with = |on: bool| {
        let mut json: serde_json::Value = serde_json::from_str(&text()).unwrap();
        json["minecart_improvements"] = on.into();
        GameData::from_json(&json.to_string()).expect("game data")
    };
    let data = Arc::new(with(false));
    assert!(!data.minecart_improvements && !Rules::detect(&data).minecart_improvements);
    let mut rules = Rules::detect(&data);
    rules.max_minecart_speed = 80;
    let mut t = T { sim: Sim::new(data, rules) };
    t.rails(-1, 40);
    let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [2.0, 0.0, 0.0]);
    t.sim.run(1);
    assert_eq!(t.pos(cart), [0.9, 1.0625, 0.5]);

    let mut on = with(true);
    on.settings.game_rules.insert("max_minecart_speed".into(), "20".into());
    let rules = Rules::detect(&on);
    assert!(rules.minecart_improvements);
    assert_eq!(rules.max_minecart_speed, 20);
}

/// `GameRules.MAX_MINECART_SPEED` requires the feature: 1 to 1000, 8 at first.
#[test]
fn the_speed_rule_is_there_only_with_the_experiment() {
    let mut t = T::new(8);
    t.rails(-1, 40);
    let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [2.0, 0.0, 0.0]);
    t.command("gamerule max_minecart_speed 30");
    assert_eq!(t.sim.rules().max_minecart_speed, 30);
    t.sim.run(1);
    assert!(close(t.pos(cart), [2.0, 1.1, 0.5], 1.0e-12), "{:?}", t.pos(cart));
    let at = Pos::new(0, 20, 0);
    let said = |t: &mut T, c: &str| t.sim.run_command(at, c).remove(0).message;
    assert_eq!(said(&mut t, "gamerule max_minecart_speed 1001"), "argument.integer.big: 1000 1001");
    assert_eq!(said(&mut t, "gamerule max_minecart_speed 0"), "argument.integer.low: 1 0");

    let mut off = T { sim: Sim::new(data(), Rules::detect(&data())) };
    for c in ["gamerule max_minecart_speed", "gamerule minecraft:max_minecart_speed 30"] {
        assert_eq!(said(&mut off, c), "command.unknown.argument");
    }
}

/// `getMaxSpeed` in water is half of it, and a furnace minecart's half of that dry and three
/// quarters wet. The rider of a minecart keeps it going longer (`getSlowdownFactor`).
#[test]
fn water_a_furnace_and_a_rider_change_how_fast_it_goes() {
    for (kind, wet, first) in [
        ("minecart", false, 1.0),
        ("furnace_minecart", false, 0.5),
        ("minecart", true, 0.5),
        ("furnace_minecart", true, 0.375),
    ] {
        let mut t = T::new(20);
        for x in -1..12 {
            t.rail((x, 1, 0), &format!("rail[shape=east_west,waterlogged={wet}]"));
            for z in [-1, 1] {
                t.put((x, 1, z), "stone");
            }
        }
        for x in [-2, 12] {
            t.put((x, 1, 0), "stone");
        }
        let cart = t.summon(kind, [0.5, 1.1, 0.5], [0.0; 3]);
        // The first tick finds the water.
        t.sim.run(1);
        t.entity_mut(cart).vel = [3.0, 0.0, 0.0];
        let from = t.pos(cart)[0];
        t.sim.run(1);
        assert!((t.pos(cart)[0] - from - first).abs() < 1.0e-9, "{kind}, wet {wet}: {:?}", t.pos(cart));
    }

    let mut t = T::new(20);
    t.rails(-1, 12);
    let cart = t.summon("minecart", [0.5, 1.1, 0.5], [0.0; 3]);
    let pig = t.sim.summon_mob("pig", [0.5, 1.1, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    assert!(t.sim.start_riding(pig, cart));
    t.entity_mut(cart).vel = [0.5, 0.0, 0.0];
    t.sim.run(1);
    assert!((t.vel(cart)[0] - 0.5 * 0.997).abs() < 1.0e-12, "{:?}", t.vel(cart));
}

/// `calculateSlopeSpeed` pulls a fifth as hard in water, which `AbstractMinecart` slows it in by
/// another twentieth.
#[test]
fn a_slope_pulls_less_under_water() {
    for (wet, pull) in [(false, 0.0078125 * 0.975), (true, 0.0078125 * 0.2 * 0.975 * 0.95f32 as f64)] {
        let mut t = T::new(8);
        for (x, z) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            t.put((x, 1, z), "stone");
        }
        t.rail((0, 1, 0), &format!("rail[shape=ascending_east,waterlogged={wet}]"));
        let cart = t.summon("minecart", [0.5, 1.6, 0.5], [0.0; 3]);
        t.sim.run(1);
        t.entity_mut(cart).vel = [0.0; 3];
        t.sim.run(1);
        assert!((t.vel(cart)[0] + pull).abs() < 1.0e-12, "wet {wet}: {:?}", t.vel(cart));
    }
}

/// `calculatePlayerInputSpeed`: a thousandth the way the player means to go, over an unpowered
/// powered rail too.
#[test]
fn a_player_gets_a_minecart_going() {
    let mut t = T::new(8);
    for z in -3..4 {
        t.rail((0, 1, z), "powered_rail[shape=north_south]");
    }
    let cart = t.summon("minecart", [0.5, 1.1, 0.5], [0.0; 3]);
    let p = t.sim.add_player([0.5, 1.1, 0.5], &PlayerOptions::default());
    assert!(t.sim.start_riding(p, cart));
    assert!(t.sim.set_player_input(p, PlayerInput { forward: true, ..Default::default() }));
    t.sim.run(1);
    assert!((t.vel(cart)[2] - 0.001 * 0.997).abs() < 1.0e-12, "{:?}", t.vel(cart));
}

/// Every block of the way counts within one tick: the detector rail it runs over, the activator
/// rail that locks a hopper minecart and one further on that lets it go again.
#[test]
fn a_fast_minecart_meets_every_rail_it_runs_over() {
    let mut t = T::new(200);
    t.rails(-1, 20);
    t.rail((3, 1, 0), "detector_rail[shape=east_west]");
    t.rail((5, 1, 0), "activator_rail[shape=east_west,powered=true]");
    let cart = t.summon("hopper_minecart", [0.5, 1.1, 0.5], [7.0, 0.0, 0.0]);
    t.sim.run(1);
    assert!(t.pos(cart)[0] > 7.0, "{:?}", t.pos(cart));
    assert_eq!(t.prop((3, 1, 0), "powered"), "true");
    assert!(!t.sim.minecart_mut(cart).unwrap().enabled);

    t.rail((9, 1, 0), "activator_rail[shape=east_west,powered=false]");
    t.sim.run(1);
    assert!(t.pos(cart)[0] > 10.0, "{:?}", t.pos(cart));
    assert!(t.sim.minecart_mut(cart).unwrap().enabled);
}

/// `MinecartHopper.makeStepAlongTrack`: it looks for an item at every step, not only where the
/// tick ends, and takes one a tick.
#[test]
fn a_fast_hopper_minecart_picks_up_what_it_passes() {
    let mut t = T::new(200);
    t.rails(-1, 20);
    for x in [2.5, 4.5] {
        t.command(&format!("summon item {x} 1.1 0.5 {{Item:{{id:\"minecraft:stone\",count:1}},NoGravity:1b}}"));
    }
    let cart = t.summon("hopper_minecart", [0.5, 1.1, 0.5], [7.0, 0.0, 0.0]);
    t.sim.run(1);
    assert!(t.pos(cart)[0] > 7.0, "{:?}", t.pos(cart));
    let held: u32 = t.sim.minecart_mut(cart).unwrap().items.items.iter().flatten().map(|s: &Stack| s.count).sum();
    assert_eq!(held, 1);
}

/// `pickupEntities` minds no speed, and `pushOtherMinecart` no direction. A minecart that runs
/// into another shoves it a twentieth of a block a tick, as its own speed is gone by then.
#[test]
fn a_slow_minecart_picks_up_and_a_minecart_shoves_another() {
    let mut t = T::new(8);
    t.rails(-1, 12);
    let cart = t.summon("minecart", [0.5, 1.1, 0.5], [0.02, 0.0, 0.0]);
    let pig = t.sim.summon_mob("pig", [1.4, 1.1, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    t.sim.run(1);
    assert_eq!(t.riders(cart), 1, "{:?} beside {:?}", t.pos(cart), t.pos(pig));

    let mut t = T::new(8);
    t.rails(-1, 12);
    // It ticks first, so it keeps the shove until the next tick.
    let still = t.summon("chest_minecart", [2.0, 1.1, 0.5], [0.0; 3]);
    let cart = t.summon("chest_minecart", [0.7, 1.1, 0.5], [0.4, 0.0, 0.0]);
    t.sim.run(1);
    // They touch at 0.98 apart.
    assert!((t.pos(cart)[0] - 1.02).abs() < 1.0e-6, "{:?}", t.pos(cart));
    assert!((t.vel(still)[0] - 0.05).abs() < 1.0e-6, "{:?}", t.vel(still));
    t.sim.run(40);
    assert!(t.pos(still)[0] > 3.0 && t.pos(still)[0] - t.pos(cart)[0] > 0.979, "{:?} {:?}", t.pos(still), t.pos(cart));
}

/// `AbstractMinecart.move` goes on only when `pushAndPickupEntities` pushed nothing. A mob the
/// minecart ran into is pushed as soon as it rides, so the minecart stops short for this tick.
#[test]
fn a_minecart_stops_for_a_tick_at_what_it_picks_up() {
    let mut t = T::new(8);
    t.rails(-1, 12);
    let cart = t.summon("minecart", [0.5, 1.1, 0.5], [0.4, 0.0, 0.0]);
    // 0.9 wide, it stops the minecart at 0.7.
    t.sim.summon_mob("pig", [1.64, 1.1, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    t.sim.run(1);
    assert_eq!(t.riders(cart), 1);
    assert!((t.pos(cart)[0] - 0.7).abs() < 1.0e-6, "{:?}", t.pos(cart));
    t.sim.run(1);
    assert!(t.pos(cart)[0] > 1.0, "{:?}", t.pos(cart));
}

/// `pushOtherMinecart` shoves a minecart across its own rail too.
#[test]
fn a_minecart_shoves_one_that_stands_across_its_way() {
    let mut t = T::new(8);
    t.rails(-1, 1);
    t.rail((2, 1, 0), "rail[shape=north_south]");
    let still = t.summon("chest_minecart", [2.5, 1.1, 0.5], [0.0; 3]);
    t.summon("chest_minecart", [1.2, 1.1, 0.5], [0.4, 0.0, 0.0]);
    t.sim.run(1);
    assert!((t.vel(still)[0] - 0.05).abs() < 1.0e-6, "{:?}", t.vel(still));
}

/// `MinecartItem.useOn` settles a new minecart onto its rail, and puts none where one is.
#[test]
fn minecart_items_settle_on_the_rail_and_never_share_it() {
    let mut t = T::new(8);
    t.rail((0, 1, 0), "rail[shape=east_west]");
    t.rail((3, 1, 0), "rail[shape=ascending_east]");
    t.put((4, 1, 0), "stone");
    t.rail((0, 1, 5), "rail[shape=south_east]");
    let at = |x, z| Pos::new(x, 1, z);
    assert!(t.sim.use_minecart_item(at(0, 0), "minecraft:minecart"));
    assert!(!t.sim.use_minecart_item(at(0, 0), "minecraft:chest_minecart"));
    assert!(t.sim.use_minecart_item(at(3, 0), "minecraft:tnt_minecart"));
    assert!(t.sim.use_minecart_item(at(0, 5), "minecraft:minecart"));
    // Half a block up the slope, and in the corner halfway between its ends.
    let want = [[0.5, 1.1, 0.5], [3.5, 1.6, 0.5], [0.75, 1.1, 5.75]];
    let got = t.carts();
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        assert!(close(*g, w, 1.0e-12), "{g:?}, not {w:?}");
    }
}

/// `MinecartDispenseItemBehavior`, whose minecart `createMinecart` settles onto the rail too.
#[test]
fn a_dispenser_settles_its_minecart_on_the_rail() {
    let mut t = T::new(8);
    t.put((0, 1, 0), "dispenser[facing=east]");
    let items = r#"{Items:[{Slot:0b,id:"minecraft:minecart",count:1}]}"#;
    t.sim.load_block_entity(Pos::new(0, 1, 0), from_snbt(items).unwrap());
    t.rail((1, 1, 0), "rail[shape=ascending_east]");
    t.put((2, 1, 0), "stone");
    t.command("setblock 0 2 0 redstone_block");
    t.sim.run(4);
    let carts = t.carts();
    assert_eq!(carts.len(), 1);
    // 1.625 along, 0.725 up the slope; it then has a tick or so to start rolling back.
    assert!(carts[0][0] <= 1.625 && carts[0][0] > 1.55, "{carts:?}");
    assert!((carts[0][1] - (carts[0][0] + 0.1)).abs() < 1.0e-4, "{carts:?}");
}

/// `AbstractMinecart.move`: one a piston moves no longer counts as on its rails, so the next tick
/// puts it on them again and turns it along them.
#[test]
fn a_piston_takes_a_minecart_off_its_rails() {
    let mut t = T::new(8);
    for x in 2..6 {
        t.rail((x, 1, 0), "rail[shape=east_west]");
    }
    t.put((0, 1, 0), "piston[facing=east]");
    let cart = t.summon("minecart", [2.3, 1.1, 0.5], [0.0; 3]);
    t.sim.run(1);
    let c = t.sim.minecart_mut(cart).unwrap();
    assert!(c.on_rails);
    c.y_rot = 33.0;
    t.sim.run(1);
    assert_eq!(rotation(&t, cart)[0], 33.0);
    t.command("setblock 0 2 0 redstone_block");
    let mut left = false;
    for _ in 0..5 {
        t.sim.run(1);
        left |= !t.sim.minecart_mut(cart).unwrap().on_rails;
    }
    assert!(left);
    assert!(t.pos(cart)[0] > 2.48, "{:?}", t.pos(cart));
    assert_eq!(rotation(&t, cart)[0] % 180.0, 0.0);
}

/// `readAdditionalSaveData`: `FlippedRotation`, and `HasTicked`, which holds `firstTick` and here
/// decides whether the minecart is put on its rail before gravity and speed count.
#[test]
fn a_saved_minecart_goes_on_as_it_was() {
    let mut t = T::new(16);
    t.rails(-1, 2);
    t.rail((3, 1, 0), "rail[shape=ascending_east]");
    t.rail((4, 2, 0), "rail[shape=east_west]");
    for x in 5..20 {
        t.rail((x, 2, 0), "rail[shape=east_west]");
    }
    let cart = t.summon("minecart", [0.5, 1.1, 0.5], [0.8, 0.0, 0.0]);
    t.sim.run(4);
    let tag = t.sim.entity_data(cart).expect("saved");
    assert_eq!(path(&tag, &["FlippedRotation"]), Some(&Nbt::Byte(1)));
    assert_eq!(path(&tag, &["HasTicked"]), Some(&Nbt::Byte(0)));
    assert_eq!(rotation(&t, cart), [0.0, -45.0]);
    let mut u = T { sim: t.sim.clone() };
    u.command("kill @e[type=minecart]");
    u.sim.run(1);
    let Nbt::Compound(mut m) = tag else { panic!() };
    m.remove("UUID");
    m.insert("id".into(), Nbt::String("minecraft:minecart".into()));
    let again = u.sim.load_entity(&Nbt::Compound(m), None).expect("loaded");
    assert!(u.sim.minecart_mut(again).unwrap().flipped);
    t.sim.run(10);
    u.sim.run(10);
    // `onRails` is not saved, so the slope takes the loaded one a hair up or down once more.
    assert!(close(t.pos(cart), u.pos(again), 1.0e-5), "{:?} and {:?}", t.pos(cart), u.pos(again));
    assert_eq!(t.vel(cart), u.vel(again));
    assert_eq!(rotation(&t, cart), rotation(&u, again));

    for (ticked, turned) in [("1b", true), ("0b", false)] {
        let mut t = T::new(8);
        t.rail((0, 1, 0), "activator_rail[shape=north_south]");
        // Already counted as on rails, it is only turned along them on a first tick.
        t.command(&format!("summon minecart 0.5 1.1 0.5 {{HasTicked:{ticked},Rotation:[33f,0f]}}"));
        let uid = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Minecart(_))).unwrap().uid;
        t.sim.minecart_mut(uid).unwrap().on_rails = true;
        t.sim.run(1);
        assert_eq!(rotation(&t, uid)[0] != 33.0, turned, "HasTicked {ticked}");
    }
}

/// `getMotionDirection` is the way the minecart faces, not a quarter turn from it, so a rider gets
/// off elsewhere.
#[test]
fn a_rider_gets_off_by_the_way_the_minecart_faces() {
    let place = |improved: bool| {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.minecart_improvements = improved;
        let mut t = T { sim: Sim::new(data, rules) };
        for x in -4..5 {
            for z in -4..5 {
                t.put((x, 0, z), "stone");
            }
        }
        // Off rails, so it keeps its yaw of 0, south.
        let cart = t.summon("minecart", [0.5, 1.0, 0.5], [0.0; 3]);
        let pig = t.sim.summon_mob("pig", [0.5, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
        assert!(t.sim.start_riding(pig, cart));
        t.command("ride @e[type=pig,limit=1] dismount");
        t.pos(pig)
    };
    // `offsetsForDirection` tries the right hand first: west of south, north of west.
    assert_eq!(place(true), [-0.5, 1.0, 0.5]);
    assert_eq!(place(false), [0.5, 1.0, -0.5]);
}

/// `stepAlongTrack` finds no way (`normalize` gives zero) to an end nearer than 1e-5, which
/// rounding makes of a whole number this far out. The move is then NaN: it goes nowhere, counts as
/// a collision that takes the speed, and `setDeltaMovement` drops the rest.
#[test]
fn a_minecart_with_no_way_to_go_stops_with_a_finite_speed() {
    let mut t = T::new(8);
    for x in 131070..=131075 {
        t.rail((x, 1, 0), "rail[shape=east_west]");
    }
    let cart = t.summon("minecart", [131073.0, 1.1, 0.5], [-0.2, 0.0, 0.0]);
    t.sim.run(1);
    assert_eq!(t.pos(cart)[0], 131073.0);
    assert_eq!(t.vel(cart), [0.0; 3]);
}

/// A minecart going west to east is turned to a pitch of -0.0, which its saved tag holds as 0.0.
#[test]
fn a_flat_minecart_is_saved_with_a_pitch_of_zero() {
    let mut t = T::new(8);
    t.rails(0, 20);
    let uid = t.summon("minecart", [2.5, 1.0625, 0.5], [0.3, 0.0, 0.0]);
    t.sim.run(5);
    assert!(t.pos(uid)[0] > 3.0);
    let saved = t.sim.entity_data(uid).unwrap();
    let Some(Nbt::List(turned)) = path(&saved, &["Rotation"]) else { panic!("{saved:?}") };
    let [Nbt::Float(_), Nbt::Float(pitch)] = turned[..] else { panic!("{turned:?}") };
    assert_eq!(pitch.to_bits(), 0, "{pitch}");
}
