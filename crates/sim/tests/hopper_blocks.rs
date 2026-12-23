//! Hoppers, droppers and crafters filling and emptying bookshelves, jukeboxes, decorated pots and
//! shelves. Expected values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim};
use std::sync::{Arc, OnceLock};

/// The block under test, with a hopper above or below it.
const AT: Pos = Pos::new(0, 3, 0);
const ABOVE: Pos = Pos::new(0, 4, 0);
const BELOW: Pos = Pos::new(0, 2, 0);

const SHELF: &str = "oak_shelf[facing=north,powered=false,side_chain=unconnected,waterlogged=false]";
const POT: &str = "decorated_pot[cracked=false,facing=north,waterlogged=false]";

fn sim() -> Sim {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    });
    let mut rules = Rules::detect(data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    sim
}

fn put(sim: &mut Sim, pos: Pos, block: &str) {
    sim.put(pos, sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap());
}

fn load(sim: &mut Sim, pos: Pos, tag: &str) {
    sim.load_block_entity(pos, from_snbt(tag).unwrap());
}

/// A hopper facing down that holds `items`, as slot, item and count.
fn hopper(sim: &mut Sim, pos: Pos, items: &[(usize, &str, u32)]) {
    put(sim, pos, "hopper[facing=down,enabled=true]");
    let list: Vec<String> =
        items.iter().map(|(s, i, n)| format!("{{Slot:{s}b,id:\"minecraft:{i}\",count:{n}}}")).collect();
    load(sim, pos, &format!("{{Items:[{}]}}", list.join(",")));
}

/// How many of `item` the hopper or other container at `pos` holds.
fn held(sim: &Sim, pos: Pos, item: &str) -> u32 {
    let id = format!("minecraft:{item}");
    match &sim.block_entity(pos).unwrap().data {
        rdk_sim::world::Data::Container(inv) => {
            inv.items.iter().flatten().filter(|s| s.item == id).map(|s| s.count).sum()
        }
        _ => panic!("no container at {pos:?}"),
    }
}

fn prop(sim: &Sim, pos: Pos, key: &str) -> String {
    sim.data().get(sim.get(pos), key).unwrap_or("-").to_string()
}

