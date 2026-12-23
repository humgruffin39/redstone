//! Turned and mirrored builds against the game's `BlockState.rotate`, `BlockState.mirror` and
//! `StructureTemplate`, over every state the game has.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path, to_snbt};
use rdk_core::transform::{Mirror, Placement, Rotation, Style, Turn};
use rdk_core::{Area, BlockState, Dir, Entity, Pos, Volume};
use rdk_sim::{Rules, Sim};
use std::collections::BTreeSet;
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

fn mirrored(text: &str, m: Mirror) -> String {
    let d = data();
    d.name(d.mirrored(d.id_of(&BlockState::parse(text).unwrap()).unwrap(), m)).to_string()
}

fn full(text: &str) -> String {
    let d = data();
    d.name(d.id_of(&BlockState::parse(text).unwrap()).unwrap()).to_string()
}

#[test]
fn rails_turn_and_mirror_as_the_game_s_tables_say() {
    // `BaseRailBlock.rotate` for `CLOCKWISE_90` and `mirror`: shape, turned, `LEFT_RIGHT`, `FRONT_BACK`.
    let table = [
        ("north_south", "east_west", "north_south", "north_south"),
        ("east_west", "north_south", "east_west", "east_west"),
        ("ascending_east", "ascending_south", "ascending_east", "ascending_west"),
        ("ascending_west", "ascending_north", "ascending_west", "ascending_east"),
        ("ascending_north", "ascending_east", "ascending_south", "ascending_north"),
        ("ascending_south", "ascending_west", "ascending_north", "ascending_south"),
        ("south_east", "south_west", "north_east", "south_west"),
        ("south_west", "north_west", "north_west", "south_east"),
        ("north_west", "north_east", "south_west", "north_east"),
        ("north_east", "south_east", "south_east", "north_west"),
    ];
    let d = data();
    for block in ["rail", "powered_rail", "detector_rail", "activator_rail"] {
        for (from, turned, z, x) in table {
            let b = d.block(&format!("minecraft:{block}")).unwrap();
            let shapes = &b.props[b.prop_index("shape").unwrap()].1;
            if !shapes.iter().any(|s| s == from) {
                continue;
            }
            let s = d.id_of(&BlockState::parse(&format!("{block}[shape={from}]")).unwrap()).unwrap();
            assert_eq!(d.get(d.rotated(s, Rotation::Cw90), "shape"), Some(turned), "{block} {from}");
            assert_eq!(d.get(d.mirrored(s, Mirror::Z), "shape"), Some(z), "{block} {from}");
            assert_eq!(d.get(d.mirrored(s, Mirror::X), "shape"), Some(x), "{block} {from}");
        }
    }
}

#[test]
fn every_state_turns_back_and_only_the_named_classes_mirror_oddly() {
    let d = data();
    let mut odd = BTreeSet::new();
    for s in 0..d.states.len() as u32 {
        let b = d.block_of(s);
        let quarter = d.rotated(s, Rotation::Cw90);
        assert_eq!(d.rotated(quarter, Rotation::Cw90), d.rotated(s, Rotation::Cw180), "{}", d.name(s));
        assert_eq!(d.rotated(quarter, Rotation::Ccw90), s, "{}", d.name(s));
        // `BlockBehaviour.rotate`: fire and chorus plants keep their sides.
        let still = b.is_a("BaseFireBlock") || b.is_a("ChorusPlantBlock");
        let exact = d.turned(s, Turn::new(Mirror::None, Rotation::Cw90), Style::Exact);
        assert!(still || quarter == exact, "{}", d.name(s));
        for m in [Mirror::X, Mirror::Z] {
            assert_eq!(d.mirrored(d.mirrored(s, m), m), s, "{} {m:?}", d.name(s));
            let exact = d.turned(s, Turn::new(m, Rotation::None), Style::Exact);
            assert_eq!(d.turned(exact, Turn::new(m, Rotation::None), Style::Exact), s, "{} {m:?}", d.name(s));
            if d.mirrored(s, m) != exact {
                odd.insert(b.classes[0].clone());
            }
        }
    }
    let known = ["AnvilBlock", "ChestBlock", "BaseFireBlock", "ChorusPlantBlock", "StairBlock", "ShelfBlock"];
    let classed = |c: &str| d.blocks.iter().any(|b| b.classes[0] == c && known.iter().any(|k| b.is_a(k)));
    let strange: Vec<_> = odd.iter().filter(|c| !classed(c)).collect();
    assert!(strange.is_empty(), "{strange:?}");
}

