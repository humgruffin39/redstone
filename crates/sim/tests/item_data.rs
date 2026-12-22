//! What the components of an item do to the entity it places (`EntityType.createDefaultStackConfig`):
//! its name, its custom data and its `entity_data`; and what a named entity drops.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Entity, EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// A stone floor from -8 to 8 at y 0.
fn sim() -> Sim {
    let mut sim = Sim::new(data(), Rules::detect(&data()));
    sim.seed(5);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), "stone");
        }
    }
    sim
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn stack(item: &str, components: &str) -> Stack {
    Stack { item: format!("minecraft:{item}"), count: 1, max: 64, components: Some(components.into()) }
}

/// Uses `held` on the top of the floor, or on the south face of the stone at (0, 2, 0).
fn place(sim: &mut Sim, held: &Stack, face: Dir) -> bool {
    match face {
        Dir::Up => sim.use_item_on(Pos::new(0, 0, 0), held, face, [0.5, 1.0, 0.5], Dir::North),
        _ => sim.use_item_on(Pos::new(0, 2, 0), held, face, [0.5, 2.5, 1.0], Dir::North),
    }
}

fn newest(sim: &Sim) -> &Entity {
    sim.entities().iter().filter(|e| e.alive).max_by_key(|e| e.uid).expect("an entity")
}

