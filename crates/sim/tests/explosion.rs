//! TNT and explosions, checked against the game's own classes where the numbers are exact: the
//! reference values in `data/explosion_rays.txt` come from a copy of
//! `ServerExplosion.calculateExplodedPositions` and `getSeenPercent` run on the game's classes
//! (`Blocks`, `BlockGetter.clip`, `HashSet<BlockPos>`, `Util.shuffle`, `LegacyRandomSource`), and
//! the tosses and fuses from `PrimedTnt` with a `LegacyRandomSource` of a known seed.

use rdk_core::data::{GameData, StateId, flags};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{EntityKind, NoteKind, Rules, Sim};
use std::sync::{Arc, OnceLock};

/// `Block.getExplosionResistance` and `isSolidRender` of the blocks these tests use, as the game
/// gives them, for game data dumped before it held them.
const RESISTANCE: &[(&str, f32, bool)] = &[
    ("minecraft:stone", 6.0, true),
    ("minecraft:dirt", 0.5, true),
    ("minecraft:obsidian", 1200.0, true),
    ("minecraft:water", 100.0, false),
    ("minecraft:tnt", 0.0, true),
    ("minecraft:respawn_anchor", 1200.0, true),
    ("minecraft:redstone_block", 6.0, true),
    ("minecraft:dispenser", 3.5, true),
    ("minecraft:lever", 0.5, false),
];

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut data = GameData::from_json(&text).expect("game data");
        for &(id, resistance, solid) in RESISTANCE {
            let b = data.block_index(id).expect(id) as usize;
            if data.blocks[b].resistance == 0.0 {
                data.blocks[b].resistance = resistance;
            }
            if solid {
                let (first, n) = (data.blocks[b].first_state, data.blocks[b].state_count);
                for s in first..first + n {
                    data.states[s as usize].flags |= flags::SOLID_RENDER;
                }
            }
        }
        Arc::new(data)
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A world with no random ticks, so that only what is tested draws from `Level.random`, and a
    /// stone floor at and below y 0.
    fn new() -> T {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = 0;
        let mut t = T { sim: Sim::new(data(), rules) };
        for x in -10..=10 {
            for z in -10..=10 {
                for y in -8..=0 {
                    t.put((x, y, z), "stone");
                }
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

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    /// The primed TNT alive, as (position, speed, fuse).
    fn tnt(&self) -> Vec<([f64; 3], [f64; 3], i32)> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter_map(|e| match e.kind {
                EntityKind::PrimedTnt { fuse, .. } => Some((e.pos, e.vel, fuse)),
                _ => None,
            })
            .collect()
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

/// The reference file: the blown positions in the game's order, then each TNT block's toss and
/// fuse as `wasExploded` draws them, then the exposures.
struct Rays {
    blown: Vec<Pos>,
    tnt: Vec<(Pos, f64, f64, i32)>,
    seen_tnt: f32,
}

fn rays() -> Rays {
    let text = include_str!("data/explosion_rays.txt");
    let mut r = Rays { blown: Vec::new(), tnt: Vec::new(), seen_tnt: 0.0 };
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let int = |i: usize| f[i].parse::<i32>().unwrap();
        match f[0] {
            "blown" | "next" => {}
            "tnt" => {
                let bits = |i: usize| f64::from_bits(f[i].parse::<i64>().unwrap() as u64);
                r.tnt.push((Pos::new(int(1), int(2), int(3)), bits(4), bits(5), int(6)));
            }
            "seen" if f[1] == "tnt" => r.seen_tnt = f32::from_bits(f[2].parse::<u32>().unwrap()),
            "seen" => {}
            _ => r.blown.push(Pos::new(int(0), int(1), int(2))),
        }
    }
    r
}

/// The world of the reference: a stone floor, obsidian, a water source and a stone block near
/// the TNT, and two TNT blocks in reach.
fn reference_world() -> T {
    let mut t = T::new();
    t.put((2, 1, 0), "obsidian");
    t.put((-2, 1, 0), "water[level=0]");
    t.put((0, 1, 2), "stone");
    t.put((1, 1, -1), "tnt[unstable=false]");
    t.put((-1, 2, 0), "tnt[unstable=false]");
    t
}

#[test]
fn powered_tnt_is_tossed_as_the_game_draws_and_keeps_an_eighty_tick_fuse() {
    // Seeds and tosses from `new PrimedTnt` on a `LegacyRandomSource`.
    let toss =
        [(1i64, 4581380272902167743i64, 4567673846488077946i64), (12345, -4643418829673749696, 4578602789275953751)];
    for (seed, vx, vz) in toss {
        let mut t = T::new();
        t.put((0, 1, 0), "tnt[unstable=false]");
        t.sim.seed_level_random(seed);
        t.place((1, 1, 0), "redstone_block");
        assert_eq!(t.name((0, 1, 0)), "air", "primed TNT leaves its block");
        let tnt = t.tnt();
        assert_eq!(tnt.len(), 1);
        let (pos, vel, fuse) = tnt[0];
        assert_eq!(pos, [0.5, 1.0, 0.5]);
        assert_eq!(vel, [f64::from_bits(vx as u64), 0.2f32 as f64, f64::from_bits(vz as u64)], "seed {seed}");
        assert_eq!(fuse, 80);
    }
}

#[test]
fn primed_tnt_falls_with_drag_and_stops_on_the_ground() {
    let mut t = T::new();
    t.sim.summon_tnt([0.5, 3.0, 0.5], [0.0, 0.0, 0.0], 80, 1);
    t.sim.run(1);
    // `applyGravity`, the move, then the drag of `getAirDrag`.
    let dy = -0.04 * 0.98f32 as f64;
    assert_eq!(t.tnt()[0].0, [0.5, 3.0 - 0.04, 0.5]);
    assert_eq!(t.tnt()[0].1, [0.0, dy, 0.0]);
    assert_eq!(t.tnt()[0].2, 79);
    t.sim.run(20);
    let (pos, vel, fuse) = t.tnt()[0];
    assert_eq!(pos[1], 1.0, "on the floor");
    assert_eq!(vel, [0.0, 0.0, 0.0]);
    assert_eq!(fuse, 59);
}

#[test]
fn an_explosion_breaks_the_blocks_its_rays_reach_in_the_game_s_shuffled_order() {
    let r = rays();
    let mut t = reference_world();
    t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0, 0.0, 0.0], 1, 1);
    t.sim.seed_level_random(12345);
    t.sim.run(1);
    for p in &r.blown {
        assert!(t.sim.data().states[t.sim.get(*p) as usize].has(flags::AIR), "{p:?} is blown");
    }
    assert_eq!(t.name((2, 1, 0)), "obsidian");
    // Drops come in the shuffled order; TNT drops nothing and air is skipped.
    let expected: Vec<Pos> = r.blown.iter().copied().filter(|p| p.y <= 0 || *p == Pos::new(0, 1, 2)).collect();
    let dropped: Vec<Pos> = t.sim.take_dropped().into_iter().map(|d| d.pos).collect();
    assert_eq!(dropped, expected);
    // Each TNT block caught is lit with a short fuse, in the same order, from the same generator.
    let tnt = t.tnt();
    assert_eq!(tnt.len(), r.tnt.len());
    for ((pos, vel, fuse), (at, vx, vz, f)) in tnt.iter().zip(&r.tnt) {
        assert_eq!(*pos, [at.x as f64 + 0.5, at.y as f64, at.z as f64 + 0.5]);
        assert_eq!(*vel, [*vx, 0.2f32 as f64, *vz]);
        assert_eq!(*fuse, *f);
    }
    assert!(t.sim.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("an explosion")));
}

