//! Random cases about blocks that hold something: containers full, empty and in between, moved by
//! hoppers that pistons switch on and off. Some hold data as an old build can have it once brought
//! up to date, which the game drops or takes as it loads.

use super::{HORIZONTAL, Rng, part};
use crate::{Case, Step, encode_nbt};
use rdk_core::nbt::from_snbt;
use rdk_core::{Dir, Pos};
use std::collections::BTreeMap;

/// The side of the square floor.
const SIZE: i32 = 11;

/// What the name of a case says if some of its data is broken.
pub const LEFTOVERS: &str = "with leftovers of old versions";

/// Items by name, how many go in a slot, and components for some. None is the item of a block a
/// case has, nor made or used up but by the blocks that cook, brew, craft, compost or dispense.
const GOODS: [(&str, u32, &str); 7] = [
    ("diamond", 64, ""),
    ("brick", 64, ""),
    ("diamond", 64, "{\"minecraft:repair_cost\":3}"),
    ("ender_pearl", 16, ""),
    ("iron_sword", 1, ""),
    ("iron_sword", 1, "{\"minecraft:damage\":7}"),
    ("book", 64, ""),
];

const CHESTS: [&str; 4] = ["chest", "trapped_chest", "waxed_copper_chest", "barrel"];

pub(super) fn stack(id: &str, count: i32, components: &str) -> String {
    let components = if components.is_empty() { String::new() } else { format!(",components:{components}") };
    format!("id:\"minecraft:{id}\",count:{count}{components}")
}

pub(super) fn items(list: &[(usize, String)]) -> String {
    let list: Vec<String> = list.iter().map(|(slot, s)| format!("{{Slot:{slot}b,{s}}}")).collect();
    format!("Items:[{}]", list.join(","))
}

/// A container's slots: empty, one item, a few stacks, or full to the last item or but for one.
fn fill(r: &mut Rng, size: usize) -> Vec<(usize, String)> {
    let (id, max, components) = *r.pick(&GOODS);
    match r.below(6) {
        0 => Vec::new(),
        1 => vec![(r.below(size as u64) as usize, stack(id, 1, components))],
        2 | 3 => {
            let mut slots: Vec<usize> = (0..size).filter(|_| r.chance(40)).collect();
            slots.truncate(5);
            let one = |r: &mut Rng, slot| {
                let (id, max, components) = *r.pick(&GOODS);
                (slot, stack(id, 1 + r.below(u64::from(max)) as i32, components))
            };
            slots.into_iter().map(|slot| one(r, slot)).collect()
        }
        k => {
            let mut all: Vec<_> = (0..size).map(|slot| (slot, stack(id, max as i32, components))).collect();
            if k == 5 {
                let last = r.below(size as u64) as usize;
                if max == 1 {
                    all.remove(last);
                } else {
                    all[last].1 = stack(id, max as i32 - 1, components);
                }
            }
            all
        }
    }
}

/// Damages a list of items as an update of old data can leave it: none of an item left, more than
/// a slot takes, air, an item that is gone, and slots missing, taken twice or not there.
fn spoil(r: &mut Rng, list: &str, size: usize) -> String {
    let more = match r.below(8) {
        0 => "{Slot:0b,id:\"minecraft:diamond\",count:0}".to_string(),
        1 => "{Slot:0b,id:\"minecraft:diamond\",count:100}".to_string(),
        2 => "{Slot:1b,id:\"minecraft:air\",count:1}".to_string(),
        3 => "{Slot:0b,id:\"minecraft:no_such_item\",count:2}".to_string(),
        4 => "{id:\"minecraft:brick\",count:2}".to_string(),
        5 => "{Slot:1b,id:\"minecraft:brick\",count:2},{Slot:1b,id:\"minecraft:diamond\",count:3}".to_string(),
        6 => format!("{{Slot:{size}b,id:\"minecraft:brick\",count:2}},{{Slot:-1b,id:\"minecraft:brick\",count:2}}"),
        _ => "{Slot:1,id:\"minecraft:brick\"}".to_string(),
    };
    let inner = list.trim_start_matches("Items:[").trim_end_matches(']');
    if inner.is_empty() { format!("Items:[{more}]") } else { format!("Items:[{inner},{more}]") }
}

