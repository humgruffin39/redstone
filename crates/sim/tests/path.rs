//! Mob pathfinding: the path types of blocks, and the node lists the game's A* gives walkers,
//! swimmers and flyers in small worlds, worked out by following the game's code.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::path::{
    EvaluatorKind, NavKind, Navigation, NodeEvaluator, Path, PathMob, PathType, path_type_from_state, path_type_static,
};
use rdk_sim::{LegacyRandom, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(read_data())).clone()
}

fn read_data() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

struct T {
    sim: Sim,
    random: LegacyRandom,
}

impl T {
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        T { sim, random: LegacyRandom::new(42) }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// Fills the box from `a` to `b` with a block.
    fn fill(&mut self, a: (i32, i32, i32), b: (i32, i32, i32), text: &str) {
        for x in a.0..=b.0 {
            for y in a.1..=b.1 {
                for z in a.2..=b.2 {
                    self.put((x, y, z), text);
                }
            }
        }
    }

    /// A stone floor at y = 0 over the given x and z, with nothing around it.
    fn island(&mut self, x: (i32, i32), z: (i32, i32)) {
        self.fill((x.0, 0, z.0), (x.1, 0, z.1), "minecraft:stone");
    }

    fn path(&mut self, nav: &mut Navigation, mob: &mut PathMob, to: (i32, i32, i32)) -> Option<Path> {
        nav.create_path(&self.sim, mob, &mut self.random, Pos::new(to.0, to.1, to.2), 0)
    }

    fn state_type(&self, at: (i32, i32, i32)) -> PathType {
        path_type_from_state(&self.sim, Pos::new(at.0, at.1, at.2))
    }

    fn statik(&self, at: (i32, i32, i32)) -> PathType {
        path_type_static(&self.sim, Pos::new(at.0, at.1, at.2))
    }
}

/// A zombie-sized walker standing at the bottom centre of a block.
fn walker(x: i32, y: i32, z: i32) -> PathMob {
    PathMob::new([x as f64 + 0.5, y as f64, z as f64 + 0.5], 0.6, 1.95)
}

fn nodes(p: &Path) -> Vec<(i32, i32, i32)> {
    p.positions().into_iter().map(|p| (p.x, p.y, p.z)).collect()
}

#[test]
fn blocks_have_the_games_path_types() {
    use PathType::*;
    let mut t = T::new();
    let cases = [
        ("minecraft:stone", Blocked),
        ("minecraft:air", Open),
        ("minecraft:honey_block", Sticky),
        ("minecraft:powder_snow", PowderSnow),
        ("minecraft:fire", Fire),
        ("minecraft:magma_block", Fire),
        ("minecraft:campfire[lit=true]", Fire),
        ("minecraft:campfire[lit=false]", Blocked),
        ("minecraft:lava", Lava),
        ("minecraft:water", Water),
        ("minecraft:cactus", Damaging),
        ("minecraft:sweet_berry_bush", Damaging),
        ("minecraft:wither_rose", DamageCautious),
        ("minecraft:pointed_dripstone", DamageCautious),
        ("minecraft:cocoa", AvoidInAir),
        ("minecraft:rail", Rail),
        ("minecraft:powered_rail", Rail),
        ("minecraft:oak_trapdoor", DropDown),
        ("minecraft:iron_trapdoor[open=true]", DropDown),
        ("minecraft:lily_pad", DropDown),
        ("minecraft:big_dripleaf", DropDown),
        ("minecraft:oak_leaves", Leaves),
        ("minecraft:oak_fence", Fence),
        ("minecraft:cobblestone_wall", Fence),
        ("minecraft:oak_fence_gate", Fence),
        ("minecraft:oak_fence_gate[open=true]", Open),
        ("minecraft:oak_door", DoorWoodClosed),
        ("minecraft:iron_door", DoorIronClosed),
        ("minecraft:oak_door[open=true]", DoorOpen),
        ("minecraft:snow[layers=4]", Open),
        ("minecraft:snow[layers=5]", Blocked),
        ("minecraft:oak_slab", Blocked),
        ("minecraft:oak_slab[waterlogged=true]", Blocked),
        ("minecraft:oak_stairs", Blocked),
        ("minecraft:white_carpet", Open),
        ("minecraft:short_grass", Open),
        ("minecraft:chest", Blocked),
        ("minecraft:seagrass", Water),
        ("minecraft:cauldron", Blocked),
    ];
    for (i, (block, want)) in cases.iter().enumerate() {
        let at = (i as i32 * 4, 10, 0);
        t.put(at, block);
        assert_eq!(t.state_type(at), *want, "{block}");
    }
}

