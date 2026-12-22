//! Structure blocks: what they save and place, turned and mirrored, and entities loaded from
//! saved data. Expected values are worked out from `StructureTemplate`, `StructureBlockEntity`
//! and `Entity.load`.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path, to_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Data;
use rdk_sim::{LegacyRandom, PlayerOptions, Rules, Sim, Slot, StructureUpdate, UseResult};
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

fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    sim
}

fn at(p: (i32, i32, i32)) -> Pos {
    Pos::new(p.0, p.1, p.2)
}

fn put(sim: &mut Sim, p: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at(p), s);
}

fn state(sim: &Sim, p: (i32, i32, i32)) -> String {
    sim.data().to_state(sim.get(at(p))).to_string().trim_start_matches("minecraft:").to_string()
}

fn prop(sim: &Sim, p: (i32, i32, i32), k: &str) -> String {
    sim.data().get(sim.get(at(p)), k).unwrap_or("none").to_string()
}

fn snbt(s: &str) -> Nbt {
    from_snbt(s).unwrap()
}

/// A structure block at `p` with these fields, set off by a redstone block under it.
fn trigger(sim: &mut Sim, p: (i32, i32, i32), fields: &str) {
    put(sim, p, "structure_block[mode=load]");
    sim.load_block_entity(at(p), snbt(fields));
    let s = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.set(at((p.0, p.1 - 1, p.2)), s);
}

/// Saves the box of `size` from (0, 1, 0) as `name`.
fn save(sim: &mut Sim, name: &str, size: (i32, i32, i32), more: &str) {
    let (x, y, z) = size;
    let f = format!("{{mode:\"SAVE\",name:\"{name}\",posX:0,posY:-9,posZ:0,sizeX:{x},sizeY:{y},sizeZ:{z}{more}}}");
    trigger(sim, (0, 10, 0), &f);
}

/// Loads `name` with its corner at (20, 1, 0).
fn load(sim: &mut Sim, name: &str, more: &str) {
    let f = format!("{{mode:\"LOAD\",name:\"{name}\",posX:0,posY:-9,posZ:0{more}}}");
    trigger(sim, (20, 10, 0), &f);
}

#[test]
fn a_structure_is_saved_and_placed_again_with_what_it_holds() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "stone");
    put(&mut sim, (1, 1, 0), "barrel[facing=up]");
    sim.load_block_entity(at((1, 1, 0)), snbt(r#"{Items:[{Slot:3b,id:"minecraft:diamond",count:5}]}"#));
    put(&mut sim, (2, 1, 0), "structure_void");
    put(&mut sim, (22, 1, 0), "dirt");
    save(&mut sim, "house", (3, 1, 1), "");
    load(&mut sim, "house", "");
    assert_eq!(state(&sim, (20, 1, 0)), "stone");
    assert_eq!(state(&sim, (21, 1, 0)), "barrel[facing=up,open=false]");
    let Some(Data::Container(inv)) = sim.block_entity(at((21, 1, 0))).map(|b| &b.data) else { panic!("no container") };
    assert_eq!(inv.items[3].as_ref().map(|s| (s.item.as_str(), s.count)), Some(("minecraft:diamond", 5)));
    assert_eq!(state(&sim, (22, 1, 0)), "dirt", "a structure void is left out");
    // `loadStructureInfo` takes the size over, and an author that was never set is empty.
    let be = sim.block_entity(at((20, 10, 0))).unwrap().nbt.clone().unwrap();
    assert_eq!(path(&be, &["sizeX"]), Some(&Nbt::Int(3)));
    assert_eq!(path(&be, &["author"]), Some(&Nbt::String(String::new())));
}

/// `Rotation.CLOCKWISE_90` sends (x, z) to (-z, x) and turns every facing.
#[test]
fn a_structure_is_placed_turned() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "observer[facing=north]");
    put(&mut sim, (2, 1, 1), "hopper[facing=west]");
    save(&mut sim, "turned", (3, 1, 2), "");
    load(&mut sim, "turned", ",rotation:\"CLOCKWISE_90\"");
    assert_eq!(prop(&sim, (20, 1, 0), "facing"), "east");
    assert_eq!(prop(&sim, (19, 1, 2), "facing"), "north");
}

