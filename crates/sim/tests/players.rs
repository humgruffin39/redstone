//! What a player's clicks with an item, breaks and hits do, written from the game's `useItemOn`,
//! `playerWillDestroy`, `playerDestroy`, `destroy` and `attack`.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{EntityKind, Rules, Sim};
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

struct T {
    sim: Sim,
}

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

impl T {
    /// A stone floor at y 0.
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..24 {
            for z in -3..6 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(p(at), s);
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(p(at))).to_string()
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(p(at)), key).unwrap_or("-").to_string()
    }

    /// Right-clicks the middle of a face of `at` holding a full stack of `item`, looking `look`.
    fn use_with(&mut self, item: &str, at: (i32, i32, i32), face: Dir, look: Dir) -> bool {
        let c = p(at);
        let v = Pos::new(0, 0, 0).offset(face);
        let hit = [c.x as f64 + 0.5 + v.x as f64 * 0.5, c.y as f64 + 0.5 + v.y as f64 * 0.5, c.z as f64 + 0.5 + v.z as f64 * 0.5];
        let held = self.sim.held(item);
        self.sim.use_item_on(c, &held, face, hit, look)
    }

    fn mine_with(&mut self, at: (i32, i32, i32), tool: &str) -> bool {
        let tool = self.sim.held(tool);
        self.sim.mine_with(p(at), Some(&tool))
    }

    fn items(&self) -> Vec<(String, u32)> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } => Some((stack.item.clone(), stack.count)),
                _ => None,
            })
            .collect()
    }

    /// The states dropped since the last call, whatever their loot tables give.
    fn dropped(&mut self) -> Vec<String> {
        self.sim.take_dropped().into_iter().map(|d| d.state).collect()
    }

    fn primed_tnt(&self) -> usize {
        self.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::PrimedTnt { .. })).count()
    }
}