/// How a class turns its states, from its own `rotate` and `mirror`.
#[derive(Clone, Copy, PartialEq)]
enum Rule {
    /// `FACING` or `HORIZONTAL_FACING`, mirrored by `Mirror.getRotation` or `Mirror.mirror`.
    Facing,
    /// `facing`, with no `mirror`.
    Anvil,
    Door,
    Stairs,
    /// `ROTATION`, of 16 steps.
    Sixteen,
    /// `NORTH`, `EAST`, `SOUTH` and `WEST`.
    Sides,
    /// `AXIS`, with no `mirror`.
    Axis,
    /// `ORIENTATION`, by `FrontAndTop`.
    Orientation,
    Rail,
}

/// Every class of the game that overrides `rotate` or `mirror`.
const RULES: [(Rule, &[&str]); 9] = [
    (
        Rule::Facing,
        &[
            "AbstractFurnaceBlock",
            "AbstractCrystalClusterBlock",
            "AttachedStemBlock",
            "BarrelBlock",
            "BaseCoralWallFanBlock",
            "BeehiveBlock",
            "BellBlock",
            "CalibratedSculkSensorBlock",
            "CampfireBlock",
            "ChestBlock",
            "ChiseledBookShelfBlock",
            "CommandBlock",
            "CopperGolemStatueBlock",
            "DecoratedPotBlock",
            "DispenserBlock",
            "EndPortalFrameBlock",
            "EnderChestBlock",
            "FlowerBedBlock",
            "GrindstoneBlock",
            "HopperBlock",
            "HorizontalDirectionalBlock",
            "LadderBlock",
            "LeafLitterBlock",
            "LecternBlock",
            "MovingPistonBlock",
            "ObserverBlock",
            "PistonBaseBlock",
            "PistonHeadBlock",
            "RedstoneWallTorchBlock",
            "RodBlock",
            "ShelfBlock",
            "ShulkerBoxBlock",
            "SmallDripleafBlock",
            "StonecutterBlock",
            "TripWireHookBlock",
            "VaultBlock",
            "WallBannerBlock",
            "WallHangingSignBlock",
            "WallSignBlock",
            "WallSkullBlock",
            "WallTorchBlock",
        ],
    ),
    (Rule::Anvil, &["AnvilBlock"]),
    (Rule::Door, &["DoorBlock"]),
    (Rule::Stairs, &["StairBlock"]),
    (Rule::Sixteen, &["BannerBlock", "CeilingHangingSignBlock", "SkullBlock", "StandingSignBlock"]),
    (
        Rule::Sides,
        &[
            "CrossCollisionBlock",
            "HugeMushroomBlock",
            "MossyCarpetBlock",
            "MultifaceBlock",
            "RedstoneWireBlock",
            "TripWireBlock",
            "VineBlock",
            "WallBlock",
        ],
    ),
    (Rule::Axis, &["CreakingHeartBlock", "InfestedRotatedPillarBlock", "NetherPortalBlock", "RotatedPillarBlock"]),
    (Rule::Orientation, &["CrafterBlock", "JigsawBlock"]),
    (Rule::Rail, &["DetectorRailBlock", "PoweredRailBlock", "RailBlock"]),
];

/// The direction called `d` after `mirror`, 0 for none, 1 for `FRONT_BACK` and 2 for
/// `LEFT_RIGHT`, and then `quarters` clockwise.
fn turned(d: &str, mirror: usize, quarters: usize) -> &str {
    const ROUND: [&str; 4] = ["north", "east", "south", "west"];
    let Some(i) = ROUND.iter().position(|r| *r == d) else { return d };
    let i = if mirror == 1 && i % 2 == 1 || mirror == 2 && i % 2 == 0 { i + 2 } else { i };
    ROUND[(i + quarters) % 4]
}