/// `PathType.values()` in order, each asked for its tag (`isForState`): a block in several has the
/// type that comes first, and a tag goes before the block's fluid, fire and shape.
#[test]
fn block_tags_give_the_path_types() {
    let mut d = read_data();
    let mut tag = |id: &str, tags: &[&str]| {
        let k = d.block_index(id).unwrap() as usize;
        d.blocks[k].tags.extend(tags.iter().map(|t| format!("minecraft:pathfinding/{t}")));
    };
    tag("minecraft:stone", &["damage_cautious"]);
    tag("minecraft:honey_block", &["leaves", "avoid_in_air"]);
    tag("minecraft:lava", &["rails"]);
    tag("minecraft:oak_door", &["sticky"]);
    let rules = Rules::detect(&d);
    let mut t = T { sim: Sim::new(Arc::new(d), rules), random: LegacyRandom::new(1) };
    for (x, block, want) in [
        (0, "minecraft:stone", PathType::DamageCautious),
        (4, "minecraft:honey_block", PathType::Leaves),
        (8, "minecraft:lava", PathType::Rail),
        (12, "minecraft:oak_door", PathType::Sticky),
    ] {
        t.put((x, 10, 0), block);
        assert_eq!(t.state_type((x, 10, 0)), want, "{block}");
    }
}

#[test]
fn air_takes_its_type_from_the_ground_and_what_is_near() {
    use PathType::*;
    let mut t = T::new();
    let ground = [
        ("minecraft:stone", Walkable),
        ("minecraft:honey_block", Sticky),
        ("minecraft:powder_snow", OnTopOfPowderSnow),
        ("minecraft:magma_block", Fire),
        ("minecraft:cactus", Damaging),
        ("minecraft:oak_trapdoor", OnTopOfDropDown),
        ("minecraft:water", Open),
        ("minecraft:lava", Open),
        ("minecraft:oak_fence", Walkable),
        ("minecraft:air", Open),
    ];
    for (i, (block, want)) in ground.iter().enumerate() {
        let x = i as i32 * 4;
        t.put((x, 9, 0), block);
        assert_eq!(t.statik((x, 10, 0)), *want, "air over {block}");
        assert_eq!(t.statik((x, 9, 0)), t.state_type((x, 9, 0)), "{block} itself");
    }
    // Ground next to danger, one block off in any direction but straight up or down.
    let near = [
        ("minecraft:lava", FireInNeighbor),
        ("minecraft:fire", FireInNeighbor),
        ("minecraft:cactus", DamagingInNeighbor),
        ("minecraft:water", WaterBorder),
        ("minecraft:wither_rose", DamageCautious),
    ];
    for (i, (block, want)) in near.iter().enumerate() {
        let x = i as i32 * 4;
        t.put((x, 19, 0), "minecraft:stone");
        t.put((x + 1, 21, 1), block);
        assert_eq!(t.statik((x, 20, 0)), *want, "ground near {block}");
    }
    // Something directly above does not count.
    t.put((60, 19, 0), "minecraft:stone");
    t.put((60, 21, 0), "minecraft:lava");
    assert_eq!(t.statik((60, 20, 0)), Walkable);
}

#[test]
fn the_level_cache_follows_blocks_put_in_place() {
    let mut t = T::new();
    t.put((0, 0, 0), "minecraft:stone");
    assert_eq!(t.statik((0, 1, 0)), PathType::Walkable);
    t.put((0, 0, 0), "minecraft:honey_block");
    assert_eq!(t.statik((0, 1, 0)), PathType::Sticky);
}

#[test]
fn a_walker_goes_straight_along_open_ground() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 6));
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("a path");
    assert!(p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0)]);
    assert_eq!(p.target(), Pos::new(4, 1, 0));
    assert!(p.nodes.iter().all(|n| n.path_type == PathType::Walkable));
}

