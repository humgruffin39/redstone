//! Random cases about what 26.4.1 brought or changed: icicles, ice crystals, brittle ice, parts on
//! honey, jukeboxes below chests, what fluids wash away, and the behaviours of dispensers.

use super::filled::{Build, horizontal, items, stack};
use super::{ALL, HORIZONTAL, Rng, part};
use crate::{Case, Step};
use rdk_core::{Dir, Pos};

/// The side of the square floor of [`Build`].
const SIZE: i32 = 11;

const DISCS: [&str; 5] =
    ["music_disc_11", "music_disc_cat", "music_disc_13", "music_disc_pigstep", "music_disc_creator_music_box"];

/// What a dispenser may hold here.
const SHOT: [&str; 34] = [
    "flint_and_steel",
    "flint_and_steel",
    "water_bucket",
    "water_bucket",
    "lava_bucket",
    "powder_snow_bucket",
    "bucket",
    "ice_ball",
    "ice_ball",
    "snowball",
    "honeycomb",
    "shears",
    "bone_meal",
    "glass_bottle",
    "potion",
    "tnt",
    "minecart",
    "chest_minecart",
    "oak_boat",
    "armor_stand",
    "carved_pumpkin",
    "shulker_box",
    "glowstone",
    "wither_skeleton_skull",
    "arrow",
    "fire_charge",
    "wind_charge",
    "firework_rocket",
    "brush",
    "iron_helmet",
    "chest",
    "music_disc_11",
    "stone",
    "experience_bottle",
];

/// What a dispenser may face.
const FACED: [&str; 26] = [
    "stone",
    "tnt[unstable=false]",
    "candle[candles=2,lit=false]",
    "campfire[facing=north,lit=false]",
    "campfire[facing=north,lit=true]",
    "dirt",
    "copper_block",
    "cut_copper_stairs",
    "beehive[facing=north,honey_level=5]",
    "cauldron",
    "water_cauldron[level=3]",
    "respawn_anchor[charges=2]",
    "jukebox",
    "rail",
    "chest",
    "icicle[vertical_direction=up]",
    "ice_crystal[facing=up]",
    "redstone_wire",
    "powder_snow",
    "water",
    "lava",
    "soul_sand",
    "decorated_pot",
    "blue_ice",
    "brittle_ice[age=2]",
    "wheat[age=7]",
];

/// One random block of those that are new or behave in a new way.
fn novel_part(r: &mut Rng) -> String {
    let h = *r.pick(&HORIZONTAL);
    let v = *r.pick(&["up", "down"]);
    match r.below(20) {
        0..=2 => "honey_block".into(),
        3 | 4 => format!("brittle_ice[age={}]", r.below(4)),
        5 | 6 => format!("icicle[vertical_direction={v}]"),
        7 | 8 => format!("ice_crystal[facing={}]", r.pick(&ALL)),
        9 => (*r.pick(&["packed_ice", "blue_ice", "ice", "magma_block"])).into(),
        10 => (*r.pick(&["cobblestone_wall", "snow_brick_wall", "calcite_wall", "packed_ice_brick_wall"])).into(),
        11 => (*r.pick(&["glass_pane", "iron_bars", "oak_fence"])).into(),
        12 => "jukebox".into(),
        13 => format!("chest[facing={h},type=single]"),
        14 => format!("{}[vertical_direction={v}]", r.pick(&["sulfur_spike", "pointed_dripstone"])),
        15 => format!("snow_brick_stairs[facing={h},half={}]", r.pick(&["top", "bottom"])),
        16 => format!("calcite_slab[type={}]", r.pick(&["top", "bottom"])),
        17 => (*r.pick(&["red_mushroom", "brown_mushroom", "snow", "oak_leaves", "waxed_copper_grate"])).into(),
        18 => "sculk_sensor".into(),
        _ => format!("calcite_pillar[axis={}]", r.pick(&["x", "y", "z"])),
    }
}

fn cell(r: &mut Rng) -> Pos {
    Pos::new(1 + r.below(SIZE as u64 - 2) as i32, 1 + r.below(3) as i32, 1 + r.below(SIZE as u64 - 2) as i32)
}

/// A place on the floor that leaves room for two blocks to each side.
fn spot(r: &mut Rng) -> Pos {
    Pos::new(3 + r.below(5) as i32, 1, 3 + r.below(5) as i32)
}

