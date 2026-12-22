//! Blocks a player steps on (`Block.stepOn`), and how crouching (`isSteppingCarefully`) keeps
//! magma, redstone ore and turtle eggs from noticing. Expected values are worked out from the
//! game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim};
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

/// A sim with a stone floor at y 0 and `block` at the origin of it, and a player standing on it.
fn on(block: &str, crouching: bool) -> (Sim, u64) {
    on_with(data(), block, crouching)
}

/// [`on`] with game data of its own.
fn on_with(data: Arc<GameData>, block: &str, crouching: bool) -> (Sim, u64) {
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -4..=4 {
        for z in -4..=4 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    let s = data.id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(Pos::new(0, 0, 0), s);
    let top = match block.split('[').next() {
        Some("sculk_shrieker") => 0.5,
        Some("turtle_egg") => 0.4375,
        _ => 1.0,
    };
    let p = sim.add_player([0.5, top, 0.5], &PlayerOptions { crouching, ..Default::default() });
    (sim, p)
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the player").health
}

fn name(sim: &Sim) -> String {
    sim.data().name(sim.get(Pos::new(0, 0, 0))).to_string()
}

/// `MagmaBlock.stepOn` burns a player standing on it, 1 a hit, but not one crouching.
#[test]
fn magma_burns_a_player_unless_crouching() {
    let (mut sim, p) = on("magma_block", false);
    sim.run(5);
    assert_eq!(health(&sim, p), 19.0);
    let (mut sim, p) = on("magma_block", true);
    sim.run(5);
    assert_eq!(health(&sim, p), 20.0);
}

/// `RedStoneOreBlock.stepOn` lights the ore under a walking player only.
#[test]
fn redstone_ore_lights_under_a_player_unless_crouching() {
    let (mut sim, _) = on("redstone_ore[lit=false]", false);
    sim.run(2);
    assert_eq!(name(&sim), "redstone_ore[lit=true]");
    let (mut sim, _) = on("redstone_ore[lit=false]", true);
    sim.run(2);
    assert_eq!(name(&sim), "redstone_ore[lit=false]");
}

/// `TurtleEggBlock.stepOn` draws 1 in 100 to crack an egg, but not for a crouching player: no
/// draw is made.
#[test]
fn a_crouching_player_leaves_turtle_eggs_alone() {
    let (mut sim, _) = on("turtle_egg[eggs=4,hatch=0]", true);
    sim.run(20);
    assert_eq!(name(&sim), "turtle_egg[eggs=4,hatch=0]");
    assert!(!sim.notes().iter().any(|n| n.what.contains("cracks one")));
    let (mut sim, _) = on("turtle_egg[eggs=4,hatch=0]", false);
    sim.run(2);
    assert!(sim.notes().iter().any(|n| n.what.contains("cracks one")));
}

/// `SculkShriekerBlock.stepOn` shrieks for a player standing on it, crouching or not.
#[test]
fn a_shrieker_shrieks_under_a_player() {
    for crouching in [false, true] {
        let (mut sim, _) = on("sculk_shrieker[can_summon=false,shrieking=false,waterlogged=false]", crouching);
        sim.load_block_entity(Pos::new(0, 0, 0), rdk_core::nbt::from_snbt("{}").unwrap());
        sim.run(2);
        assert!(name(&sim).contains("shrieking=true"), "{crouching}: {}", name(&sim));
    }
}

/// `EyeblossomBlock.entityInside`: an open eyeblossom poisons a bee in it for 25 ticks; a
/// closed one, which bees are not drawn to, does not.
#[test]
fn an_open_eyeblossom_poisons_a_bee() {
    for (block, poisoned) in [("open_eyeblossom", true), ("closed_eyeblossom", false)] {
        let (mut sim, _) = on("stone", false);
        let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
        sim.put(Pos::new(2, 1, 2), s);
        let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
        let b = sim.summon_mob("bee", [2.5, 1.0, 2.5], &opts).expect("a bee");
        sim.run(1);
        let l = sim.living_by_id(b).unwrap();
        assert_eq!(l.has_effect("minecraft:poison"), poisoned, "{block}");
    }
}

/// `WebBlock.entityInside`: a cobweb holds a player to a quarter sideways and a twentieth up
/// and down; with weaving, to a half and a quarter.
#[test]
fn weaving_loosens_a_cobweb() {
    for (weaving, want) in [(false, [0.25, 0.05f32 as f64, 0.25]), (true, [0.5, 0.25, 0.5])] {
        let (mut sim, p) = on("stone", false);
        let web = sim.data().id_of(&BlockState::parse("cobweb").unwrap()).unwrap();
        sim.put(Pos::new(0, 1, 0), web);
        if weaving {
            sim.add_effect(p, "minecraft:weaving", 200, 0);
        }
        sim.run(1);
        let e = sim.entities().iter().find(|e| e.uid == p).unwrap();
        assert_eq!(e.stuck_speed_multiplier(), want, "weaving {weaving}");
    }
}

/// `TurtleEggBlock.canDestroyEgg`: a player may crack turtle eggs even when mobs may not grief.
#[test]
fn a_player_cracks_turtle_eggs_without_mob_griefing() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    d.settings.game_rules.insert("mob_griefing".into(), "false".into());
    let (mut sim, _) = on_with(Arc::new(d), "turtle_egg[eggs=4,hatch=0]", false);
    sim.run(2);
    assert!(sim.notes().iter().any(|n| n.what.contains("cracks one")));
}