#[test]
fn the_push_on_primed_tnt_follows_how_much_of_it_the_centre_sees() {
    let r = rays();
    let mut t = reference_world();
    // The second TNT ticks first and comes to rest; then the first explodes.
    t.sim.summon_tnt([1.3, 1.0, 2.6], [0.0, 0.0, 0.0], 100, 1);
    t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0, 0.0, 0.0], 1, 2);
    t.sim.run(1);
    let center = [0.5, 1.0 + 0.98f32 as f64 * 0.0625, 0.5];
    let pushed = t.tnt().into_iter().find(|e| e.2 == 99).expect("the second TNT");
    let d = [1.3 - center[0], 1.0 - center[1], 2.6 - center[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dist = len / 8.0;
    let power = (1.0 - dist) * r.seen_tnt as f64;
    assert!(r.seen_tnt > 0.5 && r.seen_tnt < 0.6, "the stone block hides part of it");
    assert_eq!(pushed.1, [d[0] / len * power, d[1] / len * power, d[2] / len * power]);
}

#[test]
fn tnt_in_water_breaks_nothing() {
    let mut t = T::new();
    for x in -1..=1 {
        for z in -1..=1 {
            t.put((x, 1, z), "water[level=0]");
            t.put((x, 2, z), "water[level=0]");
        }
    }
    t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0, 0.0, 0.0], 1, 1);
    t.sim.run(1);
    assert!(t.tnt().is_empty());
    assert_eq!(t.name((0, 0, 0)), "stone");
    assert_eq!(t.name((0, 1, 0)), "water[level=0]");
    assert!(t.sim.take_dropped().is_empty());
}

/// TNT no player lit gives no experience, so a blown ore draws nothing; an infested block still
/// lets out its silverfish.
#[test]
fn blown_infested_stone_lets_out_a_silverfish_and_ores_give_no_experience() {
    let run = |ore: &str| {
        let mut t = T::new();
        t.put((1, 1, 0), "infested_stone");
        t.put((-1, 1, 0), ore);
        t.put((0, 1, -2), "tnt[unstable=false]");
        t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0, 0.0, 0.0], 1, 1);
        t.sim.seed_level_random(7);
        t.sim.run(1);
        assert_eq!(t.name((1, 1, 0)), "air");
        assert_eq!(t.name((-1, 1, 0)), "air");
        let notes: Vec<String> = t.sim.notes().iter().map(|n| n.what.clone()).collect();
        let silverfish =
            t.sim.entities().iter().any(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:silverfish"));
        assert!(silverfish, "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("experience")), "{notes:?}");
        t.tnt()
    };
    // The TNT the blast catches is tossed by the same draws as beside gold ore, as hard, whose
    // experience is a constant 0.
    let tossed = run("lapis_ore");
    assert_eq!(tossed.len(), 1);
    assert_eq!(tossed, run("gold_ore"));
}