/// Honey with parts that need a face to stand on, on top and at its sides.
fn on_honey(r: &mut Rng, b: &mut Build) {
    let at = spot(r);
    let (dx, dz) = (1 + r.below(3) as i32, 1 + r.below(2) as i32);
    for x in 0..=dx {
        for z in 0..=dz {
            let p = at + Pos::new(x, 0, z);
            b.put(p, if r.chance(85) { "honey_block" } else { "stone" }, "");
            let h = *r.pick(&HORIZONTAL);
            let state = match r.below(12) {
                0..=3 => "redstone_wire".into(),
                4 => format!("repeater[facing={h},delay={}]", 1 + r.below(2)),
                5 => format!("comparator[facing={h}]"),
                6 => "redstone_torch".into(),
                7 => format!("{}[shape=north_south]", r.pick(&["rail", "powered_rail", "detector_rail"])),
                8 => format!("lever[face=floor,facing={h},powered=false]"),
                9 => format!("stone_button[face=floor,facing={h}]"),
                10 => "stone_pressure_plate".into(),
                _ => continue,
            };
            b.put(p.above(), state, "");
        }
    }
    let d = horizontal(r);
    let side = at + if matches!(d, Dir::North | Dir::West) { Pos::new(0, 0, 0) } else { Pos::new(dx, 0, dz) };
    let state = match r.below(6) {
        0 => format!("redstone_wall_torch[facing={d}]"),
        1 => format!("lever[face=wall,facing={d},powered=false]"),
        2 => format!("stone_button[face=wall,facing={d}]"),
        3 => "cobblestone_wall".into(),
        4 => "oak_fence".into(),
        _ => "redstone_wire".into(),
    };
    b.put(side.offset(d), state, "");
    if r.chance(50) {
        // What pushes or pulls the honey away from below what stands on it.
        let block = *r.pick(&["piston", "sticky_piston"]);
        b.put(side.offset(d.clockwise()), format!("{block}[facing={}]", d.counter_clockwise()), "");
        let lever = side.offset(d.clockwise()).above();
        b.put(lever, format!("lever[face=floor,facing={d},powered=false]"), "");
    }
}

/// A column of icicles, or of another kind that hangs, below what may move or go.
fn hanging(r: &mut Rng, b: &mut Build) {
    let kind = *r.pick(&["icicle", "icicle", "icicle", "pointed_dripstone", "sulfur_spike"]);
    let top = spot(r) + Pos::new(0, 4, 0);
    let roof = *r.pick(&["packed_ice", "stone", "honey_block", "glass", "slime_block"]);
    b.put(top, roof, "");
    let long = 1 + r.below(4) as i32;
    for n in 0..long {
        let from_tip = long - 1 - n;
        let thickness = match (from_tip, n) {
            (0, _) => "tip",
            (1, _) => "frustum",
            (_, 0) => "base",
            _ => "middle",
        };
        let more = if kind == "icicle" { format!("attached={},", n == 0) } else { String::new() };
        b.put(top.offset_n(Dir::Down, n + 1), format!("{kind}[{more}thickness={thickness},vertical_direction=down]"), "");
    }
    let below = top.offset_n(Dir::Down, 4);
    match r.below(5) {
        0 => b.put(below, format!("{kind}[thickness=tip,vertical_direction=up]"), ""),
        1 => b.put(below, "redstone_wire", ""),
        2 => b.put(below, "stone_pressure_plate", ""),
        _ => {}
    }
    let d = horizontal(r);
    if r.chance(60) {
        let block = *r.pick(&["piston", "sticky_piston"]);
        let y = r.below(3) as i32;
        let at = top.offset_n(Dir::Down, y).offset(d);
        b.put(at, format!("{block}[facing={}]", d.opposite()), "");
        b.put(at.offset(d), format!("lever[face=wall,facing={d},powered=false]"), "");
    }
    if r.chance(30) {
        let at = top.offset_n(Dir::Down, 1 + r.below(3) as i32).offset(d.clockwise());
        b.put(at, format!("observer[facing={}]", d.counter_clockwise()), "");
        b.put(at.offset(d.clockwise()), "waxed_copper_bulb", "");
    }
}

/// A sheet of brittle ice, looked at by observers, and what lands on it.
fn thin_ice(r: &mut Rng, b: &mut Build, steps: &mut Vec<Step>) {
    let at = spot(r) + Pos::new(0, r.below(2) as i32, 0);
    let mut sheet = Vec::new();
    for x in 0..1 + r.below(3) as i32 {
        for z in 0..1 + r.below(3) as i32 {
            let p = at + Pos::new(x, 0, z);
            if b.free(p) && r.chance(90) {
                sheet.push(p);
                b.put(p, format!("brittle_ice[age={}]", r.below(4)), "");
            }
        }
    }
    let d = horizontal(r);
    b.put(at.offset(d), format!("observer[facing={}]", d.opposite()), "");
    b.put(at.offset_n(d, 2), "redstone_wire", "");
    if r.chance(40) {
        b.put(at.offset(d.clockwise()), format!("piston[facing={}]", d.counter_clockwise()), "");
        b.put(at.offset(d.clockwise()).above(), "lever[face=floor,facing=north,powered=false]", "");
    }
    for _ in 0..1 + r.below(2) {
        if !sheet.is_empty() {
            let height_16 = *r.pick(&[0, 0, 8, 32]);
            steps.push(Step::SummonMob { at: r.pick(&sheet).above(), mob: "armor_stand".into(), height_16 });
            steps.push(Step::Wait { ticks: *r.pick(&[1, 5, 23, 24, 25, 60]) });
        }
    }
}