/// `ChestBlock.mirror` keeps `type`, `DoorBlock.mirror` always changes the hinge, `AnvilBlock`
/// has no `mirror`, and `StairBlock.mirror` keeps an inner corner from front to back.
#[test]
fn blocks_mirror_as_their_classes_do() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "trapped_chest[facing=east,type=left]");
    put(&mut sim, (0, 1, 1), "anvil[facing=east]");
    put(&mut sim, (0, 1, 3), "oak_stairs[facing=east,shape=inner_left]");
    put(&mut sim, (0, 1, 5), "oak_stairs[facing=east,shape=outer_left]");
    put(&mut sim, (0, 1, 7), "iron_door[facing=north,half=lower,hinge=left]");
    put(&mut sim, (0, 2, 7), "iron_door[facing=north,half=upper,hinge=left]");
    save(&mut sim, "mirrored", (1, 2, 8), "");
    // Strict, so that the blocks keep the shapes they are placed with.
    load(&mut sim, "mirrored", ",mirror:\"FRONT_BACK\",strict:1b");
    assert_eq!((prop(&sim, (20, 1, 0), "facing"), prop(&sim, (20, 1, 0), "type")), ("west".into(), "left".into()));
    assert_eq!(prop(&sim, (20, 1, 1), "facing"), "east");
    assert_eq!((prop(&sim, (20, 1, 3), "facing"), prop(&sim, (20, 1, 3), "shape")), ("west".into(), "inner_left".into()));
    assert_eq!(prop(&sim, (20, 1, 5), "shape"), "outer_right");
    assert_eq!((prop(&sim, (20, 1, 7), "facing"), prop(&sim, (20, 1, 7), "hinge")), ("north".into(), "right".into()));
}

/// `BlockRotProcessor`: with one generator, first the palette's draw, then one float a block,
/// whole blocks before the others, from the bottom up, x before z.
#[test]
fn integrity_leaves_out_the_blocks_its_seed_draws() {
    let mut sim = sim();
    for x in 0..4 {
        for y in 1..4 {
            for z in 0..4 {
                put(&mut sim, (x, y, z), if x == 2 { "glass_pane" } else { "stone" });
            }
        }
    }
    save(&mut sim, "ruin", (4, 3, 4), "");
    load(&mut sim, "ruin", ",integrity:0.4f,seed:77L,strict:1b");
    let mut r = LegacyRandom::new(77);
    r.next_int(1);
    let mut order: Vec<(bool, i32, i32, i32)> = Vec::new();
    for y in 1..4 {
        for x in 0..4 {
            for z in 0..4 {
                order.push((x == 2, y, x, z));
            }
        }
    }
    order.sort();
    let mut kept = 0;
    for (_, y, x, z) in order {
        let stays = r.next_float() <= 0.4;
        kept += stays as i32;
        assert_eq!(state(&sim, (20 + x, y, z)) != "air", stays, "at {x} {y} {z}");
    }
    assert!(kept > 5 && kept < 43);
}

#[test]
fn placed_blocks_join_their_neighbours_unless_strict() {
    for (strict, east) in [("", "true"), (",strict:1b", "false")] {
        let mut sim = sim();
        put(&mut sim, (0, 1, 0), "oak_fence");
        put(&mut sim, (21, 1, 0), "stone");
        save(&mut sim, "fence", (1, 1, 1), "");
        load(&mut sim, "fence", strict);
        assert_eq!(prop(&sim, (20, 1, 0), "east"), east);
    }
}

/// `shouldApplyWaterlogging`: a block placed in a water source takes the water, and one beside a
/// source fills from it.
#[test]
fn placed_blocks_take_the_water_that_was_there() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "oak_slab[type=bottom]");
    put(&mut sim, (1, 1, 0), "oak_slab[type=bottom]");
    save(&mut sim, "slabs", (2, 1, 1), "");
    put(&mut sim, (20, 1, 0), "water[level=0]");
    load(&mut sim, "slabs", ",strict:1b");
    assert_eq!(prop(&sim, (20, 1, 0), "waterlogged"), "true");
    assert_eq!(prop(&sim, (21, 1, 0), "waterlogged"), "true");
}

