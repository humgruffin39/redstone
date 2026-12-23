//! Projectiles a dispenser fires, checked against numbers worked out from the game's code.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{EntityKind, Rules, Sim, Wires};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new(wires: Wires) -> T {
        let mut rules = Rules::detect(&data());
        rules.wires = wires;
        T::with(rules)
    }

    fn with(rules: Rules) -> T {
        let data = data();
        let mut sim = Sim::new(data, rules);
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..24 {
            for z in -3..4 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn use_at(&mut self, at: (i32, i32, i32)) {
        assert!(self.sim.use_block(Pos::new(at.0, at.1, at.2), Dir::North));
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }
}

fn items(id: &str, count: i32) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::Nbt;
    let item = |slot: i8| {
        Nbt::Compound(
            [
                ("Slot".to_string(), Nbt::Byte(slot)),
                ("id".to_string(), Nbt::String(id.to_string())),
                ("count".to_string(), Nbt::Int(count)),
            ]
            .into_iter()
            .collect(),
        )
    };
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![item(0)]))].into_iter().collect())
}

fn dispenser_items(t: &T, at: (i32, i32, i32)) -> Vec<(String, u32)> {
    match t.sim.block_entity(Pos::new(at.0, at.1, at.2)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => {
            inv.items.iter().flatten().map(|s| (s.item.trim_start_matches("minecraft:").to_string(), s.count)).collect()
        }
        _ => Vec::new(),
    }
}

/// A dispenser facing east at (0, 1, 0) holding `item`, with a lever beside it; seed 1.
fn dispenser(item: &str) -> T {
    let mut t = T::new(Wires::Vanilla);
    t.sim.seed(1);
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items(item, 1));
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t
}

/// Runs until `f` holds and gives the number of ticks it took, at most `n`.
fn ticks_until(t: &mut T, n: u64, f: impl Fn(&T) -> bool) -> Option<u64> {
    for k in 1..=n {
        t.sim.run(1);
        if f(t) {
            return Some(k);
        }
    }
    None
}

fn arrows(t: &T) -> Vec<(bool, [f64; 3])> {
    t.sim
        .entities()
        .iter()
        .filter_map(|e| match e.kind {
            EntityKind::Arrow { in_ground, .. } if e.alive => Some((in_ground, e.pos)),
            _ => None,
        })
        .collect()
}

fn noted(t: &T, what: &str) -> bool {
    t.sim.notes().iter().any(|n| n.what.contains(what))
}

/// Worked out with the game's `LegacyRandomSource`, `Vec3`, `AABB.clip` and `Mth`, from the
/// arrow's own seed: it meets the target's west face at (4.0, 1.39285152, 0.61745385), 0.1175 off the
/// middle, for a strength of 12, and rests 0.05 back. `default_projectile.json` starts it 0.7F as a
/// double from the middle of the dispenser, 1.2e-8 less than 0.7.
#[test]
fn a_dispensed_arrow_powers_a_target_by_where_it_hits_for_twenty_ticks() {
    let mut t = dispenser("minecraft:arrow");
    t.place((4, 1, 0), "target");
    t.use_at((0, 1, -1));
    let on = ticks_until(&mut t, 20, |t| t.prop((4, 1, 0), "power") != "0").expect("hit");
    assert_eq!(on, 6);
    assert_eq!(t.prop((4, 1, 0), "power"), "12");
    assert_eq!(arrows(&t), vec![(true, [3.949999999254942, 1.4428515168214344, 0.567453852332471])]);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), Vec::new());
    t.sim.run(19);
    assert_eq!(t.prop((4, 1, 0), "power"), "12");
    t.sim.run(1);
    assert_eq!(t.prop((4, 1, 0), "power"), "0");
    // The arrow stays stuck and does not hit again.
    t.sim.run(100);
    assert_eq!(t.prop((4, 1, 0), "power"), "0");
    assert_eq!(arrows(&t).len(), 1);
}