/// What the game's classes make of the properties of a state.
fn by_class(rule: Rule, old: &[(String, String)], mirror: usize, quarters: usize) -> Vec<(String, String)> {
    let get = |k: &str| old.iter().find(|p| p.0 == k).map_or("", |p| p.1.as_str());
    let turn = |d: &str| turned(d, mirror, quarters).to_string();
    let value = |k: &str, v: &str| -> String {
        match (rule, k) {
            (Rule::Facing | Rule::Door | Rule::Stairs, "facing") => turn(v),
            (Rule::Anvil, "facing") => turned(v, 0, quarters).into(),
            (Rule::Door, "hinge") if mirror != 0 => if v == "left" { "right" } else { "left" }.into(),
            (Rule::Stairs, "shape") => {
                // `LEFT_RIGHT` along z swaps both kinds, `FRONT_BACK` along x the outer ones.
                let flips = match mirror {
                    1 => matches!(get("facing"), "east" | "west") && v.starts_with("outer"),
                    2 => matches!(get("facing"), "north" | "south"),
                    _ => false,
                };
                match v.split_once('_') {
                    Some((kind, side)) if flips => format!("{kind}_{}", if side == "left" { "right" } else { "left" }),
                    _ => v.into(),
                }
            }
            (Rule::Sixteen, "rotation") => {
                let r: i32 = v.parse().unwrap();
                let near = if r > 8 { r - 16 } else { r };
                let r = [r, (16 - near) % 16, (8 - near + 16) % 16][mirror];
                ((r + 4 * quarters as i32) % 16).to_string()
            }
            (Rule::Axis, "axis") if quarters % 2 == 1 => match v {
                "x" => "z",
                "z" => "x",
                v => v,
            }
            .into(),
            (Rule::Orientation, "orientation") => {
                let (front, top) = v.split_once('_').unwrap();
                format!("{}_{}", turn(front), turn(top))
            }
            (Rule::Rail, "shape") => match v.split_once('_').unwrap() {
                ("ascending", d) => format!("ascending_{}", turn(d)),
                (a, b) => {
                    let ends = [turn(a), turn(b)];
                    let has = |d: &str| ends.iter().any(|e| e == d);
                    let along = if has("north") { "north" } else { "south" };
                    match (has("north") && has("south"), has("east") && has("west")) {
                        (true, _) => "north_south".into(),
                        (_, true) => "east_west".into(),
                        _ => format!("{along}_{}", if has("east") { "east" } else { "west" }),
                    }
                }
            },
            _ => v.into(),
        }
    };
    let name = |k: &str| if rule == Rule::Sides { turn(k) } else { k.to_string() };
    let mut new: Vec<_> = old.iter().map(|(k, v)| (name(k), value(k, v))).collect();
    new.sort();
    new
}

#[test]
fn every_state_turns_and_mirrors_as_its_class_says() {
    let d = data();
    let mut used = BTreeSet::new();
    for s in 0..d.states.len() as u32 {
        // Classes are listed from the block's own up.
        let rule = d.block_of(s).classes.iter().find_map(|c| {
            let (rule, name) = RULES.iter().find_map(|(r, l)| l.iter().find(|n| *n == c).map(|n| (*r, *n)))?;
            used.insert(name);
            Some(rule)
        });
        let old: Vec<(String, String)> = d.to_state(s).props.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for turn in Turn::all() {
            let new: BTreeSet<_> = d.to_state(d.turned(s, turn, Style::Game)).props.into_iter().collect();
            let want = match rule {
                Some(r) => by_class(r, &old, turn.mirror as usize, turn.rotation as usize),
                // `BlockBehaviour` keeps the state.
                None => old.clone(),
            };
            assert_eq!(new, want.into_iter().collect(), "{} {turn:?}", d.name(s));
        }
    }
    let missing: Vec<_> = RULES.iter().flat_map(|(_, l)| *l).filter(|c| !used.contains(*c)).collect();
    assert!(missing.is_empty(), "no block is a {missing:?}");
}