/// `Player.tick` sets `noPhysics` for a spectator, so it presses no plate
/// (`isAffectedByBlocks`), and a plate's count leaves spectators out (`NO_SPECTATORS`); a
/// survival player presses it.
#[test]
fn a_spectator_presses_no_plate() {
    for (spectator, pressed) in [(true, "false"), (false, "true")] {
        let (mut sim, _) = on("stone", false);
        let plate = sim.data().id_of(&BlockState::parse("stone_pressure_plate").unwrap()).unwrap();
        sim.put(Pos::new(2, 1, 2), plate);
        let opts = PlayerOptions { spectator, ..Default::default() };
        sim.add_player([2.5, 1.0, 2.5], &opts);
        sim.run(2);
        let s = sim.get(Pos::new(2, 1, 2));
        assert_eq!(sim.data().get(s, "powered"), Some(pressed), "spectator {spectator}");
    }
}

/// `Entity.handleOnAboveBubbleColumn`: the server simulates a player's speed too, sunk by 0.005
/// in the water and then lifted by 0.1; `Player.onAboveBubbleColumn` spares one that flies.
#[test]
fn a_bubble_column_lifts_a_player_that_does_not_fly() {
    let (mut sim, _) = on("stone", false);
    let sand = sim.data().id_of(&BlockState::parse("soul_sand").unwrap()).unwrap();
    let column = sim.data().id_of(&BlockState::parse("bubble_column[drag=false]").unwrap()).unwrap();
    sim.put(Pos::new(2, 0, 2), sand);
    sim.put(Pos::new(2, 1, 2), column);
    let creative = PlayerOptions { creative: true, ..Default::default() };
    let p = sim.add_player([2.5, 1.0, 2.5], &creative);
    let flier = sim.add_player([2.5, 1.0, 2.5], &PlayerOptions { flying: true, ..creative });
    sim.run(1);
    let up = |uid: u64| sim.entities().iter().find(|e| e.uid == uid).unwrap().vel[1];
    assert_eq!((up(p), up(flier)), (0.1 - 0.005, 0.0));
}

/// `NetherPortalBlock.getPortalTransitionTime`: a survival player waits the 80 ticks of
/// `players_nether_portal_default_delay` before it goes; a creative one goes at once.
#[test]
fn a_player_waits_in_a_nether_portal() {
    for (creative, gone_by) in [(false, 82), (true, 2)] {
        let (mut sim, _) = on("stone", false);
        let portal = sim.data().id_of(&BlockState::parse("nether_portal[axis=x]").unwrap()).unwrap();
        sim.put(Pos::new(2, 1, 2), portal);
        sim.put(Pos::new(2, 2, 2), portal);
        let opts = PlayerOptions { creative, ..Default::default() };
        let p = sim.add_player([2.5, 1.0, 2.5], &opts);
        let here = |sim: &Sim| sim.entities().iter().any(|e| e.uid == p && e.alive);
        sim.run(gone_by - 2);
        assert!(here(&sim), "creative {creative}: gone too soon");
        sim.run(2);
        assert!(!here(&sim), "creative {creative}: still here");
    }
}

/// `SlimeBlock.fallOn`: a fall onto slime never hurts; with the bounce held back by crouching,
/// it does nothing at all.
#[test]
fn a_crouching_player_is_not_hurt_landing_on_slime() {
    for (block, hurt) in [("slime_block", false), ("stone", true)] {
        let (mut sim, _) = on(block, true);
        let p = sim.add_player([0.5, 9.0, 0.5], &PlayerOptions { crouching: true, ..Default::default() });
        assert!(sim.walk_player(p, [0.5, 1.0, 0.5], true));
        assert_eq!(health(&sim, p) < 20.0, hurt, "{block}");
    }
}

/// `TurtleEggBlock.fallOn` spares the eggs only from the `Zombie` classes, so a zombie horse, in
/// `#zombies` but no `Zombie`, cracks one of three times it lands on them.
#[test]
fn a_zombie_horse_landing_on_turtle_eggs_cracks_them() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let mut d = GameData::from_json(&std::fs::read_to_string(path).expect("game data")).expect("game data");
    d.settings.game_rules.insert("mob_griefing".into(), "true".into());
    let d = Arc::new(d);
    let mut cracked = 0;
    for seed in 0..40 {
        let (mut sim, p) = on_with(d.clone(), "stone", true);
        sim.move_player(p, [3.5, 1.0, 3.5]);
        sim.seed(seed);
        let at = Pos::new(0, 1, 0);
        let eggs = d.id_of(&BlockState::parse("turtle_egg[eggs=4,hatch=0]").unwrap()).unwrap();
        sim.put(at, eggs);
        let opts = MobOptions { reason: None, no_ai: false, ..Default::default() };
        sim.summon_mob("zombie_horse", [0.5, 3.5, 0.5], &opts).expect("a zombie horse");
        sim.run(10);
        cracked += (sim.get(at) != eggs) as i32;
    }
    assert!(cracked >= 6, "{cracked} of 40");
}