/// Bamboo stands moved by a hash of its column: at (1, 0) its stalk spans 0.39 to 0.58 across
/// z, in the arrow's way, where at the origin it would span 0.16 to 0.34 and let it by.
#[test]
fn an_arrow_hits_bamboo_where_its_column_moves_it() {
    let mut t = dispenser("minecraft:arrow");
    t.put((1, 1, 0), "bamboo[age=0,leaves=none,stage=0]");
    t.place((4, 1, 0), "target");
    t.put((1, 0, 0), "dirt");
    t.use_at((0, 1, -1));
    t.sim.run(10);
    let a = arrows(&t);
    assert_eq!(a.len(), 1);
    assert!(a[0].0 && a[0].1[0] < 2.0, "{a:?}");
    assert_eq!(t.prop((4, 1, 0), "power"), "0");
}

#[test]
fn a_dispensed_snowball_powers_a_target_for_eight_ticks() {
    let mut t = dispenser("minecraft:snowball");
    t.place((3, 1, 0), "target");
    t.use_at((0, 1, -1));
    ticks_until(&mut t, 20, |t| t.prop((3, 1, 0), "power") != "0").expect("hit");
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::Thrown { .. })));
    t.sim.run(7);
    assert_ne!(t.prop((3, 1, 0), "power"), "0");
    t.sim.run(1);
    assert_eq!(t.prop((3, 1, 0), "power"), "0");
}

#[test]
fn an_arrow_keeps_a_wooden_button_pressed_while_it_is_stuck_in_it() {
    for (button, pressed) in [("oak_button", true), ("stone_button", false)] {
        let mut t = dispenser("minecraft:arrow");
        t.place((4, 1, 0), "stone");
        t.put((3, 1, 0), &format!("{button}[face=wall,facing=west]"));
        t.use_at((0, 1, -1));
        t.sim.run(10);
        assert_eq!(arrows(&t).len(), 1, "{button}");
        assert!(arrows(&t)[0].0, "{button}");
        assert_eq!(t.prop((3, 1, 0), "powered"), pressed.to_string(), "{button}");
        // Past its 30 ticks, the button looks again and finds the arrow still there.
        t.sim.run(200);
        assert_eq!(t.prop((3, 1, 0), "powered"), pressed.to_string(), "{button}");
    }
}

#[test]
fn an_arrow_resting_on_a_wooden_pressure_plate_holds_it_down() {
    let mut t = dispenser("minecraft:arrow");
    t.place((6, 1, 0), "oak_pressure_plate");
    t.use_at((0, 1, -1));
    t.sim.run(12);
    let a = arrows(&t);
    assert_eq!(a.len(), 1);
    assert!(a[0].0 && a[0].1[0] >= 6.0 && a[0].1[0] < 7.0, "{a:?}");
    assert_eq!(t.prop((6, 1, 0), "powered"), "true");
    t.sim.run(100);
    assert_eq!(t.prop((6, 1, 0), "powered"), "true");
}

#[test]
fn a_dispensed_fire_charge_sets_fire_in_front_of_the_block_it_hits() {
    let mut t = dispenser("minecraft:fire_charge");
    t.place((3, 1, 0), "stone");
    t.use_at((0, 1, -1));
    t.sim.run(10);
    assert_eq!(t.name((2, 1, 0)), "fire[age=0,east=false,north=false,south=false,up=false,west=false]");
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::SmallFireball { .. })));
}

#[test]
fn a_dispensed_fire_charge_primes_tnt() {
    let mut t = dispenser("minecraft:fire_charge");
    t.place((3, 1, 0), "tnt");
    t.use_at((0, 1, -1));
    t.sim.run(10);
    assert_eq!(t.name((3, 1, 0)), "air");
    assert!(t.sim.entities().iter().any(|e| matches!(e.kind, EntityKind::PrimedTnt { .. })));
}

#[test]
fn a_dispensed_wind_charge_bursts_on_the_block_it_hits() {
    let mut t = dispenser("minecraft:wind_charge");
    t.place((3, 1, 0), "stone");
    t.use_at((0, 1, -1));
    t.sim.run(10);
    assert!(noted(&t, "an explosion"));
    assert_eq!(t.sim.data().name(t.sim.get(rdk_core::Pos::new(3, 1, 0))), "stone", "a wind charge breaks nothing");
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::WindCharge { .. })));
}