/// Crystals on the sides of a block a piston may move, some in water.
fn crystals(r: &mut Rng, b: &mut Build) {
    let at = spot(r).above();
    b.put(at, *r.pick(&["stone", "slime_block", "honey_block", "packed_ice", "glass"]), "");
    for d in [Dir::North, Dir::East, Dir::South, Dir::West, Dir::Up, Dir::Down] {
        if r.chance(45) {
            b.put(at.offset(d), format!("ice_crystal[facing={d},waterlogged={}]", r.chance(20)), "");
        }
    }
    let d = horizontal(r);
    let piston = at.offset_n(d, 1 + r.below(2) as i32);
    b.put(piston, format!("{}[facing={}]", r.pick(&["piston", "sticky_piston"]), d.opposite()), "");
    b.put(piston.above(), "lever[face=floor,facing=north,powered=false]", "");
}

/// A dispenser with one kind of item, a lever behind it and something in front.
fn dispenser(r: &mut Rng, b: &mut Build) {
    let at = spot(r);
    let d = horizontal(r);
    let id = *r.pick(&SHOT);
    let own = if id == "potion" { "{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}" } else { "" };
    let most = if ["snowball", "ice_ball", "arrow", "honeycomb", "bone_meal", "stone"].contains(&id) { 3 } else { 1 };
    let held = vec![(r.below(9) as usize, stack(id, 1 + r.below(most) as i32, own))];
    b.put(at, format!("dispenser[facing={d},triggered=false]"), format!("{{{}}}", items(&held)));
    b.put(at.offset(d.opposite()), format!("lever[face=wall,facing={},powered=false]", d.opposite()), "");
    if r.chance(75) {
        b.put(at.offset(d), *r.pick(&FACED), "");
    }
    if r.chance(50) {
        b.comparator(r, at, d.clockwise());
    }
}

/// Parts that a fluid from a dispenser reaches, with ice that freezes it and a sensor that hears.
fn flood(r: &mut Rng, b: &mut Build) {
    let at = spot(r);
    let d = horizontal(r);
    let fluid = *r.pick(&["water_bucket", "water_bucket", "water_bucket", "lava_bucket"]);
    let tag = format!("{{{}}}", items(&[(0, stack(fluid, 1, ""))]));
    b.put(at, format!("dispenser[facing={d},triggered=false]"), tag);
    b.put(at.offset(d.opposite()), format!("lever[face=wall,facing={},powered=false]", d.opposite()), "");
    for _ in 0..3 + r.below(8) {
        let p = at.offset_n(d, 2 + r.below(4) as i32).offset_n(d.clockwise(), r.below(5) as i32 - 2);
        let state = match r.below(14) {
            0..=2 => "redstone_wire".into(),
            3 => "rail[shape=north_south]".into(),
            4 => "redstone_torch".into(),
            5 | 6 => "blue_ice".into(),
            7 => "icicle[vertical_direction=up]".into(),
            8 => "ice_crystal[facing=up]".into(),
            9 => "waxed_copper_grate".into(),
            10 => "snow_brick_slab[type=bottom]".into(),
            11 => format!("lever[face=floor,facing={d},powered={}]", r.chance(50)),
            12 => "sculk_sensor".into(),
            _ => "stone".into(),
        };
        b.put(p, state, "");
    }
}