#[test]
fn an_explosion_destroys_items_unless_they_resist_it() {
    let mut t = T::new();
    t.sim.summon_item([0.5, 1.0, 2.5], [0.0, 0.0, 0.0], "minecraft:stone", 1, 10);
    t.sim.summon_item([0.5, 1.0, -1.5], [0.0, 0.0, 0.0], "minecraft:nether_star", 1, 11);
    t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0, 0.0, 0.0], 1, 1);
    t.sim.run(1);
    let left: Vec<(String, [f64; 3])> = t
        .sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            // The floor the blast breaks drops too; only the two thrown in count here.
            EntityKind::Item { stack, .. } if ["minecraft:stone", "minecraft:nether_star"].contains(&stack.item.as_str()) => {
                Some((stack.item.clone(), e.vel))
            }
            _ => None,
        })
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].0, "minecraft:nether_star");
    assert!(left[0].1[2] < -0.3, "and it is blown away from the centre: {:?}", left[0].1);
}

#[test]
fn a_lever_lights_tnt_that_blows_up_eighty_ticks_later_and_sets_off_its_neighbour() {
    let mut t = T::new();
    t.put((0, 1, 0), "tnt[unstable=false]");
    t.put((3, 1, 0), "tnt[unstable=false]");
    t.place((0, 1, 1), "lever[face=floor,facing=south]");
    assert!(t.sim.use_block(Pos::new(0, 1, 1), Dir::North));
    assert_eq!(t.tnt().len(), 1);
    t.sim.run(79);
    assert_eq!(t.tnt().len(), 1);
    assert_eq!(t.name((0, 0, 0)), "stone");
    t.sim.run(1);
    assert_eq!(t.name((3, 1, 0)), "air", "the neighbour is lit");
    let tnt = t.tnt();
    assert_eq!(tnt.len(), 1);
    assert!((10..30).contains(&tnt[0].2), "with a short fuse: {}", tnt[0].2);
    assert!(t.sim.notes().iter().any(|n| n.what.contains("fuse drawn by chance")));
}

#[test]
fn a_dispenser_fires_primed_tnt_in_front() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:tnt", 2));
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    assert!(t.sim.use_block(Pos::new(0, 1, -1), Dir::North));
    t.sim.run(5);
    let tnt = t.tnt();
    assert_eq!(tnt.len(), 1);
    // Fired in the fourth tick's block ticks, it burns in that tick's entity pass and the next.
    assert_eq!(tnt[0].2, 80 - 2);
    assert!((1.0..2.0).contains(&tnt[0].0[0]) && (0.0..1.0).contains(&tnt[0].0[2]), "in front: {:?}", tnt[0].0);
    match t.sim.block_entity(Pos::new(0, 1, 0)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => {
            assert_eq!(inv.items.iter().flatten().map(|s| s.count).sum::<u32>(), 1);
        }
        _ => panic!("no dispenser"),
    }
}

#[test]
fn a_charged_respawn_anchor_blows_up_with_fire_outside_the_nether() {
    let mut t = T::new();
    t.put((0, 1, 0), "respawn_anchor[charges=1]");
    t.sim.seed(3);
    assert!(t.sim.use_block(Pos::new(0, 1, 0), Dir::North));
    let fires =
        (-6..=6).flat_map(|x| (-6..=6).map(move |z| (x, 1, z))).filter(|&p| t.name(p).starts_with("fire")).count();
    assert!(fires > 0, "some places catch fire");
    assert!(t.name((0, 0, 0)) != "stone", "the floor under it breaks");
}

/// `Level.getEntities(source, box)` leaves out spectators, so an explosion that hurts and pushes a
/// player in survival does neither to a spectator in the same place.
#[test]
fn an_explosion_passes_spectators_by() {
    for spectator in [false, true] {
        let mut t = T::new();
        t.put((0, 1, 0), "tnt[unstable=false]");
        let options = rdk_sim::PlayerOptions { spectator, ..Default::default() };
        let p = t.sim.add_player([6.5, 1.0, 0.5], &options);
        t.sim.set(Pos::new(0, 1, 1), t.s("redstone_block"));
        assert_eq!(t.tnt().len(), 1);
        t.sim.run(79);
        let speed = |t: &T| t.sim.entities().iter().find(|e| e.uid == p).unwrap().vel[0];
        assert_eq!((t.sim.living_by_id(p).unwrap().health, speed(&t)), (20.0, 0.0));
        t.sim.run(1);
        assert!(t.tnt().is_empty());
        assert_eq!(t.sim.living_by_id(p).unwrap().health < 20.0, !spectator);
        assert_eq!(speed(&t) > 0.0, !spectator, "{}", speed(&t));
    }
}
