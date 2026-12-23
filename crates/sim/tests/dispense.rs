//! Dispensers and droppers as lists of behaviours (`DispenseBehavior.dispense`). Expected results and
//! draws are worked out from the game's Java and its `dispense_behavior` data.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::{Data, Stack};
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

const AT: Pos = Pos { x: 0, y: 1, z: 0 };
const FRONT: Pos = Pos { x: 1, y: 1, z: 0 };
const BEHIND: Pos = Pos { x: -1, y: 1, z: 0 };
const SENSOR: Pos = Pos { x: 0, y: 3, z: 0 };
const SEED: i64 = 42;

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

/// A stone floor at y 0 and nothing over it.
fn sim() -> Sim {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data(), rules);
    sim.seed(1);
    for x in -4..=4 {
        for z in -4..=4 {
            put(&mut sim, Pos::new(x, 0, z), "stone");
        }
    }
    sim
}

fn put(sim: &mut Sim, at: Pos, text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at, s);
}

fn run(sim: &mut Sim, command: &str) {
    let errors = sim.run_command(AT, command);
    assert!(errors.is_empty(), "{command}: {errors:?}");
}

/// `block` at [`AT`] facing east with `item` in its first slot fires once. The redstone block that
/// powers it comes and goes by command, which no sculk sensor hears.
fn fire(sim: &mut Sim, block: &str, item: &str) {
    put(sim, BEHIND, "air");
    put(sim, AT, &format!("{block}[facing=east,triggered=false]"));
    let items = if item.is_empty() { "{Items:[]}".to_string() } else { format!("{{Items:[{{Slot:0b,{item}}}]}}") };
    sim.load_block_entity(AT, from_snbt(&items).unwrap());
    run(sim, "setblock -1 1 0 redstone_block");
    assert!(name(sim, BEHIND).starts_with("redstone_block"));
    sim.run(5);
}

fn name(sim: &Sim, at: Pos) -> String {
    sim.data().name(sim.get(at)).to_string()
}

/// What the first slot holds.
fn left(sim: &Sim, at: Pos) -> Option<Stack> {
    match sim.block_entity(at).map(|b| &b.data) {
        Some(Data::Container(inv)) => inv.items[0].clone(),
        _ => None,
    }
}

fn left_is(sim: &Sim, item: &str, count: u32) -> bool {
    left(sim, AT).is_some_and(|s| s.item == format!("minecraft:{item}") && s.count == count)
}

fn loose(sim: &Sim) -> usize {
    sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::Item { .. })).count()
}

fn cube(sim: &mut Sim) -> u64 {
    let still = MobOptions { no_ai: true, ..Default::default() };
    sim.summon_mob("minecraft:sulfur_cube", [1.5, 1.0, 0.5], &still).expect("a sulfur cube")
}

fn swallowed(sim: &Sim, cube: u64) -> Option<String> {
    let body = &sim.living_by_id(cube).expect("the cube").equipment[Slot::Body as usize];
    body.as_ref().map(|s| s.item.clone())
}

/// How often the level's generator was drawn from since it was seeded with [`SEED`].
fn draws(sim: &Sim) -> usize {
    let next = |mut r: LegacyRandom| [r.next_float(), r.next_float(), r.next_float()];
    let mut fresh = LegacyRandom::new(SEED);
    (0..200)
        .find(|_| {
            let same = next(fresh.clone()) == next(sim.level_random());
            if !same {
                fresh.next_float();
            }
            same
        })
        .expect("a place in the sequence")
}

/// `IgniteDispenseBehavior`: with nothing to light it fails, and flint and steel does not wear.
#[test]
fn flint_and_steel_does_not_wear_with_nothing_to_light() {
    let mut sim = sim();
    put(&mut sim, FRONT, "stone");
    fire(&mut sim, "dispenser", "id:flint_and_steel,count:1");
    assert_eq!(left(&sim, AT).expect("the flint and steel").components, None);
}

/// `tryIgniteExplosiveEntities` gives what `primeTime` does: a cube with TNT that may not explode is not
/// lit, and the block it stands in is set on fire.
#[test]
fn flint_and_steel_passes_over_a_sulfur_cube_it_cannot_light() {
    for explodes in [true, false] {
        let mut sim = sim();
        if !explodes {
            run(&mut sim, "gamerule tnt_explodes false");
        }
        let cube = cube(&mut sim);
        fire(&mut sim, "dispenser", "id:tnt,count:1");
        assert_eq!(swallowed(&sim, cube).as_deref(), Some("minecraft:tnt"));
        fire(&mut sim, "dispenser", "id:flint_and_steel,count:1");
        assert_eq!(name(&sim, FRONT).starts_with("fire"), !explodes, "{}", name(&sim, FRONT));
    }
}