#[test]
fn a_dispensed_firework_flies_out_its_lifetime() {
    let mut t = dispenser("minecraft:firework_rocket");
    t.use_at((0, 1, -1));
    t.sim.run(5);
    let life = t.sim.entities().iter().find_map(|e| match e.kind {
        EntityKind::Firework { lifetime, .. } => Some(lifetime),
        _ => None,
    });
    let lifetime = life.expect("a rocket");
    // Two flights: 20 ticks, and up to 11 more by chance.
    assert!((20..=31).contains(&lifetime), "{lifetime}");
    t.sim.run(40);
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::Firework { .. })));
}

/// `TntBlock.onProjectileHit` with `Projectile.mayInteract`: a burning arrow a mob shot lights
/// TNT only when mobs may grief; one with no owner always does.
#[test]
fn a_mobs_burning_arrow_lights_tnt_only_when_mobs_may_grief() {
    for (griefing, owned, lit) in [(false, false, true), (true, true, true), (false, true, false)] {
        let mut d = GameData::from_json(
            &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json"))
                .unwrap(),
        )
        .unwrap();
        d.settings.game_rules.insert("mob_griefing".into(), griefing.to_string());
        let mut sim = Sim::new(Arc::new(d), Rules::detect(&data()));
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..8 {
            sim.put(Pos::new(x, 0, 0), stone);
        }
        let tnt = sim.data().id_of(&BlockState::parse("tnt").unwrap()).unwrap();
        sim.put(Pos::new(5, 1, 0), tnt);
        let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
        let owner = owned.then(|| sim.summon_mob("skeleton", [-2.5, 1.0, 0.5], &opts).expect("a skeleton"));
        let arrow = rdk_sim::world::Stack { item: "minecraft:arrow".into(), count: 1, max: 64, components: None };
        let a = sim.summon_projectile(arrow, [0.5, 1.5, 0.5], [1.0, 0.0, 0.0], owner).expect("an arrow");
        sim.set_entity_fire(a, 100);
        sim.run(10);
        let primed = sim.entities().iter().any(|e| e.alive && matches!(e.kind, EntityKind::PrimedTnt { .. }));
        assert_eq!(primed, lit, "griefing {griefing}, owned {owned}");
        let name = sim.data().name(sim.get(Pos::new(5, 1, 0))).to_string();
        assert_eq!(name.starts_with("tnt"), !lit, "griefing {griefing}, owned {owned}");
    }
}

/// `Projectile.mayInteract` and `ownerCanBreakBlock`: an arrow with an owner that is no player breaks
/// a chorus flower under `mob_griefing`, whatever its item says; one with no owner breaks it anyway.
#[test]
fn a_mobs_arrow_breaks_a_chorus_flower_only_when_mobs_may_grief() {
    for (owned, can_break, griefing, breaks) in
        [(false, false, false, true), (true, false, true, true), (true, false, false, false), (true, true, false, false)]
    {
        let mut t = T::new(Wires::Vanilla);
        t.put((0, 1, 0), "chorus_flower[age=5]");
        let sim = &mut t.sim;
        if !griefing {
            assert!(sim.run_command(Pos::new(0, 1, 0), "gamerule mob_griefing false").is_empty());
        }
        let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
        let owner = owned.then(|| sim.summon_mob("skeleton", [-2.5, 1.0, 0.5], &opts).expect("a skeleton"));
        let allows = r#"{"minecraft:can_break":{blocks:"minecraft:chorus_flower"}}"#;
        let components = can_break.then(|| allows.to_string());
        let arrow = rdk_sim::world::Stack { item: "minecraft:arrow".into(), count: 1, max: 64, components };
        sim.summon_projectile(arrow, [0.5, 3.0, 0.5], [0.0, -1.0, 0.0], owner).expect("an arrow");
        sim.run(5);
        let gone = sim.data().name(sim.get(Pos::new(0, 1, 0))) == "air";
        assert_eq!(gone, breaks, "owned {owned}, can break {can_break}, griefing {griefing}");
    }
}