/// A block that holds something, and its tag. With `broken`, something about the tag is wrong or
/// at odds with the block.
fn container(r: &mut Rng, broken: bool) -> (String, String) {
    let h = *r.pick(&HORIZONTAL);
    let listed = |r: &mut Rng, size: usize| {
        let list = items(&fill(r, size));
        if broken && r.chance(60) { spoil(r, &list, size) } else { list }
    };
    let table = |r: &mut Rng| if broken && r.chance(15) { ",LootTable:\"No such table\"" } else { "" };
    match r.below(15) {
        0 | 1 => {
            let cooldown = if broken { *r.pick(&[-5, 0, 30]) } else { r.below(8) as i32 };
            let facing = *r.pick(&["down", "north", "east", "south", "west"]);
            let tag = format!("{{{}{},TransferCooldown:{cooldown}}}", listed(r, 5), table(r));
            (format!("hopper[enabled=true,facing={facing}]"), tag)
        }
        2 | 3 => {
            // One slot at most: the slot it takes from is drawn.
            let block = *r.pick(&["dropper", "dispenser"]);
            let some = if r.chance(70) {
                vec![(r.below(9) as usize, stack(r.pick(&["diamond", "brick"]), 1 + r.below(64) as i32, ""))]
            } else {
                Vec::new()
            };
            let list = if broken { spoil(r, &items(&some), 9) } else { items(&some) };
            (format!("{block}[facing={},triggered=false]", r.pick(&super::ALL)), format!("{{{list}{}}}", table(r)))
        }
        4 => {
            let block = *r.pick(&CHESTS);
            let state = if block == "barrel" { "" } else { ",type=single" };
            (format!("{block}[facing={h}{state}]"), format!("{{{}{}}}", listed(r, 27), table(r)))
        }
        5 => (
            format!("shulker_box[facing={}]", r.pick(&["up", "down", h])),
            format!("{{{}{}}}", listed(r, 27), table(r)),
        ),
        6 => {
            let block = *r.pick(&["furnace", "smoker", "blast_furnace"]);
            let food = if block == "smoker" { "beef" } else { "raw_iron" };
            let mut list = Vec::new();
            for (slot, id) in [(0, food), (1, "coal"), (2, if food == "beef" { "cooked_beef" } else { "iron_ingot" })] {
                if r.chance(60) {
                    list.push((slot, stack(id, *r.pick(&[1, 2, 63, 64]), "")));
                }
            }
            let list = if broken && r.chance(50) { spoil(r, &items(&list), 3) } else { items(&list) };
            let spent = *r.pick(&[0, 0, 97, 197]);
            let (lit, times) = match r.below(3) {
                _ if broken => {
                    let lit = r.chance(50);
                    let times = [
                        "cooking_time_spent:150,cooking_total_time:100",
                        "cooking_time_spent:199,cooking_total_time:200",
                        "lit_time_remaining:15,lit_total_time:0",
                        "BurnTime:300s,CookTime:150s,CookTimeTotal:200s",
                        "cooking_time_spent:-20,cooking_total_time:0,lit_time_remaining:40,speed_multiplier:0.0f",
                    ];
                    (lit, r.pick(&times).to_string())
                }
                0 => (false, format!("cooking_time_spent:0,cooking_total_time:{}", r.pick(&[0, 200]))),
                _ => {
                    let left = *r.pick(&[1, 5, 30, 1600]);
                    let times = format!("cooking_time_spent:{spent},cooking_total_time:200");
                    (true, format!("{times},lit_time_remaining:{left},lit_total_time:1600"))
                }
            };
            (format!("{block}[facing={h},lit={lit}]"), format!("{{{list},{times}}}"))
        }
        7 => (format!("composter[level={}]", r.below(9)), String::new()),
        8 => {
            let disc = *r.pick(&["music_disc_cat", "music_disc_11", "music_disc_pigstep"]);
            let record = format!("RecordItem:{{{}}}", stack(disc, 1, ""));
            let ticks = r.below(200);
            if broken {
                let has = r.chance(50);
                let tag = match r.below(6) {
                    0 | 1 => format!("{{ticks_since_song_started:{ticks}L}}"),
                    2 => format!("{{{record},ticks_since_song_started:99999L}}"),
                    3 => format!("{{RecordItem:{{{}}},ticks_since_song_started:{ticks}L}}", stack("diamond", 1, "")),
                    4 => format!("{{RecordItem:{{{}}},ticks_since_song_started:{ticks}L}}", stack(disc, 0, "")),
                    _ => format!("{{{record},ticks_since_song_started:{ticks}}}"),
                };
                return (format!("jukebox[has_record={has}]"), tag);
            }
            match r.below(4) {
                0 => ("jukebox[has_record=false]".into(), String::new()),
                1 => ("jukebox[has_record=true]".into(), format!("{{{record}}}")),
                2 => ("jukebox[has_record=true]".into(), format!("{{{record},ticks_since_song_started:{ticks}L}}")),
                // The songs last 185, 71 and 149 seconds: near the end of the second, or over it.
                _ => (
                    "jukebox[has_record=true]".into(),
                    format!(
                        "{{RecordItem:{{{}}},ticks_since_song_started:{}L}}",
                        stack("music_disc_11", 1, ""),
                        1400 + r.below(60)
                    ),
                ),
            }
        }
        9 => {
            let water = "{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}";
            let mut list: Vec<_> =
                (0..3).filter(|_| r.chance(60)).map(|slot| (slot, stack("potion", 1, water))).collect();
            let bottles = [0, 1, 2].map(|b| list.iter().any(|(slot, _)| *slot == b) != (broken && r.chance(30)));
            for (slot, id) in [(3, "nether_wart"), (4, "blaze_powder")] {
                if r.chance(60) {
                    list.push((slot, stack(id, 1 + r.below(3) as i32, "")));
                }
            }
            let time = if broken || r.chance(50) { *r.pick(&[1, 12, 60, 400]) } else { 0 };
            let fuel = if broken { *r.pick(&[-1, 0, 50]) } else { r.below(3) as i32 };
            let list = if broken && r.chance(30) { spoil(r, &items(&list), 5) } else { items(&list) };
            let [a, b, c] = bottles;
            let state = format!("brewing_stand[has_bottle_0={a},has_bottle_1={b},has_bottle_2={c}]");
            (state, format!("{{{list},BrewTime:{time},Fuel:{fuel}}}"))
        }
        10 => {
            let list = match r.below(4) {
                0 => Vec::new(),
                1 => vec![(4, stack("diamond", 1, ""))],
                // A block of diamonds.
                2 => (0..9).map(|s| (s, stack("diamond", 1 + r.below(3) as i32, ""))).collect(),
                _ => fill(r, 9),
            };
            let off: Vec<String> = (0..9)
                .filter(|s| (broken || !list.iter().any(|(at, _)| at == s)) && r.chance(30))
                .map(|s| s.to_string())
                .chain(broken.then(|| "12".to_string()))
                .collect();
            let left = if broken { *r.pick(&[-3, 1, 6]) } else { 0 };
            let list = if broken && r.chance(30) { spoil(r, &items(&list), 9) } else { items(&list) };
            let front = *r.pick(&["north_up", "east_up", "south_up", "west_up", "down_north", "up_south"]);
            let tag = format!("{{{list},disabled_slots:[I;{}],crafting_ticks_remaining:{left}}}", off.join(","));
            (format!("crafter[crafting=false,orientation={front},triggered=false]"), tag)
        }
        11 => {
            let mut held = [false; 6];
            let mut list = Vec::new();
            for (slot, held) in held.iter_mut().enumerate() {
                if r.chance(50) {
                    *held = true;
                    list.push((slot, stack("book", 1, "")));
                }
            }
            let last = if broken { *r.pick(&["9", "2b", "-7"]) } else { *r.pick(&["-1", "0", "3", "5"]) };
            let shown: Vec<String> = held
                .iter()
                .enumerate()
                .map(|(i, h)| format!("slot_{i}_occupied={}", *h != (broken && r.chance(30))))
                .collect();
            let list = if broken && r.chance(50) { spoil(r, &items(&list), 6) } else { items(&list) };
            let tag = format!("{{{list},last_interacted_slot:{last}}}");
            (format!("chiseled_bookshelf[facing={h},{}]", shown.join(",")), tag)
        }
        12 => {
            let pages = r.below(5);
            let text: Vec<String> = (0..pages).map(|p| format!("{{raw:\"{p}\"}}")).collect();
            let book = stack(
                "writable_book",
                1,
                &format!("{{\"minecraft:writable_book_content\":{{pages:[{}]}}}}", text.join(",")),
            );
            let state = |has: bool| format!("lectern[facing={h},has_book={has},powered=false]");
            if broken {
                let tag = match r.below(4) {
                    0 => "{Page:3}".to_string(),
                    1 => format!("{{Book:{{{book}}},Page:40}}"),
                    2 => format!("{{Book:{{{book}}},Page:1b}}"),
                    _ => format!("{{Book:{{{}}},Page:1}}", stack("air", 1, "")),
                };
                (state(r.chance(70)), tag)
            } else if r.chance(30) {
                (state(false), String::new())
            } else {
                (state(true), format!("{{Book:{{{book}}},Page:{}}}", r.below(pages.max(1))))
            }
        }
        13 => {
            let (id, max, components) = *r.pick(&GOODS);
            let count = if broken { *r.pick(&[0, 100]) } else { *r.pick(&[1, max.div_ceil(2), max]) };
            let tag = if r.chance(30) {
                "{}".into()
            } else {
                format!("{{item:{{{}}}}}", stack(id, count as i32, components))
            };
            (format!("decorated_pot[cracked=false,facing={h},waterlogged=false]"), tag)
        }
        _ => (
            format!("oak_shelf[facing={h},powered=false,side_chain=unconnected,waterlogged=false]"),
            format!("{{{}}}", listed(r, 3)),
        ),
    }
}