#[test]
fn entities_are_saved_and_placed_with_their_data_but_not_their_riders() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "stone");
    let cart = sim
        .load_entity(
            &snbt(
                r#"{id:"minecraft:tnt_minecart",fuse:35,Tags:["a","b"],Rotation:[30.0f,0.0f],
                Passengers:[{id:"minecraft:armor_stand",Small:1b}]}"#,
            ),
            Some([1.5, 1.0, 0.25]),
        )
        .unwrap();
    assert_eq!(sim.passengers_of(cart).len(), 1);
    save(&mut sim, "cart", (2, 2, 1), ",ignoreEntities:0b");
    // Mirrored left to right (z to 1 - z) then turned a quarter: (1 - 0.75, 1.5).
    load(&mut sim, "cart", ",ignoreEntities:0b,mirror:\"LEFT_RIGHT\",rotation:\"CLOCKWISE_90\"");
    let new: Vec<u64> = sim.entities().iter().filter(|e| e.pos[0] > 15.0 && e.alive).map(|e| e.uid).collect();
    assert_eq!(new.len(), 1);
    let stands = sim.entities().iter().filter(|e| sim.living_by_id(e.uid).is_some()).count();
    assert_eq!(stands, 1, "EntityType.create makes no passengers");
    let e = sim.entities().iter().find(|e| e.uid == new[0]).unwrap();
    assert_eq!(e.pos, [20.25, 1.0, 1.5]);
    assert_eq!(e.tags, ["a", "b"]);
    let c = sim.minecart_mut(new[0]).unwrap();
    // `rotate` gives 30 + 90 and `mirror` adds 180 - 30 - 30.
    assert_eq!((c.fuse, c.y_rot), (35, 240.0));
}

/// `HangingEntity.rotate`: a frame turns with its wall.
#[test]
fn item_frames_turn_with_the_structure() {
    let mut sim = sim();
    put(&mut sim, (1, 1, 0), "stone");
    let item = sim.held("minecraft:diamond");
    sim.summon_item_frame(false, at((0, 1, 0)), Dir::West, Some(item), 3);
    save(&mut sim, "frame", (2, 1, 1), ",ignoreEntities:0b");
    load(&mut sim, "frame", ",ignoreEntities:0b,rotation:\"CLOCKWISE_180\"");
    let uid = sim.entities().iter().rfind(|e| e.alive).unwrap().uid;
    let a = sim.attached_by_id(uid).unwrap();
    assert_eq!((a.pos, a.facing), (at((20, 1, 0)), Dir::East));
    assert_eq!(state(&sim, (19, 1, 0)), "stone");
}