#[test]
fn the_game_s_mirror_keeps_what_it_keeps() {
    // `ChestBlock.mirror` turns the chest and keeps its side.
    assert_eq!(mirrored("chest[facing=east,type=left]", Mirror::X), full("chest[facing=west,type=left]"));
    assert_eq!(mirrored("chest[facing=north,type=left]", Mirror::X), full("chest[facing=north,type=left]"));
    // `AnvilBlock` has no `mirror`.
    assert_eq!(mirrored("anvil[facing=east]", Mirror::X), full("anvil[facing=east]"));
    // `DoorBlock.mirror` cycles the hinge whichever way the door faces.
    assert_eq!(mirrored("oak_door[facing=north,hinge=left]", Mirror::X), full("oak_door[facing=north,hinge=right]"));
    // `StairBlock.mirror`: `LEFT_RIGHT` swaps both kinds of corner, `FRONT_BACK` only the outer.
    let stairs = |f: &str, s: &str| format!("oak_stairs[facing={f},shape={s}]");
    assert_eq!(mirrored(&stairs("north", "inner_left"), Mirror::Z), full(&stairs("south", "inner_right")));
    assert_eq!(mirrored(&stairs("east", "inner_left"), Mirror::X), full(&stairs("west", "inner_left")));
    assert_eq!(mirrored(&stairs("east", "outer_left"), Mirror::X), full(&stairs("west", "outer_right")));
    assert_eq!(mirrored(&stairs("north", "outer_left"), Mirror::X), full(&stairs("north", "outer_left")));
    // `Mirror.mirror(rotation, 16)`.
    assert_eq!(mirrored("oak_sign[rotation=3]", Mirror::Z), full("oak_sign[rotation=5]"));
    assert_eq!(mirrored("oak_sign[rotation=12]", Mirror::X), full("oak_sign[rotation=4]"));
    assert_eq!(mirrored("white_bed[facing=west,part=head]", Mirror::X), full("white_bed[facing=east,part=head]"));
    assert_eq!(mirrored("crafter[orientation=west_up]", Mirror::X), full("crafter[orientation=east_up]"));
}

fn volume() -> Volume {
    let mut v = Volume::new(Area::new(Pos::new(0, 1, 0), Pos::new(4, 3, 2)));
    for (p, s) in [
        ((0, 1, 0), "stone"),
        ((1, 1, 0), "chest[facing=north,type=left]"),
        ((2, 1, 1), "rail[shape=south_east]"),
        ((3, 1, 2), "oak_sign[rotation=7]"),
        ((4, 1, 1), "observer[facing=west]"),
        ((0, 1, 2), "anvil[facing=east]"),
        ((4, 3, 2), "stone"),
    ] {
        v.set(Pos::new(p.0, p.1, p.2), BlockState::parse(s).unwrap());
    }
    let hopper = Pos::new(2, 3, 0);
    v.set(hopper, BlockState::parse("hopper[facing=east]").unwrap());
    v.block_entities
        .insert(hopper, from_snbt("{TransferCooldown:5,Items:[{Slot:2b,id:\"minecraft:stone\",count:3}]}").unwrap());
    v
}

fn entity(id: &str, pos: [f64; 3], nbt: &str) -> Entity {
    Entity { id: id.to_string(), pos, uuid: None, nbt: Some(from_snbt(nbt).unwrap()) }
}

#[test]
fn a_volume_lands_as_a_structure_block_places_it() {
    let d = data();
    let v = volume();
    for turn in Turn::all() {
        let mut sim = Sim::new(d.clone(), {
            let mut r = Rules::detect(&d);
            r.random_tick_speed = 0;
            r
        });
        for (p, s) in v.solid() {
            let id = d.id_of(s).unwrap();
            sim.put(p, id);
        }
        for (p, n) in &v.block_entities {
            sim.load_block_entity(*p, n.clone());
        }
        let state = |s: &str| d.id_of(&BlockState::parse(s).unwrap()).unwrap();
        let mut trigger = |at: Pos, nbt: String| {
            sim.put(at, state("structure_block[mode=load]"));
            sim.load_block_entity(at, from_snbt(&nbt).unwrap());
            sim.set(at.below(), state("redstone_block"));
        };
        trigger(Pos::new(0, 20, 0), "{mode:\"SAVE\",name:\"a\",posX:0,posY:-19,posZ:0,sizeX:5,sizeY:3,sizeZ:3}".into());
        let (m, r) = (
            ["NONE", "FRONT_BACK", "LEFT_RIGHT"][turn.mirror as usize],
            ["NONE", "CLOCKWISE_90", "CLOCKWISE_180", "COUNTERCLOCKWISE_90"][turn.rotation as usize],
        );
        // `strict` places the states with no updates.
        trigger(
            Pos::new(40, 20, 40),
            format!("{{mode:\"LOAD\",name:\"a\",posX:0,posY:-19,posZ:0,mirror:\"{m}\",rotation:\"{r}\",strict:1b}}"),
        );
        // The game turns about the corner block, which stays where it is.
        let low = Area::new(turn.pos(Pos::ZERO), turn.pos(Pos::new(4, 0, 2))).min;
        let to = Placement::new(v.area, turn, Pos::new(40, 1, 40) + low);
        assert_eq!(to.pos(v.area.min), Pos::new(40, 1, 40));
        let out = to.volume(&d, &v, Style::Game).unwrap();
        for p in out.area.iter() {
            assert_eq!(d.name(sim.get(p)), d.name(d.id_of(out.get(p)).unwrap()), "{turn:?} at {p}");
        }
        let hopper = to.pos(Pos::new(2, 3, 0));
        assert!(out.block_entities.contains_key(&hopper));
        let tag = sim.block_entity_data(hopper).unwrap();
        assert_eq!(path(&tag, &["TransferCooldown"]), Some(&Nbt::Int(5)), "{turn:?}");
    }
}