/// What has been put where, each place once.
#[derive(Default)]
pub(super) struct Build {
    pub blocks: BTreeMap<(i32, i32, i32), (String, String)>,
    /// Levers and buttons.
    pub switches: Vec<Pos>,
    broken: bool,
}

impl Build {
    pub fn free(&self, p: Pos) -> bool {
        (0..SIZE).contains(&p.x)
            && (0..SIZE).contains(&p.z)
            && (0..7).contains(&p.y)
            && !self.blocks.contains_key(&(p.x, p.y, p.z))
    }

    pub fn put(&mut self, p: Pos, state: impl Into<String>, tag: impl Into<String>) {
        if self.free(p) {
            let state = state.into();
            if state.starts_with("lever") || state.contains("_button") {
                self.switches.push(p);
            }
            self.blocks.insert((p.x, p.y, p.z), (state, tag.into()));
        }
    }

    fn container(&mut self, r: &mut Rng, p: Pos) {
        let broken = r.chance(4);
        let (state, tag) = container(r, broken);
        self.broken |= broken && self.free(p);
        self.put(p, state, tag);
    }

    pub fn hopper(&mut self, r: &mut Rng, p: Pos, facing: Dir, enabled: bool) {
        let tag = format!("{{{},TransferCooldown:{}}}", items(&fill(r, 5)), r.below(8));
        self.put(p, format!("hopper[enabled={enabled},facing={facing}]"), tag);
    }