#[test]
fn the_screen_scans_saves_and_loads() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 5.0, 5.5], &PlayerOptions { creative: true, ..Default::default() });
    for c in [(0, 1, 0), (4, 5, 6)] {
        put(&mut sim, c, "structure_block[mode=corner]");
        sim.load_block_entity(at(c), snbt(r#"{mode:"CORNER",name:"box"}"#));
    }
    put(&mut sim, (1, 2, 1), "gold_block");
    put(&mut sim, (-3, 1, 0), "structure_block[mode=save]");
    let block = at((-3, 1, 0));
    let save = snbt(r#"{mode:"SAVE",name:"box"}"#);
    assert!(!sim.set_structure_block(p, block, &save, StructureUpdate::Scan), "not an operator");
    sim.player_by_id_mut(p).unwrap().operator = true;
    assert!(sim.set_structure_block(p, block, &save, StructureUpdate::Scan));
    let be = sim.block_entity(block).unwrap().nbt.clone().unwrap();
    let get = |k: &str| path(&be, &[k]).cloned();
    assert_eq!((get("posX"), get("posY"), get("posZ")), (Some(Nbt::Int(4)), Some(Nbt::Int(1)), Some(Nbt::Int(1))));
    assert_eq!((get("sizeX"), get("sizeY"), get("sizeZ")), (Some(Nbt::Int(3)), Some(Nbt::Int(3)), Some(Nbt::Int(5))));
    assert!(sim.set_structure_block(p, block, &snbt("{}"), StructureUpdate::Save));

    // The first press of a structure of another size only takes its size over.
    put(&mut sim, (30, 1, 0), "structure_block[mode=load]");
    let (at2, load) = (at((30, 1, 0)), snbt(r#"{mode:"LOAD",name:"box"}"#));
    assert!(!sim.set_structure_block(p, at2, &load, StructureUpdate::Load));
    assert_eq!(state(&sim, (30, 2, 0)), "air");
    assert!(sim.set_structure_block(p, at2, &load, StructureUpdate::Load));
    assert_eq!(state(&sim, (30, 2, 0)), "gold_block");
}

#[test]
fn a_structure_file_is_read_and_written() {
    let mut sim = sim();
    let file = r#"{size:[2,1,1],entities:[],DataVersion:5023,
        palette:[{id:"minecraft:stone"},{id:"minecraft:oak_slab",properties:{type:"top",waterlogged:"false"}}],
        blocks:[{pos:[0,0,0],state:1},{pos:[1,0,0],state:0}]}"#;
    assert!(sim.add_structure("my:slab", &snbt(file)));
    let back = sim.structure("my:slab").unwrap();
    // Whole blocks come first.
    assert_eq!(path(&back, &["blocks"]).map(to_snbt), Some(to_snbt(&snbt("[{pos:[1,0,0],state:0},{pos:[0,0,0],state:1}]"))));
    load(&mut sim, "my:slab", "");
    assert_eq!(state(&sim, (20, 1, 0)), "oak_slab[type=top,waterlogged=false]");
}

/// `Entity.load`: a speed over 10 on an axis is dropped, the rotation is 0 unless saved, a mob is
/// not finalized, and what is not read stays in what is saved.
#[test]
fn an_entity_is_loaded_from_its_data() {
    let mut sim = sim();
    let tag = snbt(
        r#"{id:"minecraft:zombie",Pos:[1.5,2.0,3.5],Motion:[11.0,0.5,-0.25],IsBaby:1b,Health:7.0f,NoAI:1b,
        CustomName:"Bob",data:{x:1},Tags:["t","t"],equipment:{head:{id:"minecraft:iron_helmet",count:1}},
        active_effects:[{id:"minecraft:speed",duration:100,amplifier:1b}]}"#,
    );
    let uid = sim.load_entity(&tag, None).unwrap();
    let e = sim.entities().iter().find(|e| e.uid == uid).unwrap();
    assert_eq!((e.pos, e.vel), ([1.5, 2.0, 3.5], [0.0, 0.5, -0.25]));
    assert_eq!(e.tags, ["t"]);
    let l = sim.living_by_id(uid).unwrap();
    assert_eq!((l.health, l.y_rot, l.effects.len()), (7.0, 0.0, 1));
    assert!(sim.mob_by_id(uid).unwrap().no_ai);
    let back = sim.entity_data(uid).unwrap();
    for k in ["IsBaby", "CustomName", "data", "Health", "NoAI", "Tags"] {
        let want = if k == "Tags" { snbt("[\"t\"]") } else { path(&tag, &[k]).unwrap().clone() };
        assert_eq!(path(&back, &[k]), Some(&want), "{k}");
    }
    // The name alone makes no Johnny of a loaded vindicator: its own key does.
    for (more, saved) in [("", None), (",Johnny:1b", Some(Nbt::Byte(1)))] {
        let tag = format!(r#"{{id:"minecraft:vindicator",CustomName:"Johnny"{more}}}"#);
        let uid = sim.load_entity(&snbt(&tag), Some([5.5, 1.0, 5.5])).unwrap();
        assert!(sim.mob_by_id(uid).unwrap().named);
        assert_eq!(path(&sim.entity_data(uid).unwrap(), &["Johnny"]).cloned(), saved);
    }
    assert!(sim.load_entity(&snbt(r#"{id:"minecraft:item"}"#), None).is_none(), "an item entity needs an item");
}

/// `BaseCommandBlock.save`: `LastExecution` is written unless it is -1, so 0 is kept, and only
/// while `UpdateLastExecution` is on.
#[test]
fn command_blocks_and_their_minecarts_save_when_they_last_ran() {
    let cases = [
        ("LastExecution:0L", Some(0)),
        ("LastExecution:7L", Some(7)),
        ("LastExecution:-5L", Some(-5)),
        ("LastExecution:-1L", None),
        ("Command:\"\"", None),
        ("LastExecution:7L,UpdateLastExecution:0b", None),
    ];
    for (fields, want) in cases {
        let want = want.map(Nbt::Long);
        let mut sim = sim();
        let tag = format!("{{id:\"minecraft:command_block_minecart\",{fields}}}");
        let uid = sim.load_entity(&snbt(&tag), Some([5.5, 1.0, 5.5])).unwrap();
        assert_eq!(path(&sim.entity_data(uid).unwrap(), &["LastExecution"]), want.as_ref(), "minecart {fields}");

        put(&mut sim, (0, 1, 0), "command_block");
        sim.load_block_entity(at((0, 1, 0)), snbt(&format!("{{{fields}}}")));
        save(&mut sim, "command", (1, 1, 1), "");
        let Some(Nbt::Compound(root)) = sim.structure("command") else { panic!("no structure") };
        let Some(Nbt::List(blocks)) = root.get("blocks") else { panic!("no blocks") };
        assert!(path(&blocks[0], &["nbt", "Command"]).is_some());
        assert_eq!(path(&blocks[0], &["nbt", "LastExecution"]), want.as_ref(), "block {fields}");
    }
}

/// `useWithoutItem` of the jigsaw, structure and test blocks: SUCCESS for a creative operator,
/// PASS for anyone else. `StructureBlock.setPlacedBy` keeps the placer's name.
#[test]
fn master_blocks_answer_only_operators() {
    let mut sim = sim();
    put(&mut sim, (3, 0, 0), "stone");
    let item = Some(sim.held("minecraft:structure_block"));
    let opts = PlayerOptions { creative: true, main_hand: item, ..Default::default() };
    let p = sim.add_player([1.5, 1.0, 1.5], &opts);
    sim.set_player_name(p, "Steve");
    for (x, block) in ["jigsaw", "structure_block", "test_block", "test_instance_block"].iter().enumerate() {
        let x = x as i32;
        put(&mut sim, (x, 1, 3), block);
        for (operator, want) in [(false, UseResult::Pass), (true, UseResult::Success)] {
            sim.player_by_id_mut(p).unwrap().operator = operator;
            let hit = [x as f64 + 0.5, 1.5, 3.0];
            let got = sim.player_use_item_on(p, Slot::OffHand, at((x, 1, 3)), Dir::North, hit);
            // The off hand holds nothing, and `useWithoutItem` runs for the main hand alone.
            assert_eq!(got, UseResult::Pass, "{block}");
            sim.set_player_inventory_slot(p, 0, None);
            let got = sim.player_use_item_on(p, Slot::MainHand, at((x, 1, 3)), Dir::North, hit);
            assert_eq!(got, want, "{block}, operator {operator}");
        }
    }
    let item = sim.held("minecraft:structure_block");
    sim.set_player_inventory_slot(p, 0, Some(item));
    sim.player_use_item_on(p, Slot::MainHand, at((3, 0, 0)), Dir::Up, [3.5, 1.0, 0.5]);
    let be = sim.block_entity(at((3, 1, 0))).expect("placed").nbt.clone().unwrap();
    assert_eq!(path(&be, &["author"]), Some(&Nbt::String("Steve".into())));
}

/// `AbstractMinecart.readAdditionalSaveData` reads `HasTicked` into `firstTick`, false without the
/// key: a loaded minecart splashes into water (`updateFluidInteraction`) in its first tick, unless it
/// was saved before it ever ticked. (In lava it breaks in its first tick anyway: `move` and `tick`
/// both let the block hurt it.)
#[test]
fn a_loaded_minecart_splashes_in_its_first_tick() {
    let world = |fluid: &str| {
        let mut sim = sim();
        for p in [(0, 0, 0), (1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1)] {
            put(&mut sim, p, "stone");
        }
        put(&mut sim, (0, 1, 0), fluid);
        put(&mut sim, (3, 1, 0), "sculk_sensor");
        sim
    };
    let get = |sim: &Sim, uid: u64, k: &str| path(&sim.entity_data(uid).unwrap(), &[k]).cloned();
    for (more, first) in [("", false), (",HasTicked:0b", false), (",HasTicked:1b", true)] {
        let tag = snbt(&format!(r#"{{id:"minecraft:minecart"{more}}}"#));
        let mut sim = world("water[level=0]");
        let uid = sim.load_entity(&tag, Some([0.5, 1.0, 0.5])).unwrap();
        assert_eq!(get(&sim, uid, "HasTicked"), Some(Nbt::Byte(first as i8)), "{more}");
        sim.run(1);
        assert_eq!(get(&sim, uid, "HasTicked"), Some(Nbt::Byte(0)));
        sim.run(7);
        assert_eq!(prop(&sim, (3, 1, 0), "sculk_sensor_phase") == "active", !first, "a splash{more}");
    }
    // One just made has not ticked.
    let mut sim = world("air");
    let uid = sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    assert_eq!(get(&sim, uid, "HasTicked"), Some(Nbt::Byte(1)));
}

/// `Projectile.tick`: `gameEvent(PROJECTILE_SHOOT)` in the first tick of one that `HasBeenShot` does
/// not hold for, which a sculk sensor hears, and never again.
#[test]
fn a_loaded_arrow_is_shot_only_once() {
    for shot in [false, true] {
        let mut sim = sim();
        put(&mut sim, (3, 1, 0), "sculk_sensor");
        let tag = format!(r#"{{id:"minecraft:arrow",NoGravity:1b,HasBeenShot:{}b}}"#, shot as i8);
        let uid = sim.load_entity(&snbt(&tag), Some([0.5, 5.0, 0.5])).unwrap();
        let get = |sim: &Sim| path(&sim.entity_data(uid).unwrap(), &["HasBeenShot"]).cloned();
        assert_eq!(get(&sim), Some(Nbt::Byte(shot as i8)));
        sim.run(1);
        assert_eq!(get(&sim), Some(Nbt::Byte(1)));
        sim.run(7);
        assert_eq!(prop(&sim, (3, 1, 0), "sculk_sensor_phase") == "active", !shot);
    }
}

/// `StructureTemplate.placeEntities` turns an entity by `snapTo` and `setYRot` with the sum of
/// `rotate` and `mirror` as it is: 170 and 270 are 440.
#[test]
fn a_placed_entitys_yaw_may_pass_a_turn() {
    let mut sim = sim();
    let tag = snbt(r#"{id:"minecraft:armor_stand",Rotation:[170.0f,120.0f]}"#);
    let uid = sim.load_entity(&tag, Some([0.5, 1.0, 0.5])).unwrap();
    // `Entity.setXRot` keeps the pitch within a quarter turn.
    assert_eq!(path(&sim.entity_data(uid).unwrap(), &["Rotation"]), Some(&snbt("[170.0f,90.0f]")));
    save(&mut sim, "stand", (1, 1, 1), ",ignoreEntities:0b");
    load(&mut sim, "stand", ",ignoreEntities:0b,rotation:\"COUNTERCLOCKWISE_90\"");
    let new = sim.entities().iter().rfind(|e| e.alive).unwrap().uid;
    let l = sim.living_by_id(new).unwrap();
    assert_eq!((l.y_rot, l.y_head_rot, l.x_rot), (440.0, 440.0, 90.0));
}

/// A cushion turns as any entity does, and keeps the block its point is in.
#[test]
fn a_cushion_turns_with_the_structure() {
    let mut sim = sim();
    let tag = snbt(r#"{id:"minecraft:cushion",color:"red",block_pos:[I;0,1,0],Rotation:[90.0f,0.0f]}"#);
    let uid = sim.load_entity(&tag, Some([0.5, 1.0, 0.25])).unwrap();
    assert_eq!(path(&sim.entity_data(uid).unwrap(), &["Rotation"]), Some(&snbt("[90.0f,0.0f]")));
    save(&mut sim, "cushion", (1, 1, 1), ",ignoreEntities:0b");
    load(&mut sim, "cushion", ",ignoreEntities:0b,rotation:\"CLOCKWISE_90\"");
    let e = sim.entities().iter().rfind(|e| e.alive).unwrap();
    let (uid, pos) = (e.uid, e.pos);
    assert_eq!((pos, sim.attached_by_id(uid).unwrap().pos), ([20.75, 1.0, 0.5], at((20, 1, 0))));
    assert_eq!(path(&sim.entity_data(uid).unwrap(), &["Rotation"]), Some(&snbt("[180.0f,0.0f]")));
}

/// `detectSize` sets a size past 48, which `saveStructure` uses; only `loadAdditional` cuts it.
#[test]
fn a_scanned_size_is_cut_only_when_the_block_is_loaded() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 5.0, 5.5], &PlayerOptions { creative: true, ..Default::default() });
    sim.player_by_id_mut(p).unwrap().operator = true;
    for c in [(0, 1, 0), (60, 5, 4)] {
        put(&mut sim, c, "structure_block[mode=corner]");
        sim.load_block_entity(at(c), snbt(r#"{mode:"CORNER",name:"long"}"#));
    }
    put(&mut sim, (-3, 1, 0), "structure_block[mode=save]");
    let block = at((-3, 1, 0));
    assert!(sim.set_structure_block(p, block, &snbt(r#"{mode:"SAVE",name:"long"}"#), StructureUpdate::Scan));
    let power = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.set(at((-3, 0, 0)), power);
    assert_eq!(path(&sim.structure("long").unwrap(), &["size"]), Some(&snbt("[59,3,3]")));
    // The screen sends the fields back, which are read again.
    assert!(sim.set_structure_block(p, block, &snbt("{}"), StructureUpdate::Save));
    assert_eq!(path(&sim.structure("long").unwrap(), &["size"]), Some(&snbt("[48,3,3]")));
}

/// `CommandBlockEntity.loadAdditional` calls `setAutomatic`: a repeating block placed with `auto`
/// starts by itself, and one without does not.
#[test]
fn a_placed_automatic_command_block_starts() {
    for auto in [false, true] {
        let mut sim = sim();
        put(&mut sim, (0, 1, 0), "repeating_command_block");
        let tag = format!("{{Command:\"setblock 20 3 0 stone\",auto:{}b}}", auto as i8);
        sim.load_block_entity(at((0, 1, 0)), snbt(&tag));
        save(&mut sim, "auto", (1, 1, 1), "");
        load(&mut sim, "auto", "");
        sim.run(3);
        assert_eq!(state(&sim, (20, 3, 0)) == "stone", auto);
    }
}

/// A new structure or test block saves the mode of its block (their constructors).
#[test]
fn a_new_block_entity_saves_its_blocks_mode() {
    let mut sim = sim();
    put(&mut sim, (0, 1, 0), "structure_block[mode=corner]");
    put(&mut sim, (1, 1, 0), "test_block[mode=log]");
    save(&mut sim, "modes", (2, 1, 1), "");
    let Some(Nbt::Compound(root)) = sim.structure("modes") else { panic!("no structure") };
    let Some(Nbt::List(blocks)) = root.get("blocks") else { panic!("no blocks") };
    let mut modes: Vec<Option<Nbt>> = blocks.iter().map(|b| path(b, &["nbt", "mode"]).cloned()).collect();
    modes.sort_by_key(|m| m.as_ref().map(to_snbt));
    assert_eq!(modes, [Some(Nbt::String("CORNER".into())), Some(Nbt::String("log".into()))]);
}

/// `Turtle` and `Creaking` read `home_pos`, a turtle's its place without it, and `Zoglin` reads
/// `IsBaby`; `LivingEntity` reads who hurt it.
#[test]
fn homes_babies_and_attackers_are_loaded() {
    let mut sim = sim();
    let get = |sim: &Sim, tag: &str, k: &str| {
        let mut sim = sim.clone();
        let uid = sim.load_entity(&snbt(tag), None).unwrap();
        path(&sim.entity_data(uid).unwrap(), &[k]).cloned()
    };
    for (tag, home) in [
        (r#"{id:"minecraft:turtle",Pos:[3.5,1.0,-0.5],home_pos:[I;7,8,9]}"#, "[I;7,8,9]"),
        (r#"{id:"minecraft:turtle",Pos:[3.5,1.0,-0.5]}"#, "[I;3,1,-1]"),
        (r#"{id:"minecraft:creaking",home_pos:[I;7,8,9]}"#, "[I;7,8,9]"),
    ] {
        assert_eq!(get(&sim, tag, "home_pos"), Some(snbt(home)), "{tag}");
    }
    assert_eq!(get(&sim, r#"{id:"minecraft:creaking"}"#, "home_pos"), None);
    assert_eq!(get(&sim, r#"{id:"minecraft:zoglin",IsBaby:1b}"#, "IsBaby"), Some(Nbt::Byte(1)));
    let cow = sim.load_entity(&snbt(r#"{id:"minecraft:cow"}"#), Some([5.5, 1.0, 5.5])).unwrap();
    let Nbt::Compound(cow) = sim.entity_data(cow).unwrap() else { panic!() };
    let tag = format!(
        "{{id:\"minecraft:wolf\",last_hurt_by_mob:{0},ticks_since_last_hurt_by_mob:30,last_hurt_by_player:{0},last_hurt_by_player_memory_time:40}}",
        to_snbt(&cow["UUID"])
    );
    for (k, want) in [
        ("last_hurt_by_mob", cow["UUID"].clone()),
        ("ticks_since_last_hurt_by_mob", Nbt::Int(30)),
        ("last_hurt_by_player", cow["UUID"].clone()),
        ("last_hurt_by_player_memory_time", Nbt::Int(40)),
    ] {
        assert_eq!(get(&sim, &tag, k), Some(want), "{k}");
    }
}

/// What the game always saves but holds nothing out of the ordinary is not noted; what the
/// simulator does not follow is, and all of it stays.
#[test]
fn only_what_is_not_followed_is_noted() {
    let mut sim = sim();
    let plain = r#"{id:"minecraft:armor_stand",FallFlying:0b,Brain:{memories:{}},current_impulse_context_reset_grace_time:0}"#;
    sim.load_entity(&snbt(plain), Some([0.5, 1.0, 0.5])).unwrap();
    sim.load_entity(&snbt(r#"{id:"minecraft:tnt",fuse:80s,block_state:"minecraft:stone"}"#), Some([0.5, 1.0, 0.5])).unwrap();
    let ball = r#"{id:"minecraft:fireball",Item:{id:"minecraft:stick",count:1}}"#;
    let ball = sim.load_entity(&snbt(ball), Some([0.5, 1.0, 0.5])).unwrap();
    let shown = sim.load_entity(&snbt(r#"{id:"minecraft:block_display",width:2.0f}"#), Some([0.5, 1.0, 0.5])).unwrap();
    // What older versions and mods left is not in the game's entity classes, nor is a frog's age read.
    let old = r#"{id:"minecraft:frog",HurtByTimestamp:7,Leashed:1b,LastEntityID:3,"forge:spawn_type":"NATURAL",Age:-50}"#;
    let old = sim.load_entity(&snbt(old), Some([0.5, 1.0, 0.5])).unwrap();
    let kept = sim.entity_data(old).unwrap();
    for k in ["HurtByTimestamp", "Leashed", "LastEntityID", "forge:spawn_type", "Age"] {
        assert_eq!(path(&kept, &[k]), None, "{k}");
    }
    assert!(!sim.notes().iter().any(|n| n.what.contains("is loaded with")), "{:?}", sim.notes());
    assert_eq!(path(&sim.entity_data(ball).unwrap(), &["Item", "id"]), Some(&Nbt::String("minecraft:stick".into())));
    assert_eq!(path(&sim.entity_data(shown).unwrap(), &["width"]), Some(&Nbt::Float(2.0)));
    let tnt = sim.entities().iter().find(|e| matches!(e.kind, rdk_sim::EntityKind::PrimedTnt { .. })).unwrap().uid;
    assert_eq!(path(&sim.entity_data(tnt).unwrap(), &["block_state"]), Some(&Nbt::String("minecraft:stone".into())));
    sim.load_entity(&snbt(r#"{id:"minecraft:armor_stand",FallFlying:1b}"#), Some([0.5, 1.0, 0.5])).unwrap();
    assert!(sim.notes().iter().any(|n| n.what.contains("`FallFlying`")));
}