fn tag(sim: &Sim, pos: Pos, key: &str) -> Option<Nbt> {
    match &sim.block_entity(pos)?.nbt {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

/// The slots and counts of the block's saved `Items`, in slot order.
fn slots(sim: &Sim) -> Vec<(i32, i32)> {
    let int = |v: Option<&Nbt>| match v {
        Some(Nbt::Byte(n)) => *n as i32,
        Some(Nbt::Int(n)) => *n,
        v => panic!("not a number: {v:?}"),
    };
    let Some(Nbt::List(l)) = tag(sim, AT, "Items") else { return Vec::new() };
    let mut out: Vec<(i32, i32)> = l
        .iter()
        .map(|it| match it {
            Nbt::Compound(m) => (int(m.get("Slot")), int(m.get("count"))),
            _ => panic!("not a stack"),
        })
        .collect();
    out.sort();
    out
}

/// A comparator behind the north-facing block, with a wire after it.
fn comparator(sim: &mut Sim) {
    put(sim, Pos::new(0, 2, 1), "stone");
    put(sim, Pos::new(0, 2, 2), "stone");
    put(sim, Pos::new(0, 3, 1), "comparator[facing=north,mode=compare,powered=false]");
    put(sim, Pos::new(0, 3, 2), "redstone_wire[east=none,north=side,power=0,south=side,west=none]");
}

/// The strength the comparator gives.
fn power(sim: &Sim) -> String {
    prop(sim, Pos::new(0, 3, 2), "power")
}

/// `ChiseledBookShelfBlockEntity`: one book to a slot from the first on, only things in
/// `#bookshelf_books`, and the comparator reads the slot last touched, counted from 1.
#[test]
fn a_hopper_fills_a_bookshelf_a_book_to_a_slot() {
    let mut sim = sim();
    put(&mut sim, AT, "chiseled_bookshelf[facing=north]");
    comparator(&mut sim);
    hopper(&mut sim, ABOVE, &[(0, "stone", 1), (1, "book", 8)]);
    sim.run(1);
    assert_eq!(slots(&sim), [(0, 1)]);
    assert_eq!((prop(&sim, AT, "slot_0_occupied"), prop(&sim, AT, "slot_1_occupied")), ("true".into(), "false".into()));
    sim.run(4);
    assert_eq!(power(&sim), "1");
    sim.run(80);
    assert_eq!(slots(&sim), [(0, 1), (1, 1), (2, 1), (3, 1), (4, 1), (5, 1)]);
    assert_eq!(power(&sim), "6");
    assert_eq!((held(&sim, ABOVE, "book"), held(&sim, ABOVE, "stone")), (2, 1));
}

/// `removeItem` empties the slot and `updateState` shows it; `canTakeItem` wants a slot for the
/// book in the hopper.
#[test]
fn a_hopper_empties_a_bookshelf_while_it_has_room() {
    let mut sim = sim();
    put(&mut sim, AT, "chiseled_bookshelf[facing=north,slot_1_occupied=true,slot_4_occupied=true]");
    load(&mut sim, AT, r#"{Items:[{Slot:1b,id:"minecraft:book",count:1},{Slot:4b,id:"minecraft:enchanted_book",count:1}]}"#);
    comparator(&mut sim);
    hopper(&mut sim, BELOW, &[(0, "stone", 1), (1, "stone", 1), (2, "stone", 1), (3, "stone", 1), (4, "book", 63)]);
    put(&mut sim, Pos::new(0, 1, 0), "stone");
    sim.run(1);
    assert_eq!(slots(&sim), [(4, 1)]);
    assert_eq!((prop(&sim, AT, "slot_1_occupied"), prop(&sim, AT, "slot_4_occupied")), ("false".into(), "true".into()));
    sim.run(30);
    assert_eq!(power(&sim), "2", "the slot taken from");
    assert_eq!(slots(&sim), [(4, 1)], "there is no room for the other");
    assert_eq!(held(&sim, BELOW, "book"), 64);
}

/// `JukeboxBlockEntity.setTheItem`: a record from a hopper plays and a second waits. `canTakeItem`
/// lets the hopper below have it once a slot is empty, which stops the song.
#[test]
fn a_hopper_plays_a_record_and_the_hopper_below_stops_it() {
    let mut sim = sim();
    put(&mut sim, AT, "jukebox[has_record=false]");
    comparator(&mut sim);
    put(&mut sim, Pos::new(1, 2, 0), "stone");
    put(&mut sim, Pos::new(1, 3, 0), "redstone_wire[east=none,north=none,power=0,south=none,west=side]");
    hopper(&mut sim, ABOVE, &[(0, "stone", 1), (1, "music_disc_13", 1), (2, "music_disc_cat", 1)]);
    sim.run(20);
    assert_eq!(prop(&sim, AT, "has_record"), "true");
    assert!(tag(&sim, AT, "ticks_since_song_started").is_some());
    assert_eq!(prop(&sim, Pos::new(1, 3, 0), "power"), "15");
    assert_eq!(power(&sim), "1", "`JukeboxSongs.THIRTEEN`'s comparator output");
    assert_eq!((held(&sim, ABOVE, "music_disc_13"), held(&sim, ABOVE, "music_disc_cat")), (0, 1));
    // No slot is empty, so the record stays.
    put(&mut sim, ABOVE, "air");
    let full: Vec<(usize, &str, u32)> = (0..5).map(|s| (s, "stone", 1)).collect();
    hopper(&mut sim, BELOW, &full);
    sim.run(20);
    assert_eq!(prop(&sim, AT, "has_record"), "true");
    hopper(&mut sim, BELOW, &full[..4]);
    sim.run(20);
    assert_eq!(prop(&sim, AT, "has_record"), "false");
    assert_eq!(held(&sim, BELOW, "music_disc_13"), 1);
    assert_eq!((tag(&sim, AT, "RecordItem"), tag(&sim, AT, "ticks_since_song_started")), (None, None));
    assert_eq!(prop(&sim, Pos::new(1, 3, 0), "power"), "0");
}

/// `DecoratedPotBlockEntity` holds one stack of one kind, which a hopper adds to and takes from.
#[test]
fn hoppers_fill_and_empty_a_decorated_pot() {
    let mut sim = sim();
    put(&mut sim, AT, POT);
    comparator(&mut sim);
    hopper(&mut sim, ABOVE, &[(0, "stone", 2), (1, "dirt", 1)]);
    sim.run(60);
    let count = |sim: &Sim| match tag(sim, AT, "item") {
        Some(Nbt::Compound(m)) => m.get("count").cloned(),
        _ => None,
    };
    assert_eq!(count(&sim), Some(Nbt::Int(2)));
    assert_eq!((held(&sim, ABOVE, "stone"), held(&sim, ABOVE, "dirt")), (0, 1));
    // `getRedstoneSignalFromContainer`: 1 + floor(2 / 64 * 14).
    assert_eq!(power(&sim), "1");
    put(&mut sim, ABOVE, "air");
    hopper(&mut sim, BELOW, &[]);
    sim.run(30);
    assert_eq!((count(&sim), held(&sim, BELOW, "stone")), (None, 2));
    assert_eq!(power(&sim), "0");
}

/// `getTheItem` draws the pot's loot table before a hopper reads the slot.
#[test]
fn a_hopper_draws_a_pots_loot() {
    let mut sim = sim();
    put(&mut sim, AT, POT);
    load(&mut sim, AT, r#"{LootTable:"minecraft:pots/trial_chambers/corridor",LootTableSeed:7L}"#);
    hopper(&mut sim, BELOW, &[]);
    sim.run(1);
    assert_eq!(tag(&sim, AT, "LootTable"), None);
    let rdk_sim::world::Data::Container(inv) = &sim.block_entity(BELOW).unwrap().data else { panic!("no hopper") };
    assert_eq!(inv.items.iter().flatten().map(|s| s.count).sum::<u32>(), 1);
}

/// `ShelfBlockEntity`: three slots that take anything, first merging into the first; the
/// comparator reads a bit for each slot.
#[test]
fn hoppers_fill_and_empty_a_shelf() {
    let mut sim = sim();
    put(&mut sim, AT, SHELF);
    comparator(&mut sim);
    hopper(&mut sim, ABOVE, &[(0, "stone", 2), (1, "dirt", 1)]);
    sim.run(60);
    assert_eq!(slots(&sim), [(0, 2), (1, 1)]);
    assert_eq!(power(&sim), "3");
    put(&mut sim, ABOVE, "air");
    hopper(&mut sim, BELOW, &[]);
    sim.run(1);
    assert_eq!(slots(&sim), [(0, 1), (1, 1)]);
    sim.run(39);
    assert_eq!(slots(&sim), []);
    assert_eq!((held(&sim, BELOW, "stone"), held(&sim, BELOW, "dirt")), (2, 1));
    assert_eq!(power(&sim), "0");
}

/// `CrafterBlock.dispenseItem`: the book goes into the bookshelf in front.
#[test]
fn a_crafter_puts_a_book_in_a_bookshelf() {
    let mut sim = sim();
    put(&mut sim, AT, "chiseled_bookshelf[facing=north]");
    put(&mut sim, ABOVE, "crafter[crafting=false,orientation=down_north,triggered=false]");
    load(
        &mut sim,
        ABOVE,
        r#"{Items:[{Slot:0b,id:"minecraft:paper",count:1},{Slot:1b,id:"minecraft:paper",count:1},{Slot:2b,id:"minecraft:paper",count:1},{Slot:3b,id:"minecraft:leather",count:1}]}"#,
    );
    let power = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.set(Pos::new(1, 4, 0), power);
    sim.run(6);
    assert_eq!(slots(&sim), [(0, 1)]);
}

/// `ComposterBlock.OutputContainer`: taking the bone meal empties the composter at once, with a
/// `BLOCK_CHANGE`, and it is lost when the hopper has no place for it.
#[test]
fn a_composter_empties_as_its_bone_meal_is_taken() {
    let full = [(0, "stone", 1), (1, "dirt", 1), (2, "sand", 1), (3, "gravel", 1), (4, "glass", 1)];
    for (items, got) in [(&full[..], 0), (&full[..4], 1)] {
        let mut sim = sim();
        put(&mut sim, Pos::new(0, 1, 0), "stone");
        put(&mut sim, AT, "composter[level=8]");
        hopper(&mut sim, BELOW, items);
        put(&mut sim, Pos::new(3, 3, 0), "sculk_sensor");
        put(&mut sim, Pos::new(3, 3, 1), "comparator[facing=north]");
        put(&mut sim, Pos::new(3, 2, 1), "stone");
        put(&mut sim, Pos::new(3, 2, 2), "stone");
        put(&mut sim, Pos::new(3, 3, 2), "redstone_wire[north=side,south=side]");
        sim.run(1);
        assert_eq!((prop(&sim, AT, "level"), held(&sim, BELOW, "bone_meal")), ("0".into(), got));
        sim.run(12);
        assert_eq!(prop(&sim, Pos::new(3, 3, 2), "power"), "11", "`block_change` is heard");
    }
}

/// `ComposterBlock.InputContainer` takes one item and no more, so a crafter throws out the rest.
#[test]
fn a_crafter_puts_one_of_its_cookies_in_a_composter() {
    let mut sim = sim();
    put(&mut sim, AT, "composter[level=0]");
    put(&mut sim, ABOVE, "crafter[crafting=false,orientation=down_north,triggered=false]");
    load(
        &mut sim,
        ABOVE,
        r#"{Items:[{Slot:0b,id:"minecraft:wheat",count:1},{Slot:1b,id:"minecraft:cocoa_beans",count:1},{Slot:2b,id:"minecraft:wheat",count:1}]}"#,
    );
    let power = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.set(Pos::new(1, 4, 0), power);
    sim.run(6);
    let thrown: u32 = sim
        .entities()
        .iter()
        .filter_map(|e| if let rdk_sim::EntityKind::Item { stack, .. } = &e.kind { Some(stack.count) } else { None })
        .sum();
    assert_eq!((prop(&sim, AT, "level"), thrown), ("1".into(), 7));
}

/// `ChiseledBookShelfBlockEntity.removeItem` gives the whole stack, however many were asked for.
#[test]
fn a_hopper_takes_a_whole_stack_from_a_bookshelf_slot() {
    let mut sim = sim();
    put(&mut sim, Pos::new(0, 1, 0), "stone");
    put(&mut sim, AT, "chiseled_bookshelf[facing=north,slot_1_occupied=true]");
    load(&mut sim, AT, r#"{Items:[{Slot:1b,id:"minecraft:book",count:3}]}"#);
    hopper(&mut sim, BELOW, &[]);
    sim.run(1);
    assert_eq!((slots(&sim), held(&sim, BELOW, "book")), (vec![], 3));
}

/// `getRedstoneSignalFromContainer` adds the 54 slots of a double chest one after another in a
/// `float`: 27 slots at 4/5 and 27 at 1/5 come to just half, which two sums would miss.
#[test]
fn a_double_chest_is_summed_slot_by_slot() {
    let mut sim = sim();
    let right = Pos::new(1, 3, 0);
    for (pos, side, count) in [(AT, "left", 1), (right, "right", 4)] {
        put(&mut sim, pos, &format!("chest[facing=north,type={side}]"));
        let items: Vec<String> = (0..27)
            .map(|n| format!(r#"{{Slot:{n}b,id:"minecraft:stone",count:{count},components:{{"minecraft:max_stack_size":5}}}}"#))
            .collect();
        load(&mut sim, pos, &format!("{{Items:[{}]}}", items.join(",")));
    }
    comparator(&mut sim);
    sim.block_entity_changed(AT);
    sim.run(4);
    assert_eq!(power(&sim), "8");
}

fn place(sim: &mut Sim, pos: Pos, block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.place(pos, s).expect("placeable");
}

/// The record in a jukebox and the slot its playlist is at.
fn playing(sim: &Sim) -> (Option<String>, Option<Nbt>) {
    let record = match tag(sim, AT, "RecordItem") {
        Some(Nbt::Compound(m)) => match &m["id"] {
            Nbt::String(id) => Some(id.trim_start_matches("minecraft:music_disc_").to_string()),
            _ => None,
        },
        _ => None,
    };
    (record, tag(sim, AT, "playlist_position"))
}

const CHEST: &str = "chest[facing=north,type=single,waterlogged=false]";
/// A tick before `cat` (3700 ticks) and `13` (3560) are over, which is 20 ticks after their length.
const CAT_ENDS: &str = "{RecordItem:{id:\"minecraft:music_disc_cat\",count:1},ticks_since_song_started:3720L}";

/// `JukeboxBlock.updateShape`, `JukeboxBlockEntity.tickWithoutRecord` and `tryToAdvancePlaylist`:
/// under a chest a jukebox takes the next record after the last slot, and gives the one it had for
/// it. It plays again before its neighbours hear, so its signal stays.
#[test]
fn a_jukebox_under_a_chest_plays_its_records_in_turn() {
    let mut sim = sim();
    place(&mut sim, AT, "jukebox");
    place(&mut sim, Pos::new(AT.x - 1, AT.y, AT.z), "redstone_lamp");
    place(&mut sim, ABOVE, CHEST);
    assert_eq!(prop(&sim, AT, "playlist_mode"), "true");
    load(
        &mut sim,
        ABOVE,
        "{Items:[{Slot:1b,id:\"minecraft:stone\",count:1},{Slot:2b,id:\"minecraft:music_disc_cat\",count:1},\
         {Slot:5b,id:\"minecraft:music_disc_13\",count:1}]}",
    );
    sim.run(2);
    assert_eq!(playing(&sim), (Some("cat".into()), Some(Nbt::Int(2))));
    assert_eq!(prop(&sim, AT, "has_record"), "true");
    assert_eq!((held(&sim, ABOVE, "music_disc_cat"), held(&sim, ABOVE, "music_disc_13")), (0, 1));
    let lamp = Pos::new(AT.x - 1, AT.y, AT.z);
    assert_eq!(prop(&sim, lamp, "lit"), "true");
    // Over: the next is in slot 5, and `cat` goes there.
    let ends = CAT_ENDS.replace('}', "").replace("count:1", "count:1}") + ",playlist_position:2}";
    load(&mut sim, AT, &ends);
    for _ in 0..8 {
        sim.run(1);
        assert_eq!(prop(&sim, lamp, "lit"), "true");
    }
    assert_eq!(playing(&sim), (Some("13".into()), Some(Nbt::Int(5))));
    assert_eq!((held(&sim, ABOVE, "music_disc_cat"), held(&sim, ABOVE, "music_disc_13")), (1, 0));
    // Without the chest it is a plain jukebox again.
    sim.mine(ABOVE);
    assert_eq!(prop(&sim, AT, "playlist_mode"), "false");
}

/// `tryToAdvancePlaylist` with no record in the chest: the jukebox plays its own again.
#[test]
fn a_jukebox_under_an_empty_chest_plays_its_record_again() {
    for (above, ticks) in [(CHEST, true), ("barrel", false), ("chest[facing=north,type=left,waterlogged=false]", false)] {
        let mut sim = sim();
        place(&mut sim, AT, "jukebox[has_record=true]");
        put(&mut sim, ABOVE, above);
        put(&mut sim, Pos::new(AT.x + 1, AT.y, AT.z), "stone");
        sim.mine(Pos::new(AT.x + 1, AT.y, AT.z));
        assert_eq!(prop(&sim, AT, "playlist_mode"), ticks.to_string(), "{above}");
        load(&mut sim, AT, CAT_ENDS);
        sim.run(5);
        assert_eq!(playing(&sim).0.as_deref(), Some("cat"));
        assert_eq!(tag(&sim, AT, "ticks_since_song_started").is_some(), ticks, "{above}");
    }
}

/// `JukeboxBlockEntity.popOutTheItem` in playlist mode: the record comes out past the chest's lid,
/// at no chance spot, and the next one goes in.
#[test]
fn a_playlist_throws_its_record_out_over_the_chest() {
    let mut sim = sim();
    place(&mut sim, AT, "jukebox[has_record=true]");
    place(&mut sim, ABOVE, CHEST);
    load(&mut sim, ABOVE, "{Items:[{Slot:0b,id:\"minecraft:music_disc_13\",count:1}]}");
    load(&mut sim, AT, "{RecordItem:{id:\"minecraft:music_disc_cat\",count:1}}");
    assert!(sim.use_block(AT, Dir::North));
    let e = &sim.entities()[0];
    assert_eq!(e.pos, [AT.x as f64 + 0.5, AT.y as f64 + 2.2f32 as f64, AT.z as f64 + 0.5]);
    assert_eq!(playing(&sim).0, None);
    sim.run(1);
    assert_eq!(playing(&sim).0.as_deref(), Some("13"));
}