    /// A comparator that reads the block at `p` from its side `d`, with wire behind it.
    pub fn comparator(&mut self, r: &mut Rng, p: Pos, d: Dir) {
        let mode = *r.pick(&["compare", "subtract"]);
        let at = p.offset(d);
        self.put(at, format!("comparator[facing={},mode={mode},powered=false]", d.opposite()), "");
        self.put(at.below(), "stone", "");
        self.put(at.offset(d), "redstone_wire", "");
        self.put(at.offset(d).below(), "stone", "");
    }

    /// The case of what has been put, with no random ticks and what its blocks hold compared.
    pub fn into_case(self, name: String, profile: &str, steps: Vec<Step>) -> Case {
        let mut setup = Vec::new();
        let mut block_entities = Vec::new();
        for ((x, y, z), (state, tag)) in self.blocks {
            // A place taken by a step.
            if state.is_empty() {
                continue;
            }
            setup.push((x, y, z, state));
            if !tag.is_empty() {
                let tag = from_snbt(&tag).unwrap_or_else(|e| panic!("{name}: {tag}: {e}"));
                block_entities.push((x, y, z, encode_nbt(&tag).expect("a tag")));
            }
        }
        Case {
            name,
            profile: profile.into(),
            setup,
            block_entities,
            steps,
            start: None,
            dimension: None,
            elsewhere: Vec::new(),
            random_tick_speed: Some(0),
            experiments: Vec::new(),
            chunks: None,
            drift: None,
            trace: None,
            contents: Some(Vec::new()),
        }
    }
}