#[test]
fn entities_turn_with_the_build() {
    let area = Area::new(Pos::new(0, 0, 0), Pos::new(3, 2, 1));
    let to = |turn| Placement::new(area, turn, Pos::ZERO);
    let get = |e: &Entity, k: &str| to_snbt(path(e.nbt.as_ref().unwrap(), &[k]).unwrap());
    let cart = entity(
        "minecart",
        [0.5, 1.0, 0.25],
        "{Pos:[0.5d,1.0d,0.25d],Motion:[0.4d,0.0d,0.0d],Rotation:[90.0f,0.0f],UUID:[I;1,2,3,4],Passengers:[{id:\"minecraft:pig\",Pos:[0.5d,1.2d,0.25d],Rotation:[0.0f,0.0f]}]}",
    );
    let turn = Turn::new(Mirror::None, Rotation::Cw90);
    // `StructureTemplate.transform(Vec3)` for `CLOCKWISE_90`: (1 - z, x), then the box moves by 1.
    let game = to(turn).entity(&cart, Style::Game);
    assert_eq!(game.pos, [1.75, 1.0, 0.5]);
    assert_eq!(get(&game, "Rotation"), "[180f,0f]");
    // `placeEntities` leaves the motion, gives a new UUID and creates no passengers.
    assert_eq!(get(&game, "Motion"), "[0.4d,0d,0d]");
    for gone in ["UUID", "Passengers"] {
        assert!(path(game.nbt.as_ref().unwrap(), &[gone]).is_none(), "{gone}");
    }
    let exact = to(turn).entity(&cart, Style::Exact);
    assert_eq!(get(&exact, "Motion"), "[0d,0d,0.4d]");
    assert!(
        get(&exact, "Passengers").contains("Pos:[1.75d,1.2d,0.5d],Rotation:[90f,0f]"),
        "{}",
        get(&exact, "Passengers")
    );

    let frame = |facing: Dir| {
        let nbt = format!("{{Facing:{}b,block_pos:[I;2,1,1],Rotation:[0.0f,0.0f]}}", facing.index());
        entity("item_frame", [2.5, 1.5, 1.03125], &nbt)
    };
    let facing = |turn: Turn, d: Dir, style| {
        let e = to(turn).entity(&frame(d), style);
        let Some(Nbt::Byte(n)) = path(e.nbt.as_ref().unwrap(), &["Facing"]).cloned() else { panic!() };
        (Dir::from_index(n as usize), get(&e, "block_pos"))
    };
    assert_eq!(facing(turn, Dir::South, Style::Game), (Dir::West, "[I;0,1,2]".into()));
    // Mirrored and turned, `HangingEntity` turns first: the frame faces away from its wall.
    let both = Turn::new(Mirror::X, Rotation::Cw90);
    assert_eq!(facing(both, Dir::South, Style::Game).0, Dir::East);
    assert_eq!(facing(both, Dir::South, Style::Exact).0, Dir::West);
    assert_eq!(facing(both, Dir::Up, Style::Game).0, Dir::Up);
}

#[test]
fn a_moving_block_turns_exactly_when_asked() {
    let d = data();
    let p = Pos::ZERO;
    let mut v = Volume::new(Area::new(p, p));
    v.set(p, BlockState::parse("moving_piston[facing=east]").unwrap());
    let tag = "{facing:5,progress:0.5f,blockState:{id:\"minecraft:observer\",properties:{facing:\"east\",powered:\"false\"}}}";
    v.block_entities.insert(p, from_snbt(tag).unwrap());
    let to = Placement::new(v.area, Turn::new(Mirror::X, Rotation::None), p);
    let moved = |style| to_snbt(&to.volume(&d, &v, style).unwrap().block_entities[&p]);
    assert_eq!(moved(Style::Game), to_snbt(&v.block_entities[&p]));
    assert!(moved(Style::Exact).contains("facing:\"west\",powered:\"false\""), "{}", moved(Style::Exact));
    assert!(moved(Style::Exact).contains("facing:4"));
}