#[test]
fn a_walker_cuts_diagonally_across_open_ground() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 10));
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (3, 1, 3)).expect("a path");
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 1), (2, 1, 2), (3, 1, 3)]);
}

#[test]
fn a_walker_steps_up_a_block_and_down_again() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 6));
    // A one-block step across the whole way at x = 2.
    t.fill((2, 1, -6), (2, 1, 6), "minecraft:stone");
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("a path");
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0), (2, 2, 0), (3, 1, 0), (4, 1, 0)]);
}

#[test]
fn a_walker_follows_a_winding_corridor() {
    let mut t = T::new();
    t.island((-3, 7), (-3, 5));
    // Walls three high everywhere but the corridor.
    let corridor = [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (3, 2), (4, 2)];
    for x in -1..=5 {
        for z in -1..=3 {
            if !corridor.contains(&(x, z)) {
                t.fill((x, 1, z), (x, 3, z), "minecraft:stone");
            }
        }
    }
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 2)).expect("a path");
    assert!(p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0), (2, 1, 0), (2, 1, 1), (2, 1, 2), (3, 1, 2), (4, 1, 2)]);
}

#[test]
fn a_fence_stops_a_walker_that_cannot_jump_it() {
    let mut t = T::new();
    t.island((-3, 6), (-3, 3));
    t.fill((2, 1, -3), (2, 1, 3), "minecraft:oak_fence");
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("the path nearest");
    assert!(!p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0)]);
    assert_eq!(p.dist_to_target(), 3.0);
    // Allowed over fences, a mob still cannot jump the post's 1.5 blocks.
    nav.set_can_walk_over_fences(true);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("the path nearest");
    assert!(!p.can_reach());
    // The fence is a fence to the mob's whole box.
    let eval = &nav.finder.evaluator;
    assert_eq!(eval.path_type_of_mob(&t.sim, &mob, Pos::new(2, 1, 0)), PathType::Fence);
}

#[test]
fn rails_block_a_walker_not_on_a_rail() {
    let mut t = T::new();
    t.island((-3, 6), (-3, 3));
    t.fill((2, 1, -3), (2, 1, 3), "minecraft:rail[shape=north_south]");
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let eval = nav.finder.evaluator.clone();
    assert_eq!(eval.path_type_of_mob(&t.sim, &mob, Pos::new(2, 1, 0)), PathType::UnpassableRail);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("the path nearest");
    assert!(!p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0)]);
    // A mob standing on the rails may follow them.
    let on = walker(2, 1, 0);
    assert_eq!(eval.path_type_of_mob(&t.sim, &on, Pos::new(2, 1, 1)), PathType::Rail);
}

/// A wall three high across an island at x = 2, with a door in it at z = 0.
fn walled(t: &mut T, door: &str) {
    t.island((-3, 6), (-3, 3));
    t.fill((2, 1, -3), (2, 3, 3), "minecraft:stone");
    t.put((2, 1, 0), &format!("{door},half=lower]"));
    t.put((2, 2, 0), &format!("{door},half=upper]"));
}

#[test]
fn doors_let_through_the_mobs_that_open_them() {
    let through = vec![(0, 1, 0), (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 0)];
    let nearest = vec![(0, 1, 0), (1, 1, 0)];
    for (door, opens, passes, want) in [
        ("minecraft:oak_door[facing=east", false, true, &nearest),
        ("minecraft:oak_door[facing=east", true, true, &through),
        ("minecraft:oak_door[facing=east", true, false, &nearest),
        ("minecraft:iron_door[facing=east", true, true, &nearest),
        ("minecraft:oak_door[facing=east,open=true", false, true, &through),
        ("minecraft:oak_door[facing=east,open=true", false, false, &nearest),
    ] {
        let mut t = T::new();
        walled(&mut t, door);
        let mut mob = walker(0, 1, 0);
        let mut nav = Navigation::new(NavKind::Ground, &mob);
        nav.set_can_open_doors(opens);
        nav.finder.evaluator.can_pass_doors = passes;
        let p = t.path(&mut nav, &mut mob, (4, 1, 0)).expect("a path");
        assert_eq!(&nodes(&p), want, "{door}] opens {opens} passes {passes}");
        assert_eq!(p.can_reach(), want.len() == 5);
    }
}