/// A jukebox near the end of its song, a chest above or on its way there, and what reads or fills it.
fn playlist(r: &mut Rng, b: &mut Build, steps: &mut Vec<Step>) {
    let at = spot(r).above();
    let chest = ["chest", "trapped_chest", "waxed_copper_chest", "copper_chest", "barrel"];
    let chest = *r.pick(&chest);
    let mut discs = Vec::new();
    for slot in 0..27 {
        if r.chance(12) {
            let id = if r.chance(80) { *r.pick(&DISCS) } else { "stone" };
            discs.push((slot, stack(id, 1, "")));
        }
    }
    let above = r.chance(80);
    let plays = above && chest != "barrel";
    let state = if chest == "barrel" { "barrel[facing=up]".into() } else { format!("{chest}[facing=north,type=single]") };
    if above {
        b.put(at.above(), state, format!("{{{}}}", items(&discs)));
    } else if b.free(at.above()) {
        b.put(at.above(), "", "");
        steps.push(Step::Wait { ticks: 1 + r.below(30) as u32 });
        steps.push(Step::Place { at: at.above(), state });
    }
    let position = if r.chance(30) { format!(",playlist_position:{}", r.pick(&[-5, 0, 3, 26, 27, 99])) } else { String::new() };
    let tag = match r.below(4) {
        0 => format!("{{{}}}", position.trim_start_matches(',')),
        1 => format!("{{RecordItem:{{{}}}{position}}}", stack(r.pick(&DISCS), 1, "")),
        // The song lasts 71 seconds, and a second more passes before it has ended.
        _ => {
            let ticks = 1400 + r.below(45);
            format!("{{RecordItem:{{{}}},ticks_since_song_started:{ticks}L{position}}}", stack("music_disc_11", 1, ""))
        }
    };
    let has = tag.contains("RecordItem");
    let mode = if r.chance(90) { plays } else { !plays };
    b.put(at, format!("jukebox[has_record={has},playlist_mode={mode}]"), tag);
    let d = horizontal(r);
    b.comparator(r, at, d);
    if r.chance(50) {
        let hopper = if r.chance(50) { at.below() } else { at.offset(d.opposite()) };
        let facing = if hopper == at.below() { d.opposite() } else { d };
        b.hopper(r, hopper, facing, true);
    }
    if r.chance(40) {
        let p = at.above().offset(d.clockwise());
        b.put(p, format!("{}[facing={}]", r.pick(&["piston", "sticky_piston"]), d.counter_clockwise()), "");
        b.put(p.offset(d.clockwise()), format!("lever[face=wall,facing={},powered=false]", d.clockwise()), "");
    }
}

/// A random case of what 26.4.1 brought, on a stone floor with a rim that holds fluids. As with
/// [`super::random_case`], a seed always makes the same one.
pub fn novel_case(seed: u64, profile: &str) -> Case {
    let mut r = Rng::new(seed ^ 0x006e_6f76_656c);
    let mut b = Build::default();
    for x in 0..SIZE {
        for z in 0..SIZE {
            let state = match r.below(200) {
                0..=2 => "honey_block",
                3 | 4 => "packed_ice",
                5 => "blue_ice",
                _ => "stone",
            };
            b.put(Pos::new(x, 0, z), state, "");
        }
    }
    let mut steps = Vec::new();
    for _ in 0..1 + r.below(2) {
        match r.below(9) {
            0 | 1 => on_honey(&mut r, &mut b),
            2 | 7 => hanging(&mut r, &mut b),
            3 => thin_ice(&mut r, &mut b, &mut steps),
            4 => crystals(&mut r, &mut b),
            5 => dispenser(&mut r, &mut b),
            6 => flood(&mut r, &mut b),
            _ => playlist(&mut r, &mut b, &mut steps),
        }
    }
    let main = b.switches.clone();
    for x in 0..SIZE {
        for z in 0..SIZE {
            if [x, z].iter().any(|k| *k == 0 || *k == SIZE - 1) {
                for y in 1..3 {
                    b.put(Pos::new(x, y, z), "glass", "");
                }
            }
        }
    }
    for _ in 0..r.below(8) {
        let p = cell(&mut r);
        let state = if r.chance(55) { novel_part(&mut r) } else { part(&mut r) };
        b.put(p, state, "");
    }
    for _ in 0..3 + r.below(7) {
        match r.below(10) {
            0..=2 => {
                let p = cell(&mut r);
                let state = if r.chance(60) { novel_part(&mut r) } else { part(&mut r) };
                if b.free(p) {
                    b.put(p, "", "");
                    steps.push(Step::Place { at: p, state });
                }
            }
            3 | 4 => {
                let inside = |p: &Pos| (1..SIZE - 1).contains(&p.x) && (1..SIZE - 1).contains(&p.z) && p.y > 0;
                let there: Vec<Pos> = b.blocks.keys().map(|&(x, y, z)| Pos::new(x, y, z)).filter(inside).collect();
                if !there.is_empty() {
                    steps.push(Step::Mine { at: *r.pick(&there) });
                }
            }
            _ if !main.is_empty() => steps.push(Step::Use { at: *r.pick(&main), look: None }),
            _ if !b.switches.is_empty() => steps.push(Step::Use { at: *r.pick(&b.switches), look: None }),
            _ => {}
        }
        if r.chance(80) {
            steps.push(Step::Wait { ticks: 1 + r.below(12) as u32 });
        }
    }
    steps.push(Step::Wait { ticks: 60 });
    b.into_case(format!("novel fuzz {seed}"), profile, steps)
}