/// `carved_pumpkin.json` and `glowstone.json` try `equip_sulfur_cube` before what comes last.
#[test]
fn a_sulfur_cube_swallows_a_carved_pumpkin_and_glowstone() {
    for item in ["carved_pumpkin", "glowstone"] {
        let mut sim = sim();
        let cube = cube(&mut sim);
        fire(&mut sim, "dispenser", &format!("id:{item},count:2"));
        assert_eq!(swallowed(&sim, cube), Some(format!("minecraft:{item}")));
        assert!(left_is(&sim, item, 1));
    }
}

/// `tnt.json`: the sulfur cube comes before `spawn_tnt`, which alone asks `tnt_explodes`.
#[test]
fn a_sulfur_cube_swallows_tnt_that_may_not_explode() {
    let mut sim = sim();
    run(&mut sim, "gamerule tnt_explodes false");
    let swallower = cube(&mut sim);
    fire(&mut sim, "dispenser", "id:tnt,count:2");
    assert_eq!(swallowed(&sim, swallower).as_deref(), Some("minecraft:tnt"));
    assert!(left_is(&sim, "tnt", 1));
    // It has one, so the next stays where it is.
    fire(&mut sim, "dispenser", "id:tnt,count:1");
    assert!(left_is(&sim, "tnt", 1));
}

/// `ChargeRespawnAnchorDispenseBehavior`: a full anchor stops the behaviours after it.
#[test]
fn a_full_respawn_anchor_keeps_glowstone_in_the_dispenser() {
    let mut sim = sim();
    put(&mut sim, FRONT, "respawn_anchor[charges=4]");
    fire(&mut sim, "dispenser", "id:glowstone,count:1");
    assert!(left_is(&sim, "glowstone", 1));
    assert_eq!(loose(&sim), 0);
}

/// `DispenserBlock.getDispenseMethods` goes by the stack's own `dispense_behavior`: the name of a
/// list, a list written out, or none.
#[test]
fn a_stacks_own_behaviours_replace_its_items() {
    let own = |behavior: &str| format!("id:stone,count:2,components:{{{behavior}}}");
    let mut placed = sim();
    fire(&mut placed, "dispenser", &own("\"minecraft:dispense_behavior\":\"minecraft:shulker_box\""));
    assert_eq!(name(&placed, FRONT), "stone");
    assert!(left_is(&placed, "stone", 1));
    // No behaviour does anything with a block in the way.
    fire(&mut placed, "dispenser", &own("\"minecraft:dispense_behavior\":\"minecraft:shulker_box\""));
    assert!(left_is(&placed, "stone", 2));

    let mut thrown = sim();
    let list = "\"minecraft:dispense_behavior\":[{type:\"minecraft:shear\"},{type:\"minecraft:drop_item\"}]";
    fire(&mut thrown, "dispenser", &own(list));
    assert_eq!((loose(&thrown), left_is(&thrown, "stone", 1)), (1, true));

    let mut kept = sim();
    fire(&mut kept, "dispenser", &own("\"!minecraft:dispense_behavior\":{}"));
    assert_eq!((loose(&kept), left_is(&kept, "stone", 2)), (0, true));
}

/// `DirectionalPlaceContext.getHorizontalDirection` is the dispenser's own way.
#[test]
fn a_placed_block_faces_as_the_dispenser_does() {
    let mut sim = sim();
    fire(&mut sim, "dispenser", "id:furnace,count:1,components:{\"minecraft:dispense_behavior\":\"minecraft:shulker_box\"}");
    assert_eq!(name(&sim, FRONT), "furnace[facing=west,lit=false]");
}

/// `AbstractMinecart.createMinecart` and `PlaceBoatDispenseBehavior` go by the `entity_data`.
#[test]
fn a_dispensed_vehicle_is_of_the_type_its_entity_data_names() {
    let mut sim = sim();
    put(&mut sim, FRONT, "rail[shape=east_west]");
    fire(&mut sim, "dispenser", "id:minecart,count:1,components:{\"minecraft:entity_data\":{id:\"minecraft:hopper_minecart\"}}");
    let kinds: Vec<_> = sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Minecart(c) => Some(c.kind),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [rdk_sim::CartKind::Hopper]);
    // A pig is no minecart, so the item is thrown.
    let mut sim = self::sim();
    put(&mut sim, FRONT, "rail[shape=east_west]");
    fire(&mut sim, "dispenser", "id:minecart,count:1,components:{\"minecraft:entity_data\":{id:\"minecraft:pig\"}}");
    assert_eq!(loose(&sim), 1);
}

/// `DispenserBlock.dispenseFrom`, which droppers share: an empty one gives a `block_activate`.
#[test]
fn an_empty_dropper_is_heard() {
    let mut sim = sim();
    put(&mut sim, SENSOR, "sculk_sensor");
    fire(&mut sim, "dropper", "");
    assert!(heard(&mut sim));
}