#[test]
fn a_fish_swims_straight_through_water_and_not_onto_land() {
    let mut t = T::new();
    t.fill((-2, 0, -3), (8, 0, 3), "minecraft:stone");
    t.fill((-1, 1, -2), (7, 3, 2), "minecraft:water");
    // A cod: 0.5 by 0.3, and free in water as `WaterAnimal` sets.
    let mut mob = PathMob::new([0.5, 1.5, 0.5], 0.5, 0.3);
    mob.in_water = true;
    mob.set_malus(PathType::Water, 0.0);
    let mut nav = Navigation::new(NavKind::WaterBound { allow_breaching: false }, &mob);
    let p = t.path(&mut nav, &mut mob, (5, 2, 0)).expect("a path");
    assert!(p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 2, 0), (1, 2, 0), (2, 2, 0), (3, 2, 0), (4, 2, 0), (5, 2, 0)]);
    // The swimmer's start node is never typed; the rest are water.
    assert!(p.nodes[1..].iter().all(|n| n.path_type == PathType::Water));
    // The top layer of water, under air, is a breach a cod does not take.
    let eval = &nav.finder.evaluator;
    assert_eq!(eval.path_type(&t.sim, &mob, Pos::new(0, 4, 0)), PathType::Breach);
    assert_eq!(eval.path_type(&t.sim, &mob, Pos::new(0, 3, 0)), PathType::Water);
    let p = t.path(&mut nav, &mut mob, (0, 5, 0)).expect("the path nearest");
    assert!(!p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 2, 0), (0, 3, 0)]);
}

#[test]
fn a_flyer_crosses_a_gap_a_walker_cannot() {
    let mut t = T::new();
    t.island((-1, 1), (-2, 2));
    t.island((5, 7), (-2, 2));
    let mut mob = walker(0, 1, 0);
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (6, 1, 0)).expect("the path nearest");
    assert!(!p.can_reach());
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0)]);

    let mut bird = PathMob::new([0.5, 5.0, 0.5], 0.5, 0.9);
    bird.on_ground = false;
    let mut nav = Navigation::new(NavKind::Flying, &bird);
    let p = t.path(&mut nav, &mut bird, (6, 5, 0)).expect("a path");
    assert!(p.can_reach());
    assert_eq!(nodes(&p), (0..=6).map(|x| (x, 5, 0)).collect::<Vec<_>>());
    assert!(p.nodes.iter().all(|n| n.path_type == PathType::Open));
    // To a flyer the air just over the ground is walkable, and just over the gap open.
    let eval = &nav.finder.evaluator;
    assert_eq!(eval.path_type(&t.sim, &bird, Pos::new(0, 1, 0)), PathType::Walkable);
    assert_eq!(eval.path_type(&t.sim, &bird, Pos::new(3, 1, 0)), PathType::Open);
}

#[test]
fn a_flyer_climbs_diagonally_through_open_air() {
    let mut t = T::new();
    let mut bird = PathMob::new([0.5, 10.0, 0.5], 0.5, 0.9);
    bird.on_ground = false;
    let mut nav = Navigation::new(NavKind::Flying, &bird);
    let p = t.path(&mut nav, &mut bird, (3, 13, 3)).expect("a path");
    assert_eq!(nodes(&p), vec![(0, 10, 0), (1, 11, 1), (2, 12, 2), (3, 13, 3)]);
}

#[test]
fn an_amphibious_search_frees_water_and_restores_the_rest() {
    let mut t = T::new();
    t.island((-3, 6), (-3, 3));
    let mut mob = walker(0, 1, 0);
    mob.set_malus(PathType::Walkable, 2.0);
    let mut nav = Navigation::new(NavKind::Amphibious, &mob);
    let p = t.path(&mut nav, &mut mob, (2, 1, 0)).expect("a path");
    assert_eq!(nodes(&p), vec![(0, 1, 0), (1, 1, 0), (2, 1, 0)]);
    assert_eq!(mob.get_malus(PathType::Water), 0.0);
    assert_eq!(mob.get_malus(PathType::Walkable), 2.0);
    assert_eq!(mob.get_malus(PathType::WaterBorder), 8.0);
}