fn field(sim: &Sim, uid: u64, key: &str) -> Option<Nbt> {
    match sim.entity_data(uid) {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

fn items(sim: &Sim) -> Vec<(String, Option<Nbt>)> {
    let item = |e: &Entity| match &e.kind {
        EntityKind::Item { stack, .. } if e.alive => {
            Some((stack.item.clone(), stack.components.as_deref().map(|c| from_snbt(c).unwrap())))
        }
        _ => None,
    };
    sim.entities().iter().filter_map(item).collect()
}

fn dispense(sim: &mut Sim, id: &str, components: &str) {
    put(sim, (0, 1, 0), "dispenser[facing=east,triggered=false]");
    let tag = format!("{{Items:[{{Slot:0b,id:\"minecraft:{id}\",count:1,components:{components}}}]}}");
    sim.load_block_entity(Pos::new(0, 1, 0), from_snbt(&tag).unwrap());
    let s = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.place(Pos::new(-1, 1, 0), s).expect("placeable");
    sim.run(5);
}

const NAMED: &str = "\"minecraft:custom_name\":\"Odd\",\"minecraft:custom_data\":{a:1}";

/// Everything placed from an item takes its name and custom data, and gives the name to the item
/// it drops (`VehicleEntity.destroy`, `ArmorStand.brokenByPlayer`, `ItemFrame.getFrameItemStack`,
/// `Painting.dropItem`, `Cushion.dropItem`).
#[test]
fn a_named_item_makes_a_named_entity_that_drops_a_named_item() {
    let kinds = [
        ("minecart", Dir::Up),
        ("armor_stand", Dir::Up),
        ("white_cushion", Dir::Up),
        ("item_frame", Dir::South),
        ("painting", Dir::South),
    ];
    for (item, face) in kinds {
        let mut s = sim();
        put(&mut s, (0, 2, 0), "stone");
        if item == "minecart" {
            put(&mut s, (0, 0, 0), "rail");
        }
        if face == Dir::Up {
            put(&mut s, (0, 2, 0), "air");
        }
        assert!(place(&mut s, &stack(item, &format!("{{{NAMED}}}")), face), "{item}");
        let uid = newest(&s).uid;
        assert_eq!(field(&s, uid, "CustomName"), Some(Nbt::String("Odd".into())), "{item}");
        assert_eq!(field(&s, uid, "data"), Some(from_snbt("{a:1}").unwrap()), "{item}");
        let hitter = s.add_player([2.5, 1.0, 1.5], &Default::default());
        s.run(20);
        if item == "minecart" {
            assert!(s.run_command(Pos::new(0, 1, 0), "damage @e[type=minecart,limit=1] 10 minecraft:generic").is_empty());
        }
        // An armor stand breaks at the second hit within five ticks.
        for _ in 0..2 {
            s.player_attack(hitter, uid);
            s.run(2);
        }
        let name = Some(from_snbt("{\"minecraft:custom_name\":\"Odd\"}").unwrap());
        assert_eq!(items(&s), [(format!("minecraft:{item}"), name)], "{item}");
    }
}

/// `TypedEntityData.loadInto`: the item's `entity_data` goes over what the entity saves, if it
/// names the entity's type.
#[test]
fn the_entity_data_of_an_item_is_loaded_into_what_it_places() {
    for (id, takes) in [("item_frame", true), ("glow_item_frame", false)] {
        let mut s = sim();
        put(&mut s, (0, 2, 0), "stone");
        let held = stack("item_frame", &format!("{{\"minecraft:entity_data\":{{id:\"minecraft:{id}\",Fixed:1b,Invisible:1b}}}}"));
        assert!(place(&mut s, &held, Dir::South));
        let uid = newest(&s).uid;
        assert_eq!(field(&s, uid, "Fixed"), Some(Nbt::Byte(takes.into())), "{id}");
        assert_eq!(s.entities()[0].pos[2], 1.0 + 1.0 / 32.0, "{id}");
    }
    let mut s = sim();
    assert!(place(&mut s, &stack("armor_stand", "{\"minecraft:entity_data\":{id:armor_stand,Small:1b,NoGravity:1b}}"), Dir::Up));
    let uid = newest(&s).uid;
    assert_eq!(field(&s, uid, "Small"), Some(Nbt::Byte(1)));
    assert_eq!(field(&s, uid, "NoGravity"), Some(Nbt::Byte(1)));
}

/// `Painting.applyImplicitComponent`: the variant the item names, in place of the one drawn, and
/// only if it fits.
#[test]
fn a_painting_item_keeps_its_variant() {
    for (variant, fits) in [("minecraft:kebab", true), ("minecraft:pointer", false)] {
        let mut s = sim();
        put(&mut s, (0, 2, 0), "stone");
        let held = stack("painting", &format!("{{\"minecraft:painting/variant\":\"{variant}\"}}"));
        place(&mut s, &held, Dir::South);
        let there: Vec<_> = s.entities().iter().filter(|e| e.alive).map(|e| e.uid).collect();
        assert_eq!(there.len(), usize::from(fits), "{variant}");
        if fits {
            assert_eq!(field(&s, there[0], "variant"), Some(Nbt::String(variant.into())));
        }
    }
}

/// `updateCustomEntityTag` with no user: a dispensed minecart takes the item's data unless only an
/// operator may set it.
#[test]
fn a_dispensed_minecart_takes_its_data_but_not_an_operators() {
    for (item, tag, key, takes) in [
        ("hopper_minecart", "Enabled:0b", "Enabled", true),
        ("command_block_minecart", "Command:\"say a\"", "Command", false),
    ] {
        let mut s = sim();
        put(&mut s, (1, 1, 0), "rail[shape=east_west]");
        dispense(&mut s, item, &format!("{{\"minecraft:entity_data\":{{id:\"minecraft:{item}\",{tag}}}}}"));
        let uid = newest(&s).uid;
        let plain = from_snbt(&format!("{{{tag}}}")).unwrap();
        let Nbt::Compound(plain) = plain else { unreachable!() };
        assert_eq!(field(&s, uid, key).as_ref() == plain.get(key), takes, "{item}");
    }
}

/// `SpawnEggItem.getType` and `spawnMob`: the type and the data come from the egg's
/// `entity_data`.
#[test]
fn a_spawn_egg_makes_what_its_entity_data_says() {
    let mut s = sim();
    let egg = stack("pig_spawn_egg", "{\"minecraft:entity_data\":{id:\"minecraft:cow\",NoAI:1b,Health:3f}}");
    assert!(place(&mut s, &egg, Dir::Up));
    let cow = newest(&s);
    assert!(matches!(&cow.kind, EntityKind::Living(l) if l.id == "minecraft:cow" && l.health == 3.0));
    assert_eq!(field(&s, cow.uid, "NoAI"), Some(Nbt::Byte(1)));
}

/// `SpawnEggItem.useOn` on a spawner: an operator's egg gives all its `entity_data`, another's only
/// its type.
#[test]
fn an_operators_egg_gives_a_spawner_its_data() {
    for block in ["spawner", "trial_spawner"] {
        for operator in [true, false] {
            let mut s = sim();
            put(&mut s, (0, 1, 0), block);
            let egg = stack("pig_spawn_egg", "{\"minecraft:entity_data\":{id:\"minecraft:cow\",Health:3f}}");
            let opts = PlayerOptions { main_hand: Some(egg), ..Default::default() };
            let p = s.add_player([2.5, 1.0, 0.5], &opts);
            s.living_by_id_mut(p).unwrap().player.as_mut().unwrap().operator = operator;
            let at = Pos::new(0, 1, 0);
            assert!(s.player_use_item_on(p, Slot::MainHand, at, Dir::East, [1.0, 1.5, 0.5]).consumes_action());
            let from = if block == "spawner" { "SpawnData.entity" } else { "normal_config.spawn_potentials[0].data.entity" };
            let said = s.run_command(at, &format!("data modify storage rdk:s got set from block 0 1 0 {from}"));
            assert!(said.is_empty(), "{block}: {said:?}");
            let got = rdk_core::nbt::path(s.command_storage("rdk:s").unwrap(), &["got"]).cloned();
            let want = if operator { "{id:\"minecraft:cow\",Health:3f}" } else { "{id:\"minecraft:cow\"}" };
            assert_eq!(got, Some(from_snbt(want).unwrap()), "{block} {operator}");
        }
    }
}

/// `BlockEntity.applyComponentsFromItemStack`: a hopper and a skull keep a name in their own tag, a
/// statue among the components it does not read; each drops it again.
#[test]
fn a_named_block_keeps_its_name_where_the_game_does() {
    for (item, path) in [
        ("hopper", "CustomName"),
        ("player_head", "custom_name"),
        ("copper_golem_statue", "components.minecraft:custom_name"),
    ] {
        let mut s = sim();
        assert!(place(&mut s, &stack(item, "{\"minecraft:custom_name\":\"Odd\"}"), Dir::Up));
        let at = Pos::new(0, 1, 0);
        let said = s.run_command(at, &format!("data modify storage rdk:s got set from block 0 1 0 {path}"));
        assert!(said.is_empty(), "{item}: {said:?}");
        let got = rdk_core::nbt::path(s.command_storage("rdk:s").unwrap(), &["got"]).cloned();
        assert_eq!(got, Some(Nbt::String("Odd".into())), "{item}");
        s.run_command(at, "setblock 0 1 0 air destroy");
        let dropped = items(&s);
        let name = dropped[0].1.as_ref().and_then(|c| rdk_core::nbt::path(c, &["minecraft:custom_name"]));
        assert_eq!(name, Some(&Nbt::String("Odd".into())), "{item}");
    }
}

/// `MobBucketItem.spawn` goes through `createDefaultStackConfig`: `entity_data` as well as the name.
#[test]
fn a_mob_bucket_gives_its_entity_data() {
    let mut s = sim();
    let bucket =
        stack("cod_bucket", "{\"minecraft:custom_name\":\"Coddy\",\"minecraft:entity_data\":{id:\"minecraft:cod\",Tags:[\"t\"]}}");
    let p = s.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(bucket), ..Default::default() });
    s.set_player_rotation(p, 90.0, 50.0);
    s.run(1);
    assert!(s.player_use_item(p, Slot::MainHand).consumes_action());
    let cod = s.entities().iter().find(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:cod")).unwrap();
    assert_eq!(cod.tags, ["t"]);
    assert_eq!(field(&s, cod.uid, "CustomName"), Some(Nbt::String("Coddy".into())));
}

/// `ConversionType` gives the new mob the old one's `lastHurtByPlayerMemoryTime`, by which it drops
/// experience, but not its `remainingFireTicks`.
#[test]
fn a_converted_mob_keeps_who_hurt_it_but_not_its_fire() {
    let mut s = sim();
    let tag = from_snbt("{id:zombie_villager,ConversionTime:1,Fire:200s,NoAI:1b}").unwrap();
    s.load_entity(&tag, Some([0.5, 1.0, 0.5])).unwrap();
    s.set_clock(18000);
    s.run(3);
    let villager = newest(&s);
    assert!(matches!(&villager.kind, EntityKind::Living(l) if l.id == "minecraft:villager"));
    assert_eq!(field(&s, villager.uid, "Fire"), Some(Nbt::Short(0)));

    for (time, orbs) in [(90, true), (0, false)] {
        let mut s = sim();
        s.set_clock(18000);
        for y in 1..=3 {
            put(&mut s, (0, y, 0), "water");
        }
        let tag = format!("{{id:zombie,DrownedConversionTime:1,last_hurt_by_player_memory_time:{time}}}");
        s.load_entity(&from_snbt(&tag).unwrap(), Some([0.5, 1.0, 0.5])).unwrap();
        s.run(3);
        let drowned = newest(&s);
        assert!(matches!(&drowned.kind, EntityKind::Living(l) if l.id == "minecraft:drowned"));
        let uid = drowned.uid;
        s.damage_entity(uid, "minecraft:generic", 100.0);
        assert_eq!(s.entities().iter().any(|e| matches!(e.kind, EntityKind::ExperienceOrb { .. })), orbs, "{time}");
    }
}

/// `ConversionType.convertCommon`: the name, the custom data and the tags go on to the new mob.
#[test]
fn a_pig_struck_by_lightning_keeps_its_name_and_tags() {
    let mut s = sim();
    let pig = from_snbt("{id:pig,CustomName:\"Odd\",data:{a:1},Tags:[\"t\"],NoAI:1b}").unwrap();
    s.load_entity(&pig, Some([0.5, 1.0, 0.5])).unwrap();
    s.summon_lightning([0.5, 1.0, 0.5], false);
    s.run(3);
    let new = s.entities().iter().find(|e| e.alive && matches!(&e.kind, EntityKind::Living(_))).unwrap();
    assert!(matches!(&new.kind, EntityKind::Living(l) if l.id == "minecraft:zombified_piglin"));
    assert_eq!(new.tags, ["t"]);
    assert_eq!(field(&s, new.uid, "CustomName"), Some(Nbt::String("Odd".into())));
    assert_eq!(field(&s, new.uid, "data"), Some(from_snbt("{a:1}").unwrap()));
}

/// `LightningBoltPredicate`: `entity_struck` asks for any living thing the bolt has hit.
#[test]
fn a_condition_can_ask_what_lightning_struck() {
    let mut s = sim();
    s.summon_mob("minecraft:cow", [1.5, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    let bolt = s.summon_lightning([0.5, 1.0, 0.5], false);
    s.run(1);
    for (id, struck) in [("cow", true), ("pig", false)] {
        let test = format!(
            "{{type:\"entity_properties\",entity:\"this\",predicate:{{\"type_specific/lightning\":{{entity_struck:{{\"entity_type\":\"minecraft:{id}\"}}}}}}}}"
        );
        let errors = s.run_command(Pos::new(0, 1, 0), &format!("execute as @e[type=lightning_bolt] if predicate {test} run tag @s add {id}"));
        assert!(errors.is_empty(), "{errors:?}");
        let tags = &s.entities().iter().find(|e| e.uid == bolt).unwrap().tags;
        assert_eq!(tags.iter().any(|t| t == id), struck, "{id}");
    }
}