pub(super) fn horizontal(r: &mut Rng) -> Dir {
    *r.pick(&[Dir::North, Dir::East, Dir::South, Dir::West])
}

/// A lever's piston moves a block that a torch powers from below. Beside where it is pushed to
/// stands a hopper, and above it another piston, which both follow the block's power.
fn pulled(r: &mut Rng, b: &mut Build) {
    let d = horizontal(r);
    let side = if r.chance(50) { d.clockwise() } else { d.counter_clockwise() };
    let piston = Pos::new(3 + r.below(5) as i32, 3, 3 + r.below(5) as i32);
    let out = r.chance(50);
    let sticky = |r: &mut Rng, percent| if r.chance(percent) { "sticky_piston" } else { "piston" };
    let head = |block: &str, facing: Dir| {
        let kind = if block == "piston" { "normal" } else { "sticky" };
        format!("piston_head[facing={facing},short=false,type={kind}]")
    };
    let first = sticky(r, 85);
    b.put(piston, format!("{first}[extended={out},facing={d}]"), "");
    b.put(piston.offset(d.opposite()), format!("lever[face=wall,facing={},powered={out}]", d.opposite()), "");
    let end = piston.offset_n(d, 2);
    let block = *r.pick(&["red_terracotta", "stone", "note_block", "slime_block", "redstone_block", "redstone_lamp"]);
    if out {
        b.put(piston.offset(d), head(first, d), "");
        b.put(end, block, "");
    } else {
        b.put(piston.offset(d), block, "");
    }
    // What powers the block, or nothing where it is power itself.
    b.put(end.below(), "redstone_torch[lit=true]", "");
    b.put(end.offset_n(Dir::Down, 2), "stone", "");
    let on = !out || matches!(block, "slime_block");
    let hopper = end.offset(side);
    let facing = *r.pick(&[Dir::Down, side, d]);
    b.hopper(r, hopper, facing, on);
    b.container(r, hopper.offset(facing));
    if r.chance(70) {
        b.container(r, hopper.above());
    }
    let second = sticky(r, 70);
    let up = *r.pick(&[Dir::Up, d, side.opposite()]);
    let up_out = out && !matches!(block, "slime_block");
    let above = end.above();
    b.put(above, format!("{second}[extended={up_out},facing={up}]"), "");
    if up_out {
        b.put(above.offset(up), head(second, up), "");
    }
    if r.chance(60) {
        let moved = *r.pick(&["composter[level=2]", "stone", "slime_block", "redstone_block"]);
        b.put(above.offset_n(up, 1 + up_out as i32), moved, "");
    }
    if r.chance(50) {
        b.comparator(r, hopper.offset(facing), side);
    }
}