#[test]
fn following_a_path_aims_at_each_node_in_turn() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 6));
    let mut mob = walker(0, 1, 0);
    mob.speed = 0.25;
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0));
    assert!(nav.move_to_path(&t.sim, &mob, p, 1.0));
    // Standing on the first node, the mob moves on to the second at once.
    let w = nav.tick(&t.sim, &mut mob, &mut t.random).expect("somewhere to go");
    assert_eq!((w.x, w.y, w.z, w.speed), (1.5, 1.0, 0.5, 1.0));
    assert_eq!(nav.path().unwrap().next_node_index(), 1);
    // Still a third of a block short of the next node's centre, it keeps aiming at it.
    mob.pos = [1.0, 1.0, 0.5];
    let w = nav.tick(&t.sim, &mut mob, &mut t.random).expect("somewhere to go");
    assert_eq!((w.x, w.z), (1.5, 0.5));
    // Within 0.45 of it, it aims at the one after.
    mob.pos = [1.1, 1.0, 0.5];
    let w = nav.tick(&t.sim, &mut mob, &mut t.random).expect("somewhere to go");
    assert_eq!((w.x, w.z), (2.5, 0.5));
    assert!(nav.is_in_progress());
}

/// `PathNavigation.moveTo` restarts the stuck check only for another path: sent the same way again
/// and again, a mob that stays put loses its path when 100 ticks have gone (`doStuckDetection`).
#[test]
fn a_mob_sent_the_same_way_again_is_still_found_stuck() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 6));
    let mut mob = walker(0, 1, 0);
    mob.speed = 0.25;
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    // The first tick moves on to the second node, which starts the check at tick 1.
    for tick in 1..=101 {
        let p = t.path(&mut nav, &mut mob, (4, 1, 0));
        assert!(nav.move_to_path(&t.sim, &mob, p, 1.0));
        nav.tick(&t.sim, &mut mob, &mut t.random);
        assert!(!nav.is_done(), "tick {tick}");
    }
    let p = t.path(&mut nav, &mut mob, (4, 1, 0));
    assert!(nav.move_to_path(&t.sim, &mob, p, 1.0));
    nav.tick(&t.sim, &mut mob, &mut t.random);
    assert!(nav.is_done() && nav.is_stuck());
}

/// `PathNavigation.advancePath` starts the stuck check over at each node.
#[test]
fn a_mob_that_reaches_a_node_is_not_stuck() {
    let mut t = T::new();
    t.island((-6, 10), (-6, 6));
    let mut mob = walker(0, 1, 0);
    mob.speed = 0.25;
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0));
    assert!(nav.move_to_path(&t.sim, &mob, p, 1.0));
    for _ in 0..90 {
        nav.tick(&t.sim, &mut mob, &mut t.random);
    }
    mob.pos = [1.1, 1.0, 0.5];
    for _ in 91..=191 {
        nav.tick(&t.sim, &mut mob, &mut t.random);
    }
    assert!(!nav.is_done());
    nav.tick(&t.sim, &mut mob, &mut t.random);
    assert!(nav.is_done() && nav.is_stuck());
}

#[test]
fn evaluators_differ_only_in_their_kind() {
    let e = NodeEvaluator::new(EvaluatorKind::Walk);
    assert!(e.can_pass_doors && !e.can_open_doors && !e.can_float && !e.can_walk_over_fences);
}

/// `PathNavigation.recomputePath` calls `createPath(targetPos, reachRange)`, which
/// `GroundPathNavigation` overrides to head for the surface of the column.
#[test]
fn a_recomputed_path_heads_for_the_ground_that_is_there_now() {
    let mut t = T::new();
    t.fill((-6, -1, -6), (10, 0, 6), "minecraft:stone");
    let mut mob = walker(0, 1, 0);
    mob.on_ground = true;
    mob.speed = 0.25;
    let mut nav = Navigation::new(NavKind::Ground, &mob);
    let p = t.path(&mut nav, &mut mob, (4, 1, 0));
    assert!(nav.move_to_path(&t.sim, &mob, p, 1.0));
    t.fill((3, 0, -1), (5, 0, 1), "minecraft:air");
    t.sim.run(30);
    nav.recompute_path(&t.sim, &mut mob, &mut t.random);
    assert_eq!(nav.path().expect("a path").target(), Pos::new(4, 0, 0));
}