/// `InsertIntoContainerDispenseBehavior`: a full container keeps the item from being thrown.
#[test]
fn a_dropper_throws_nothing_at_a_full_container() {
    let mut sim = sim();
    put(&mut sim, FRONT, "hopper[facing=down,enabled=false]");
    let full: Vec<String> = (0..5).map(|i| format!("{{Slot:{i}b,id:stone,count:64}}")).collect();
    sim.load_block_entity(FRONT, from_snbt(&format!("{{Items:[{}]}}", full.join(","))).unwrap());
    fire(&mut sim, "dropper", "id:dirt,count:2");
    assert_eq!((loose(&sim), left_is(&sim, "dirt", 2)), (0, true));
}

fn heard(sim: &mut Sim) -> bool {
    (0..10).any(|_| {
        sim.run(1);
        name(sim, SENSOR).contains("sculk_sensor_phase=active")
    })
}

/// `BlockTransformer.transformBlock` of `honeycomb.json` gives a `block_change`, keeps the properties
/// of the block, and leaves a copper door to its other half.
#[test]
fn dispensed_honeycomb_waxes_with_a_game_event() {
    let mut sim = sim();
    put(&mut sim, SENSOR, "sculk_sensor");
    put(&mut sim, FRONT, "exposed_copper_door[facing=east,half=lower,hinge=right,open=true,powered=false]");
    let above = Pos::new(1, 2, 0);
    put(&mut sim, above, "exposed_copper_door[facing=east,half=upper,hinge=right,open=true,powered=false]");
    fire(&mut sim, "dispenser", "id:honeycomb,count:2");
    assert_eq!(name(&sim, FRONT), "waxed_exposed_copper_door[facing=east,half=lower,hinge=right,open=true,powered=false]");
    assert!(left_is(&sim, "honeycomb", 1));
    assert!(heard(&mut sim));
}

/// The draws of the level's generator: one for the slot (`getRandomSlot`), those of the behaviour, and
/// those of its sound, whose volume and pitch `ShootProjectileDispenseBehavior` samples.
#[test]
fn a_dispenser_draws_for_the_sounds_it_makes() {
    // `FireChargeItem.asProjectile` draws three triangles of two doubles, each two steps.
    let charge = 3 * 2 * 2;
    let cases = [
        // `trapezoid` samples two floats and `uniform` one; a constant none.
        ("fire_charge", 1 + charge + 2),
        ("wind_charge", 1 + charge + 1),
        ("firework_rocket", 1),
        ("snowball", 1),
        ("ice_ball", 1),
        // `FlintAndSteelItem.playSound`.
        ("flint_and_steel", 1 + 1),
    ];
    for (item, want) in cases {
        let mut sim = sim();
        if item == "flint_and_steel" {
            put(&mut sim, FRONT, "candle[candles=1,lit=false,waterlogged=false]");
        }
        sim.seed_level_random(SEED);
        fire(&mut sim, "dispenser", &format!("id:{item},count:1"));
        assert_eq!(draws(&sim), want, "{item}");
    }
}

/// `EquipChestBehavior` draws the pitch of the sound the donkey makes, two floats.
#[test]
fn a_chest_put_on_a_donkey_draws_its_pitch() {
    let mut sim = sim();
    let still = MobOptions { no_ai: true, ..Default::default() };
    let donkey = sim.summon_mob("minecraft:donkey", [1.5, 1.0, 0.5], &still).expect("a donkey");
    sim.run(1);
    run(&mut sim, "data merge entity @e[type=donkey,limit=1] {Tame:1b}");
    sim.seed_level_random(SEED);
    fire(&mut sim, "dispenser", "id:chest,count:1");
    assert!(left(&sim, AT).is_none() && sim.living_by_id(donkey).is_some());
    assert_eq!(draws(&sim), 1 + 2);
}

/// `thrown_potion.json`, which bottles o' enchanting have as well: a quarter faster than a snowball.
#[test]
fn a_dispensed_bottle_o_enchanting_flies_as_a_potion_does() {
    let speed = |item: &str| {
        let mut sim = sim();
        run(&mut sim, "setblock 0 1 0 dispenser[facing=up]");
        sim.load_block_entity(AT, from_snbt(&format!("{{Items:[{{Slot:0b,id:{item},count:1}}]}}")).unwrap());
        run(&mut sim, "setblock -1 1 0 redstone_block");
        sim.run(4);
        let shot = sim.entities().iter().find(|e| e.alive && matches!(e.kind, EntityKind::Thrown { .. })).expect("a shot");
        shot.vel[1]
    };
    assert!(speed("experience_bottle") > 1.15, "{}", speed("experience_bottle"));
    assert!(speed("snowball") < 1.15, "{}", speed("snowball"));
    assert!((speed("ice_ball") - speed("snowball")).abs() < 0.1, "{}", speed("ice_ball"));
}