/// Hoppers above and below a container, a lever at the upper, and a comparator beside.
fn column(r: &mut Rng, b: &mut Build) {
    let at = Pos::new(2 + r.below(7) as i32, 2, 2 + r.below(7) as i32);
    b.container(r, at);
    let d = horizontal(r);
    if r.chance(80) {
        b.hopper(r, at.above(), Dir::Down, true);
        let post = at.above().offset(d);
        b.put(post, format!("lever[face=floor,facing={},powered=false]", r.pick(&HORIZONTAL)), "");
        b.put(post.below(), "stone", "");
        if r.chance(40) {
            b.container(r, at.offset_n(Dir::Up, 2));
        }
    }
    if r.chance(70) {
        let facing = if r.chance(40) { Dir::Down } else { horizontal(r) };
        b.hopper(r, at.below(), facing, true);
        if facing != Dir::Down {
            b.container(r, at.below().offset(facing));
        }
    }
    let beside = *r.pick(&[d.opposite(), d.clockwise()]);
    b.comparator(r, at, beside);
}

const DYES: [&str; 5] = ["red_dye", "white_dye", "light_blue_dye", "black_dye", "lime_dye"];

/// The items of a recipe that looks at more than their kinds, in a crafter's slots. One in five
/// has an item too many, too few or of another sort, and may make nothing.
fn special_grid(r: &mut Rng) -> Vec<(usize, String)> {
    let one = |id: &str, components: &str| stack(id, 1, components);
    let dye = |r: &mut Rng| stack(r.pick(&DYES), 1 + r.below(3) as i32, "");
    let patterns = |r: &mut Rng, most: u64| {
        let layers: Vec<String> = (0..1 + r.below(most))
            .map(|_| {
                let (color, pattern) = (*r.pick(&["red", "black"]), *r.pick(&["creeper", "stripe_top", "border"]));
                format!("{{color:\"{color}\",pattern:\"minecraft:{pattern}\"}}")
            })
            .collect();
        format!("{{\"minecraft:banner_patterns\":[{}]}}", layers.join(","))
    };
    let explosion = |r: &mut Rng| {
        let shape = *r.pick(&["small_ball", "star", "burst"]);
        let more = *r.pick(&["", ",has_trail:1b", ",fade_colors:[255]"]);
        format!("{{\"minecraft:firework_explosion\":{{shape:\"{shape}\",colors:[11743532]{more}}}}}")
    };
    // Items in slots of their own, and those that may be anywhere.
    let (mut placed, mut loose): (Vec<(usize, String)>, Vec<String>) = (Vec::new(), Vec::new());
    match r.below(13) {
        0 | 1 => {
            let id = *r.pick(&["iron_sword", "bow", "leather_boots", "shield"]);
            for _ in 0..2 {
                let damage = *r.pick(&[0, 1, 40, 64]);
                let enchantment = *r.pick(&["", "\"minecraft:unbreaking\":2", "\"minecraft:vanishing_curse\":1"]);
                let mut own = Vec::new();
                if damage > 0 {
                    own.push(format!("\"minecraft:damage\":{damage}"));
                }
                if !enchantment.is_empty() {
                    own.push(format!("\"minecraft:enchantments\":{{{enchantment}}}"));
                }
                loose.push(one(id, &if own.is_empty() { String::new() } else { format!("{{{}}}", own.join(",")) }));
            }
        }
        2 => {
            let id = *r.pick(&["leather_boots", "leather_helmet", "wolf_armor", "leather_horse_armor"]);
            let own = *r.pick(&["", "{\"minecraft:dyed_color\":3368601}", "{\"minecraft:repair_cost\":1}"]);
            loose.push(one(id, own));
            for _ in 0..1 + r.below(3) {
                loose.push(dye(r));
            }
        }
        3 => {
            // Six patterns are the most that can be copied.
            let banner = *r.pick(&["white_banner", "black_banner"]);
            let own = patterns(r, 7);
            loose = vec![one(banner, &own), stack(banner, 1 + r.below(2) as i32, "")];
        }
        4 => {
            let own = if r.chance(70) { patterns(r, 3) } else { String::new() };
            loose = vec![one("shield", r.pick(&["", "{\"minecraft:damage\":9}"])), one("light_gray_banner", &own)];
        }
        5 => {
            let generation = *r.pick(&["", ",generation:1", ",generation:2"]);
            let book = format!("{{title:{{raw:\"t\"}},author:\"a\",pages:[{{raw:\"p\"}}]{generation}}}");
            loose.push(one("written_book", &format!("{{\"minecraft:written_book_content\":{book}}}")));
            for _ in 0..1 + r.below(4) {
                loose.push(one("writable_book", ""));
            }
        }
        6 => {
            loose = vec![stack("gunpowder", 2, ""), dye(r)];
            if r.chance(50) {
                loose.push(dye(r));
            }
            if r.chance(60) {
                loose.push(one(r.pick(&["feather", "gold_nugget", "fire_charge", "creeper_head"]), ""));
            }
            for id in ["glowstone_dust", "diamond"] {
                if r.chance(40) {
                    loose.push(one(id, ""));
                }
            }
        }
        7 => {
            let own = if r.chance(80) { explosion(r) } else { String::new() };
            loose = vec![one("firework_star", &own), dye(r)];
            if r.chance(50) {
                loose.push(dye(r));
            }
        }
        8 => {
            loose.push(one("paper", ""));
            for _ in 0..1 + r.below(3) {
                loose.push(one("gunpowder", ""));
            }
            for _ in 0..r.below(3) {
                let own = explosion(r);
                loose.push(one("firework_star", &own));
            }
        }
        9 => {
            for slot in [1, 3, 5, 7] {
                let id = *r.pick(&["brick", "brick", "angler_pottery_sherd", "skull_pottery_sherd"]);
                placed.push((slot, stack(id, 1 + r.below(2) as i32, "")));
            }
        }
        10 => {
            let potion = *r.pick(&["{potion:\"minecraft:long_swiftness\"}", "{potion:\"minecraft:strong_healing\"}"]);
            placed = (0..9).filter(|k| *k != 4).map(|k| (k, one("arrow", ""))).collect();
            placed.push((4, one("lingering_potion", &format!("{{\"minecraft:potion_contents\":{potion}}}"))));
        }
        11 => {
            let inside = "{\"minecraft:container\":[{slot:3,item:{id:\"minecraft:stone\",count:5}}]}";
            let id = *r.pick(&["shulker_box", "red_shulker_box"]);
            loose = vec![one(id, r.pick(&["", inside])), dye(r)];
        }
        _ => {
            let flower = *r.pick(&["allium", "poppy", "wither_rose"]);
            loose = ["bowl", "red_mushroom", "brown_mushroom", flower].map(|id| one(id, "")).to_vec();
        }
    }
    let mut free: Vec<usize> = (0..9).filter(|s| !placed.iter().any(|(at, _)| at == s)).collect();
    for st in loose {
        let k = r.below(free.len() as u64) as usize;
        placed.push((free.remove(k), st));
    }
    if r.chance(20) {
        let k = r.below(placed.len() as u64) as usize;
        match (r.below(3), free.pop()) {
            (0, _) => _ = placed.remove(k),
            (1, Some(slot)) => placed.push((slot, placed[k].1.clone())),
            _ => placed[k].1 = one(r.pick(&["honey_bottle", "red_dye", "paper"]), ""),
        }
    }
    placed.sort();
    placed
}