#[test]
fn buckets_and_bottles_fill_and_empty_a_cauldron() {
    let mut t = T::new();
    t.put((0, 1, 0), "cauldron");
    assert!(t.use_with("water_bucket", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "water_cauldron[level=3]");
    assert!(t.use_with("glass_bottle", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((0, 1, 0), "level"), "2");
    // `fillBucket` only takes a full cauldron: the bucket goes on to its own use.
    assert!(!t.use_with("bucket", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((0, 1, 0), "level"), "2");
    assert!(t.use_with("glass_bottle", (0, 1, 0), Dir::Up, Dir::North));
    assert!(t.use_with("glass_bottle", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "cauldron");
    assert!(t.use_with("lava_bucket", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "lava_cauldron");
    assert!(t.use_with("bucket", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "cauldron");
    // Lava poured under water is used up and leaves the cauldron empty.
    t.put((0, 2, 0), "water[level=0]");
    assert!(t.use_with("lava_bucket", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "cauldron");
}

#[test]
fn candles_go_on_cakes_and_plants_into_pots() {
    let mut t = T::new();
    t.put((0, 1, 0), "cake");
    assert!(t.use_with("red_candle", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((0, 1, 0)), "red_candle_cake[lit=false]");
    // A bitten cake takes no candle.
    t.put((2, 1, 0), "cake[bites=1]");
    t.use_with("red_candle", (2, 1, 0), Dir::Up, Dir::North);
    assert_eq!(t.name((2, 1, 0)), "cake[bites=1]");
    t.put((4, 1, 0), "flower_pot");
    assert!(t.use_with("oak_sapling", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((4, 1, 0)), "potted_oak_sapling");
    // A full pot takes nothing more, but the click is used.
    assert!(t.use_with("dandelion", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((4, 1, 0)), "potted_oak_sapling");
}

#[test]
fn a_record_plays_in_a_jukebox_and_a_book_lies_on_a_lectern() {
    let mut t = T::new();
    t.put((0, 1, 0), "jukebox[has_record=false]");
    t.put((1, 1, 0), "redstone_lamp[lit=false]");
    assert!(t.use_with("music_disc_cat", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((0, 1, 0), "has_record"), "true");
    // A playing jukebox gives power, which lights the lamp beside it.
    assert_eq!(t.prop((1, 1, 0), "lit"), "true");
    // An empty hand takes the record out again.
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "has_record"), "false");
    assert_eq!(t.items(), vec![("minecraft:music_disc_cat".to_string(), 1)]);

    t.put((4, 1, 0), "lectern[facing=north,has_book=false,powered=false]");
    // Anything else tries the empty hand, which an empty lectern consumes.
    assert!(t.use_with("stick", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((4, 1, 0), "has_book"), "false");
    assert!(t.use_with("writable_book", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((4, 1, 0), "has_book"), "true");
}

#[test]
fn shears_carve_a_pumpkin_and_flint_and_steel_lights_tnt() {
    let mut t = T::new();
    t.put((0, 1, 0), "pumpkin");
    assert!(t.use_with("shears", (0, 1, 0), Dir::East, Dir::West));
    assert_eq!(t.name((0, 1, 0)), "carved_pumpkin[facing=east]");
    assert_eq!(t.items(), vec![("minecraft:pumpkin_seeds".to_string(), 4)]);
    // The top faces the player.
    t.put((2, 1, 0), "pumpkin");
    t.use_with("shears", (2, 1, 0), Dir::Up, Dir::North);
    assert_eq!(t.prop((2, 1, 0), "facing"), "south");

    t.put((4, 1, 0), "tnt[unstable=false]");
    assert!(t.use_with("flint_and_steel", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.name((4, 1, 0)), "air");
    assert_eq!(t.primed_tnt(), 1);
    // Other items pass the click on.
    t.put((6, 1, 0), "tnt[unstable=false]");
    assert!(!t.use_with("stick", (6, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.primed_tnt(), 1);
}

#[test]
fn glowstone_charges_an_anchor_and_compost_fills_a_composter() {
    let mut t = T::new();
    t.put((0, 1, 0), "respawn_anchor[charges=0]");
    assert!(t.use_with("glowstone", (0, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((0, 1, 0), "charges"), "1");
    t.put((2, 1, 0), "composter[level=0]");
    assert!(t.use_with("pumpkin_pie", (2, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((2, 1, 0), "level"), "1");
    // A shovel puts a campfire out.
    t.put((4, 1, 0), "campfire[facing=north,lit=true,signal_fire=false,waterlogged=false]");
    assert!(t.use_with("iron_shovel", (4, 1, 0), Dir::Up, Dir::North));
    assert_eq!(t.prop((4, 1, 0), "lit"), "false");
}

#[test]
fn books_fill_the_slot_clicked_and_shears_take_honey() {
    let mut t = T::new();
    let shelf = "chiseled_bookshelf[facing=north,slot_0_occupied=false,slot_1_occupied=false,\
        slot_2_occupied=false,slot_3_occupied=false,slot_4_occupied=false,slot_5_occupied=false]";
    t.put((0, 1, 0), shelf);
    // The middle of the north face is the top row's middle slot.
    let held = t.sim.held("book");
    assert!(t.sim.use_item_on(p((0, 1, 0)), &held, Dir::North, [0.5, 1.75, 0.0], Dir::South));
    assert_eq!(t.prop((0, 1, 0), "slot_1_occupied"), "true");

    t.put((2, 1, 0), "beehive[facing=north,honey_level=5]");
    assert!(t.use_with("shears", (2, 1, 0), Dir::North, Dir::South));
    assert_eq!(t.prop((2, 1, 0), "honey_level"), "0");
    assert_eq!(t.items(), vec![("minecraft:honeycomb".to_string(), 3)]);
}

#[test]
fn hitting_lights_redstone_ore_and_moves_a_dragon_egg() {
    let mut t = T::new();
    t.put((0, 1, 0), "redstone_ore[lit=false]");
    t.sim.attack(p((0, 1, 0)));
    assert_eq!(t.prop((0, 1, 0), "lit"), "true");
    t.put((8, 1, 2), "dragon_egg");
    t.sim.attack(p((8, 1, 2)));
    assert_eq!(t.name((8, 1, 2)), "air");
    let eggs = t.sim.blocks().filter(|&(_, s)| t.sim.data().name(s) == "dragon_egg").count();
    assert_eq!(eggs, 1);
}

#[test]
fn ice_melts_over_stone_and_a_turtle_egg_breaks_one_at_a_time() {
    let mut t = T::new();
    t.put((0, 1, 0), "ice");
    assert!(t.sim.mine(p((0, 1, 0))));
    assert_eq!(t.name((0, 1, 0)), "water[level=0]");
    // Over air it only goes.
    t.put((2, 2, 0), "ice");
    assert!(t.sim.mine(p((2, 2, 0))));
    assert_eq!(t.name((2, 2, 0)), "air");
    t.put((4, 1, 0), "turtle_egg[eggs=3,hatch=0]");
    assert!(t.sim.mine(p((4, 1, 0))));
    assert_eq!(t.name((4, 1, 0)), "turtle_egg[eggs=2,hatch=0]");
}

#[test]
fn tall_plants_and_doors_drop_once_and_stone_broken_by_hand_drops_nothing() {
    let mut t = T::new();
    t.put((0, 0, 0), "grass_block[snowy=false]");
    t.put((0, 1, 0), "rose_bush[half=lower]");
    t.put((0, 2, 0), "rose_bush[half=upper]");
    t.sim.take_dropped();
    assert!(t.sim.mine(p((0, 2, 0))));
    assert_eq!((t.name((0, 1, 0)), t.name((0, 2, 0))), ("air".to_string(), "air".to_string()));
    let dropped: Vec<String> = t.sim.take_dropped().into_iter().map(|d| d.state).collect();
    // The upper half drops first, by `playerWillDestroy`, then the lower half as its shape
    // update breaks it; the loot table gives the item for the lower half only.
    assert_eq!(dropped, vec!["rose_bush[half=upper]".to_string(), "rose_bush[half=lower]".to_string()]);

    let door = "iron_door[facing=north,half=HALF,hinge=left,open=false,powered=false]";
    t.put((2, 1, 0), &door.replace("HALF", "lower"));
    t.put((2, 2, 0), &door.replace("HALF", "upper"));
    assert!(t.sim.mine(p((2, 2, 0))));
    assert_eq!((t.name((2, 1, 0)), t.name((2, 2, 0))), ("air".to_string(), "air".to_string()));
    // An iron door needs no tool in 26.3: taking the upper half breaks the lower one by its shape
    // update first, then the upper half drops by `playerDestroy`; the loot table gives the item
    // for the lower half only.
    assert_eq!(t.dropped(), vec![door.replace("HALF", "lower"), door.replace("HALF", "upper")]);

    // Stone needs a pickaxe for its drops.
    t.put((4, 1, 0), "stone");
    assert!(t.sim.mine(p((4, 1, 0))));
    assert_eq!(t.name((4, 1, 0)), "air");
    assert!(t.dropped().is_empty());
    t.put((4, 1, 0), "stone");
    let pick = t.sim.held("minecraft:wooden_pickaxe");
    assert!(t.sim.mine_with(p((4, 1, 0)), Some(&pick)));
    assert_eq!(t.dropped(), vec!["stone".to_string()]);
}

#[test]
fn obsidian_drops_only_for_a_diamond_pickaxe() {
    let mut t = T::new();
    t.put((2, 1, 0), "obsidian");
    t.dropped();
    assert!(t.sim.mine(p((2, 1, 0))));
    assert!(t.dropped().is_empty());
    t.put((0, 1, 0), "stone");
    assert!(t.mine_with((0, 1, 0), "wooden_pickaxe"));
    assert_eq!(t.dropped(), vec!["stone".to_string()]);
    t.put((2, 1, 0), "obsidian");
    t.mine_with((2, 1, 0), "iron_pickaxe");
    assert!(t.dropped().is_empty());
    t.put((2, 1, 0), "obsidian");
    t.mine_with((2, 1, 0), "diamond_pickaxe");
    assert_eq!(t.dropped(), vec!["obsidian".to_string()]);
}

#[test]
fn a_pickaxe_cracks_a_pot_and_unstable_tnt_lights_when_broken() {
    let mut t = T::new();
    t.put((0, 1, 0), "decorated_pot[cracked=false,facing=north,waterlogged=false]");
    t.sim.take_dropped();
    assert!(t.mine_with((0, 1, 0), "iron_pickaxe"));
    let dropped: Vec<String> = t.sim.take_dropped().into_iter().map(|d| d.state).collect();
    assert_eq!(dropped, vec!["decorated_pot[cracked=true,facing=north,waterlogged=false]".to_string()]);
    t.put((2, 1, 0), "tnt[unstable=true]");
    assert!(t.sim.mine(p((2, 1, 0))));
    assert_eq!(t.primed_tnt(), 1);
}

#[test]
fn shears_disarm_tripwire_so_cutting_it_sets_nothing_off() {
    let line = |shears: bool| {
        let mut t = T::new();
        t.put((-1, 1, 0), "stone");
        t.put((0, 1, 0), "tripwire_hook[attached=true,facing=east,powered=false]");
        t.put((1, 1, 0), "tripwire[attached=true,disarmed=false,east=true,north=false,powered=false,south=false,west=true]");
        t.put((2, 1, 0), "tripwire_hook[attached=true,facing=west,powered=false]");
        t.put((3, 1, 0), "stone");
        if shears {
            t.mine_with((1, 1, 0), "shears");
        } else {
            t.sim.mine(p((1, 1, 0)));
        }
        t.prop((0, 1, 0), "powered")
    };
    assert_eq!(line(false), "true");
    assert_eq!(line(true), "false");
}

#[test]
fn a_creative_player_breaking_a_bed_s_foot_takes_its_head() {
    let mut t = T::new();
    t.put((0, 1, 0), "red_bed[facing=east,occupied=false,part=foot]");
    t.put((1, 1, 0), "red_bed[facing=east,occupied=false,part=head]");
    t.sim.player_mut().creative = true;
    t.sim.take_dropped();
    assert!(t.sim.mine(p((0, 1, 0))));
    assert_eq!(t.name((1, 1, 0)), "air");
    // The head goes without drops; the foot then breaks by its shape update before the player's
    // own removal, and its loot table gives nothing.
    assert_eq!(t.dropped(), vec!["red_bed[facing=east,occupied=false,part=foot]".to_string()]);
}