/// A crafter with such a recipe in it, a lever on it, and something or nothing in front. Its lever
/// is pulled a few times among the other steps.
fn crafting(r: &mut Rng, b: &mut Build, steps: &mut Vec<Step>) {
    for _ in 0..20 {
        let at = Pos::new(1 + r.below(9) as i32, 1 + r.below(3) as i32, 1 + r.below(9) as i32);
        let front = horizontal(r);
        let lever = at.offset(front.opposite());
        if ![at, lever, at.offset(front)].iter().all(|p| b.free(*p)) {
            continue;
        }
        let tag = format!("{{{},disabled_slots:[I;],crafting_ticks_remaining:0}}", items(&special_grid(r)));
        b.put(at, format!("crafter[crafting=false,orientation={front}_up,triggered=false]"), tag);
        b.put(lever, format!("lever[face=wall,facing={},powered=false]", front.opposite()), "");
        let next = at.offset(front);
        match r.below(6) {
            0 => {}
            1 => b.put(next, format!("crafter[crafting=false,orientation={front}_up,triggered=false]"), "{Items:[]}"),
            2 => b.hopper(r, next, Dir::Down, true),
            3 => b.put(next, "composter[level=0]", ""),
            _ => b.put(next, format!("barrel[facing={front},open=false]"), "{Items:[]}"),
        }
        for _ in 0..1 + r.below(3) {
            let k = r.below(steps.len() as u64) as usize;
            steps.insert(k, Step::Use { at: lever, look: None });
            steps.insert(k + 1, Step::Wait { ticks: 3 + r.below(4) as u32 });
        }
        return;
    }
}

/// A random case with blocks that hold something, on a stone floor. As with [`super::random_case`],
/// a seed always makes the same one.
pub fn filled_case(seed: u64, profile: &str) -> Case {
    let mut r = Rng::new(seed ^ 0x6669_6c6c_6564);
    let mut b = Build::default();
    for x in 0..SIZE {
        for z in 0..SIZE {
            b.put(Pos::new(x, 0, z), "stone", "");
        }
    }
    let kinds = r.below(10);
    if kinds < 7 {
        pulled(&mut r, &mut b);
    }
    if kinds >= 4 {
        column(&mut r, &mut b);
    }
    if r.chance(30) {
        column(&mut r, &mut b);
    }
    let main = b.switches.clone();
    let cell = |r: &mut Rng| Pos::new(r.below(SIZE as u64) as i32, 1 + r.below(3) as i32, r.below(SIZE as u64) as i32);
    for _ in 0..r.below(4) {
        let p = cell(&mut r);
        b.container(&mut r, p);
    }
    for _ in 0..r.below(6) {
        let (p, state) = (cell(&mut r), part(&mut r));
        b.put(p, state, "");
    }
    let mut steps = Vec::new();
    if r.chance(50) {
        steps.push(Step::Wait { ticks: 1 + r.below(12) as u32 });
    }
    for _ in 0..3 + r.below(6) {
        match r.below(10) {
            0 => {
                let (p, state) = (cell(&mut r), part(&mut r));
                if b.free(p) {
                    b.put(p, "", "");
                    steps.push(Step::Place { at: p, state });
                }
            }
            1 if r.chance(40) => {
                let held: Vec<Pos> = b
                    .blocks
                    .iter()
                    .filter(|(_, (_, tag))| !tag.is_empty())
                    .map(|(&(x, y, z), _)| Pos::new(x, y, z))
                    .collect();
                if !held.is_empty() {
                    steps.push(Step::Mine { at: *r.pick(&held) });
                }
            }
            1 if !b.switches.is_empty() => steps.push(Step::Use { at: *r.pick(&b.switches), look: None }),
            _ if !main.is_empty() => steps.push(Step::Use { at: *r.pick(&main), look: None }),
            _ => {}
        }
        if r.chance(85) {
            steps.push(Step::Wait { ticks: 1 + r.below(9) as u32 });
        }
    }
    steps.push(Step::Wait { ticks: 40 });
    // From numbers of its own, so that the cases without it stay the ones they were before.
    let mut own = Rng::new(seed ^ 0x0063_7261_6674_6572);
    if own.chance(25) {
        crafting(&mut own, &mut b, &mut steps);
    }
    let broken = if b.broken { format!(", {LEFTOVERS}") } else { String::new() };
    b.into_case(format!("filled fuzz {seed}{broken}"), profile, steps)
}
