//! What a player's clicks do, written from the game's `getStateForPlacement`, `canBeReplaced`,
//! `setPlacedBy`, `useItemOn` and `useWithoutItem`.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos, StatePattern};
use rdk_sim::{Click, EntityKind, LivingOptions, PlayerOptions, Rules, Sim, Slot};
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

    /// Right-clicks the middle of a face of `clicked` with the item for `block`, looking `look`
    /// and `up` of the way up a side face. Returns where the block went.
    fn click_at(&mut self, block: &str, clicked: (i32, i32, i32), face: Dir, look: Dir, up: f64) -> Option<Pos> {
        let c = p(clicked);
        let v = face.vec();
        let y = if face.is_horizontal() { c.y as f64 + up } else { c.y as f64 + 0.5 + v.y as f64 * 0.5 };
        let hit = [c.x as f64 + 0.5 + v.x as f64 * 0.5, y, c.z as f64 + 0.5 + v.z as f64 * 0.5];
        let click = Click { clicked: c, face, hit, look, pitch: 0.0, sneak: false, supported: true, rot: None };
        let b = self.sim.data().block_index(&format!("minecraft:{block}")).unwrap();
        self.sim.place_click(b, &click).map(|(at, _)| at)
    }

    fn click(&mut self, block: &str, clicked: (i32, i32, i32), face: Dir, look: Dir) -> Option<Pos> {
        self.click_at(block, clicked, face, look, 0.5)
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
}

#[test]
fn slabs_take_the_half_clicked_and_join_into_a_double_slab() {
    let mut t = T::new();
    assert_eq!(t.click("stone_slab", (0, 0, 0), Dir::Up, Dir::Down), Some(p((0, 1, 0))));
    assert_eq!(t.name((0, 1, 0)), "stone_slab[type=bottom,waterlogged=false]");
    // `SlabBlock.canBeReplaced`: the top of a bottom slab, clicked with the same slab, takes it.
    assert_eq!(t.click("stone_slab", (0, 1, 0), Dir::Up, Dir::Down), Some(p((0, 1, 0))));
    assert_eq!(t.name((0, 1, 0)), "stone_slab[type=double,waterlogged=false]");
    // The upper half of a side face gives a top slab.
    t.put((2, 1, 0), "stone");
    assert_eq!(t.click_at("stone_slab", (2, 1, 0), Dir::East, Dir::West, 0.75), Some(p((3, 1, 0))));
    assert_eq!(t.prop((3, 1, 0), "type"), "top");
}

#[test]
fn logs_lie_along_the_clicked_face_and_stairs_take_water() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone");
    t.click("oak_log", (0, 1, 0), Dir::East, Dir::West);
    assert_eq!(t.name((1, 1, 0)), "oak_log[axis=x]");
    t.put((5, 1, 0), "water[level=0]");
    t.click("oak_stairs", (5, 0, 0), Dir::Up, Dir::North);
    assert_eq!(t.prop((5, 1, 0), "waterlogged"), "true");
    assert_eq!(t.prop((5, 1, 0), "facing"), "north");
}

#[test]
fn beds_and_tall_plants_place_their_other_half() {
    let mut t = T::new();
    t.click("red_bed", (0, 0, 0), Dir::Up, Dir::East);
    assert_eq!(t.name((0, 1, 0)), "red_bed[facing=east,occupied=false,part=foot]");
    assert_eq!(t.name((1, 1, 0)), "red_bed[facing=east,occupied=false,part=head]");
    t.put((4, 0, 0), "grass_block[snowy=false]");
    t.click("rose_bush", (4, 0, 0), Dir::Up, Dir::North);
    assert_eq!(t.name((4, 1, 0)), "rose_bush[half=lower]");
    assert_eq!(t.name((4, 2, 0)), "rose_bush[half=upper]");
    // `DoublePlantBlock.getStateForPlacement`: nothing goes under a block that stays.
    t.put((6, 0, 0), "grass_block[snowy=false]");
    t.put((6, 2, 0), "stone");
    assert_eq!(t.click("rose_bush", (6, 0, 0), Dir::Up, Dir::North), None);
}

#[test]
fn torches_signs_and_banners_go_on_the_wall_they_are_clicked_against() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone");
    t.click("torch", (0, 1, 0), Dir::East, Dir::West);
    assert_eq!(t.name((1, 1, 0)), "wall_torch[facing=east]");
    t.click("torch", (3, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((3, 1, 0)), "torch");
    // `StandingSignBlock`: the sign turns to face the player, sixteen steps round.
    t.click("oak_sign", (5, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((5, 1, 0)), "oak_sign[rotation=8,waterlogged=false]");
    t.put((7, 1, 0), "stone");
    t.click("oak_sign", (7, 1, 0), Dir::South, Dir::North);
    assert_eq!(t.name((7, 1, 1)), "oak_wall_sign[facing=south,waterlogged=false]");
    t.click("white_banner", (9, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((9, 1, 0)), "white_banner[rotation=8]");
    // `SkullBlock`: a head faces the way the player does.
    t.click("skeleton_skull", (11, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((11, 1, 0), "rotation"), "0");
}

#[test]
fn candles_snow_and_pickles_add_to_what_is_there() {
    let mut t = T::new();
    t.click("candle", (0, 0, 0), Dir::Up, Dir::Down);
    t.click("candle", (0, 1, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((0, 1, 0), "candles"), "2");
    t.click("snow", (2, 0, 0), Dir::Up, Dir::Down);
    t.click("snow", (2, 1, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((2, 1, 0)), "snow[layers=2]");
    // `SnowLayerBlock.canBeReplaced`: the side of a snow layer does not take more snow.
    assert_eq!(t.click("snow", (2, 1, 0), Dir::North, Dir::South), Some(p((2, 1, -1))));
}

#[test]
fn ladders_lanterns_and_vines_hang_from_what_holds_them() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone");
    t.click("ladder", (0, 1, 0), Dir::East, Dir::West);
    assert_eq!(t.name((1, 1, 0)), "ladder[facing=east,waterlogged=false]");
    t.put((3, 3, 0), "stone");
    t.click("lantern", (3, 3, 0), Dir::Down, Dir::Up);
    assert_eq!(t.name((3, 2, 0)), "lantern[hanging=true,waterlogged=false]");
    t.put((5, 2, 0), "stone");
    t.click("vine", (5, 2, 0), Dir::South, Dir::North);
    assert_eq!(t.name((5, 2, 1)), "vine[east=false,north=true,south=false,up=false,west=false]");
    // `LanternBlock`: on the floor when looking down.
    t.click("lantern", (7, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((7, 1, 0), "hanging"), "false");
}

#[test]
fn facing_blocks_turn_to_the_player() {
    let mut t = T::new();
    t.click("furnace", (0, 0, 0), Dir::Up, Dir::North);
    assert_eq!(t.prop((0, 1, 0), "facing"), "south");
    t.click("anvil", (2, 0, 0), Dir::Up, Dir::North);
    assert_eq!(t.prop((2, 1, 0), "facing"), "east");
    t.click("barrel", (4, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((4, 1, 0), "facing"), "up");
    t.click("end_rod", (6, 0, 0), Dir::Up, Dir::Down);
    t.click("end_rod", (6, 1, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((6, 2, 0), "facing"), "down", "an end rod on an end rod facing the same way turns round");
    t.click("oak_leaves", (8, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((8, 1, 0), "persistent"), "true");
    assert_eq!(t.prop((8, 1, 0), "distance"), "7");
}

#[test]
fn cake_is_eaten_only_by_a_hungry_player() {
    let mut t = T::new();
    t.put((0, 1, 0), "cake[bites=0]");
    assert!(!t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "bites"), "0");
    t.sim.player_mut().hungry = true;
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "bites"), "1");
    t.put((2, 1, 0), "cake[bites=6]");
    t.sim.use_block(p((2, 1, 0)), Dir::North);
    assert_eq!(t.name((2, 1, 0)), "air");
}

#[test]
fn an_empty_hand_puts_candles_out_and_lights_redstone_ore() {
    let mut t = T::new();
    t.put((0, 1, 0), "candle[candles=1,lit=true,waterlogged=false]");
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "lit"), "false");
    t.put((2, 1, 0), "redstone_ore[lit=false]");
    assert!(t.sim.use_block(p((2, 1, 0)), Dir::North));
    assert_eq!(t.prop((2, 1, 0), "lit"), "true");
    t.put((4, 1, 0), "copper_golem_statue[copper_golem_pose=standing,facing=north,waterlogged=false]");
    t.sim.use_block(p((4, 1, 0)), Dir::North);
    assert_eq!(t.prop((4, 1, 0), "copper_golem_pose"), "sitting");
}

#[test]
fn a_full_composter_gives_bone_meal_and_empties() {
    let mut t = T::new();
    t.put((0, 1, 0), "composter[level=8]");
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "level"), "0");
    assert_eq!(t.items(), vec![("minecraft:bone_meal".to_string(), 1)]);
    t.put((2, 1, 0), "composter[level=3]");
    assert!(!t.sim.use_block(p((2, 1, 0)), Dir::North));
}

#[test]
fn a_jukebox_throws_its_record_out() {
    let mut t = T::new();
    t.put((0, 1, 0), "jukebox[has_record=true]");
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt("{RecordItem:{id:\"minecraft:music_disc_cat\",count:1}}").unwrap());
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.prop((0, 1, 0), "has_record"), "false");
    assert_eq!(t.items(), vec![("minecraft:music_disc_cat".to_string(), 1)]);
}

#[test]
fn a_playing_jukebox_powers_its_neighbours_until_the_song_ends() {
    let mut t = T::new();
    t.put((0, 1, 0), "jukebox[has_record=true]");
    let tag = "{RecordItem:{id:\"minecraft:music_disc_cat\",count:1},ticks_since_song_started:3700L}";
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt(tag).unwrap());
    t.put((1, 1, 0), "redstone_lamp[lit=true]");
    t.sim.run(15);
    assert_eq!(t.prop((1, 1, 0), "lit"), "true", "cat lasts 3700 ticks and plays 20 more");
    t.sim.run(15);
    assert_eq!(t.prop((1, 1, 0), "lit"), "false");
    assert_eq!(t.prop((0, 1, 0), "has_record"), "true", "the record stays in");
}

/// `JukeboxBlockEntity.loadAdditional` takes `ticks_since_song_started` only with a record whose
/// song is not over. The game's own upgrade of an old jukebox leaves the ticks without a record.
#[test]
fn a_loaded_jukebox_plays_only_a_song_its_record_has_left() {
    let cat = "RecordItem:{id:\"minecraft:music_disc_cat\",count:1},";
    let cases = [
        ("", 2, "false"),
        ("RecordItem:{id:\"minecraft:stone\",count:1},", 2, "false"),
        (cat, 2, "true"),
        (cat, 3719, "true"),
        (cat, 3720, "false"),
    ];
    for (record, ticks, lit) in cases {
        let mut t = T::new();
        t.put((0, 1, 0), &format!("jukebox[has_record={}]", !record.is_empty()));
        let tag = format!("{{{record}ticks_since_song_started:{ticks}L}}");
        t.sim.load_block_entity(p((0, 1, 0)), from_snbt(&tag).unwrap());
        assert!(t.sim.place(p((1, 1, 0)), t.s("redstone_lamp")).is_some());
        assert_eq!(t.prop((1, 1, 0), "lit"), lit, "{tag}");
    }
}

/// A block powered from below holds a hopper beside it and a sticky piston above it. Once another
/// piston pulls the block away, its neighbours hear in the order west, east, down, up, north, south:
/// the hopper opens at once, and the piston above pulls back at its own block event. The jukebox
/// under the hopper has song ticks but no record, as an upgraded schematic does, and gives no power.
#[test]
fn a_hopper_opens_before_the_piston_above_a_pulled_block_retracts() {
    let mut t = T::new();
    for (at, s) in [
        ((0, 2, 0), "sticky_piston[extended=true,facing=south]"),
        ((0, 2, 1), "piston_head[facing=south,short=false,type=sticky]"),
        ((0, 2, -1), "lever[face=wall,facing=north,powered=true]"),
        ((0, 2, 2), "red_terracotta"),
        ((1, 1, 2), "jukebox[has_record=false]"),
        ((0, 1, 2), "redstone_wall_torch[facing=west,lit=true]"),
        ((1, 2, 2), "hopper[enabled=false,facing=east]"),
        ((0, 3, 2), "sticky_piston[extended=true,facing=south]"),
        ((0, 3, 3), "piston_head[facing=south,short=false,type=sticky]"),
    ] {
        t.put(at, s);
    }
    t.sim.load_block_entity(p((1, 1, 2)), from_snbt("{ticks_since_song_started:2L}").unwrap());
    t.sim.watch(vec![rdk_core::Area::new(p((-1, 1, -2)), p((3, 5, 6)))]);
    t.sim.use_block(p((0, 2, -1)), Dir::South);
    t.sim.run(4);
    let changes = t.sim.take_changes();
    let at = |pos, to: &str| {
        let found = changes.iter().position(|c| c.pos == p(pos) && t.sim.data().name(c.to).contains(to));
        found.unwrap_or_else(|| panic!("no change of {pos:?} to {to}"))
    };
    let pulled = at((0, 2, 2), "air");
    assert_eq!(at((1, 2, 2), "enabled=true"), pulled + 1);
    assert_eq!(at((0, 3, 2), "moving_piston"), pulled + 2);
}

#[test]
fn a_bell_rings_only_from_its_sides() {
    let mut t = T::new();
    t.put((0, 1, 0), "bell[attachment=floor,facing=north,powered=false]");
    let at = p((0, 1, 0));
    assert!(!t.sim.use_block(at, Dir::North), "the top of a bell does not ring it");
    assert!(!t.sim.use_block_on(at, Dir::East, [1.0, 1.5, 0.5], Dir::West), "a floor bell rings only front or back");
    assert!(t.sim.use_block_on(at, Dir::North, [0.5, 1.5, 0.0], Dir::South));
}

#[test]
fn pots_berries_anchors_and_bookshelves_give_up_what_they_hold() {
    let mut t = T::new();
    t.put((0, 1, 0), "potted_poppy");
    assert!(t.sim.use_block(p((0, 1, 0)), Dir::North));
    assert_eq!(t.name((0, 1, 0)), "flower_pot");
    t.put((2, 0, 0), "grass_block[snowy=false]");
    t.put((2, 1, 0), "sweet_berry_bush[age=3]");
    assert!(t.sim.use_block(p((2, 1, 0)), Dir::North));
    assert_eq!(t.prop((2, 1, 0), "age"), "1");
    assert_eq!(t.items().len(), 2);
    t.put((4, 1, 0), "respawn_anchor[charges=1]");
    assert!(t.sim.use_block(p((4, 1, 0)), Dir::North));
    assert_eq!(t.name((4, 1, 0)), "air", "outside the Nether a charged anchor blows up");
    let shelf = "chiseled_bookshelf[facing=north,slot_0_occupied=true,slot_1_occupied=false,slot_2_occupied=false,\
                 slot_3_occupied=false,slot_4_occupied=false,slot_5_occupied=false]";
    t.put((6, 1, 0), shelf);
    t.sim.load_block_entity(p((6, 1, 0)), from_snbt("{Items:[{Slot:0b,id:\"minecraft:book\",count:1}]}").unwrap());
    // Slot 0 is the top left seen from the front, the north face's high-x end.
    assert!(t.sim.use_block_on(p((6, 1, 0)), Dir::North, [6.9, 1.75, 0.0], Dir::South));
    assert_eq!(t.prop((6, 1, 0), "slot_0_occupied"), "false");
}

#[test]
fn a_path_under_a_block_turns_to_dirt_and_plants_take_a_body() {
    let mut t = T::new();
    t.put((0, 2, 0), "stone");
    t.click("dirt_path", (0, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((0, 1, 0)), "dirt");
    t.click("dirt_path", (2, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.name((2, 1, 0)), "dirt_path");
    // `GrowingPlantBlock`: a weeping vine hung under stone is a tip, of an age drawn by chance.
    t.put((4, 4, 0), "stone");
    t.click("weeping_vines", (4, 4, 0), Dir::Down, Dir::Up);
    assert!(t.name((4, 3, 0)).starts_with("weeping_vines[age="));
    assert!(t.sim.notes().iter().any(|n| n.what.contains("age drawn by chance")));
    t.click("grindstone", (6, 0, 0), Dir::Up, Dir::Down);
    assert_eq!(t.prop((6, 1, 0), "face"), "floor");
}

#[test]
fn a_dragon_egg_teleports_onto_something_near_by() {
    let mut t = T::new();
    t.put((8, 1, 2), "dragon_egg");
    assert!(t.sim.use_block(p((8, 1, 2)), Dir::North));
    assert_eq!(t.name((8, 1, 2)), "air");
    let eggs: Vec<Pos> = t.sim.blocks().filter(|(_, s)| t.sim.data().name(*s) == "dragon_egg").map(|(q, _)| q).collect();
    assert_eq!(eggs.len(), 1);
    let e = eggs[0];
    assert!((e.x - 8).abs() <= 15 && (e.y - 1).abs() <= 7 && (e.z - 2).abs() <= 15);
    assert_ne!(t.sim.data().name(t.sim.get(e.below())), "air", "it lands on something");
}

#[test]
fn berry_counts_and_dry_coral_waits_are_drawn_within_the_game_s_range() {
    let mut counts = std::collections::BTreeSet::new();
    let mut waits = std::collections::BTreeSet::new();
    for seed in 0..60 {
        let mut t = T::new();
        t.sim.seed(seed);
        t.put((2, 0, 0), "grass_block[snowy=false]");
        t.put((2, 1, 0), "sweet_berry_bush[age=2]");
        assert!(t.sim.use_block(p((2, 1, 0)), Dir::North));
        let n: u32 = t.items().iter().map(|(_, c)| c).sum();
        counts.insert(n);
        t.click("brain_coral_block", (6, 0, 0), Dir::Up, Dir::Down);
        let tick = t.sim.scheduled().into_iter().find(|k| k.pos == p((6, 1, 0))).expect("a dry coral checks again");
        waits.insert(tick.trigger);
    }
    assert_eq!(counts.into_iter().collect::<Vec<_>>(), [1, 2]);
    assert!(waits.iter().all(|w| (60..=99).contains(w)), "{waits:?}");
    assert!(waits.len() > 10);
}

#[test]
fn a_pale_moss_carpet_by_a_wall_sometimes_grows_a_top_layer() {
    let mut grew = 0;
    for seed in 0..40 {
        let mut t = T::new();
        t.sim.seed(seed);
        t.put((10, 1, 1), "stone");
        t.put((10, 2, 1), "stone");
        t.click("pale_moss_carpet", (10, 0, 0), Dir::Up, Dir::Down);
        assert!(t.name((10, 1, 0)).starts_with("pale_moss_carpet"));
        let top = t.name((10, 2, 0));
        if top != "air" {
            assert!(top.contains("bottom=false") && top.contains("south=low"), "{top}");
            grew += 1;
        }
    }
    // One side to keep, kept on a coin flip.
    assert!((10..=30).contains(&grew), "{grew} of 40");
}

/// `CommandBlock.setPlacedBy`: a placed one tracks its output if the game tells commands' results.
#[test]
fn a_placed_command_block_tracks_output_by_the_game_rule() {
    for on in [true, false] {
        let mut t = T::new();
        // It is on already; setting it so again is a failure.
        let set = t.sim.run_command(p((9, 9, 9)), &format!("gamerule send_command_feedback {on}"));
        assert_eq!(set.is_empty(), !on, "{set:?}");
        assert_eq!(t.click("command_block", (0, 0, 0), Dir::Up, Dir::Down), Some(p((0, 1, 0))));
        let test = format!("execute if data block 0 1 0 {{TrackOutput:{}b}}", on as i8);
        assert!(t.sim.run_command(p((9, 9, 9)), &test).is_empty(), "{on}");
    }
}

/// `RedStoneOreBlock.useItemOn`: a click lights the ore whatever the hand holds. A block goes on
/// to be placed against it; anything else has been used up by the click.
#[test]
fn a_click_with_an_item_lights_redstone_ore() {
    for (item, placed) in [("stone", "stone"), ("stick", "air")] {
        let mut t = T::new();
        t.put((0, 1, 0), "redstone_ore[lit=false]");
        let held = Some(t.sim.held(item));
        let player = t.sim.add_player([0.5, 1.0, 3.5], &PlayerOptions { main_hand: held, ..Default::default() });
        let used = t.sim.player_use_item_on(player, Slot::MainHand, p((0, 1, 0)), Dir::South, [0.5, 1.5, 1.0]);
        assert!(used.consumes_action(), "{item}");
        assert_eq!(t.prop((0, 1, 0), "lit"), "true", "{item}");
        assert_eq!(t.name((0, 1, 1)), placed);
    }
}

/// What `loadAdditional` leaves out. Without a known item there is no stack, nor with air. Another
/// field that `ItemStackWithSlot.CODEC` cannot read counts as left out (`DataResult.partialValue`):
/// a count beyond 1 to 99 is 1 and a slot that is no number 0. The last item in a slot stays; and
/// with a table, only one that is an identifier, the items stay unread.
#[test]
fn a_loaded_block_entity_drops_the_items_the_game_drops() {
    use rdk_core::nbt::Nbt;
    let hopper = "hopper[enabled=true,facing=down]";
    let books = "chiseled_bookshelf[facing=north,slot_0_occupied=true]";
    let shelf = "oak_shelf[facing=north]";
    let fire = "campfire[lit=false]";
    let cases: &[(&str, &str, &[(i32, &str, i32)])] = &[
        (hopper, "{Slot:0b,id:\"minecraft:diamond\",count:0},{Slot:1b,id:\"minecraft:diamond\"}", &[(0, "diamond", 1), (1, "diamond", 1)]),
        (hopper, "{Slot:0b,id:\"minecraft:diamond\",count:100},{Slot:1b,id:\"minecraft:diamond\",count:99}", &[(0, "diamond", 1), (1, "diamond", 99)]),
        (hopper, "{Slot:\"x\",id:\"minecraft:brick\",count:\"y\"}", &[(0, "brick", 1)]),
        (hopper, "{Slot:0b,id:\"minecraft:air\",count:1},{Slot:1b,id:\"minecraft:no_such_item\",count:1}", &[]),
        (hopper, "{id:\"minecraft:brick\",count:2}", &[(0, "brick", 2)]),
        (hopper, "{Slot:2,id:\"minecraft:brick\",count:2.0d}", &[(2, "brick", 2)]),
        (hopper, "{Slot:1b,id:\"minecraft:brick\",count:2},{Slot:1b,id:\"minecraft:book\",count:3}", &[(1, "book", 3)]),
        (hopper, "{Slot:5b,id:\"minecraft:brick\",count:2},{Slot:-1b,id:\"minecraft:brick\",count:2}", &[]),
        (books, "{Slot:0b,id:\"minecraft:book\",count:1},{Slot:0b,id:\"minecraft:enchanted_book\",count:1}", &[(0, "enchanted_book", 1)]),
        (books, "{Slot:6b,id:\"minecraft:book\",count:1},{Slot:3b,id:\"minecraft:book\",count:0}", &[(3, "book", 1)]),
        (shelf, "{Slot:3b,id:\"minecraft:book\",count:1},{id:\"minecraft:brick\",count:4}", &[(0, "brick", 4)]),
        (fire, "{Slot:4b,id:\"minecraft:beef\",count:1},{Slot:1b,id:\"minecraft:air\",count:1}", &[]),
    ];
    for (state, items, want) in cases {
        for table in ["", ",LootTable:\"No such table\""] {
            let mut t = T::new();
            t.put((0, 1, 0), state);
            let tag = format!("{{Items:[{items}]{table}}}");
            t.sim.load_block_entity(p((0, 1, 0)), from_snbt(&tag).unwrap());
            let Some(Nbt::Compound(m)) = t.sim.block_entity_data(p((0, 1, 0))) else { panic!("{state}") };
            let Some(Nbt::List(got)) = m.get("Items") else {
                assert!(want.is_empty(), "{state} {tag}: no items");
                continue;
            };
            let got: Vec<(i32, String, i32)> = got
                .iter()
                .map(|i| match i {
                    Nbt::Compound(i) => match (&i["Slot"], &i["id"], &i["count"]) {
                        (Nbt::Byte(s), Nbt::String(id), Nbt::Int(n)) => (*s as i32, id.replace("minecraft:", ""), *n),
                        other => panic!("{other:?}"),
                    },
                    other => panic!("{other:?}"),
                })
                .collect();
            let want: Vec<(i32, String, i32)> = want.iter().map(|(s, id, n)| (*s, id.to_string(), *n)).collect();
            assert_eq!(got, want, "{state} {tag}");
        }
    }
}

/// `CrafterBlockEntity.loadAdditional` disables a slot by `slotCanBeDisabled`: only an empty one.
/// Its comparator counts the slots that are taken or disabled.
#[test]
fn a_loaded_crafter_disables_only_empty_slots() {
    let mut t = T::new();
    t.put((0, 1, 0), "crafter[crafting=false,orientation=north_up,triggered=false]");
    let tag = "{Items:[{Slot:0b,id:\"minecraft:diamond\",count:1}],disabled_slots:[I;0,1,12]}";
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt(tag).unwrap());
    let Some(rdk_core::nbt::Nbt::Compound(m)) = t.sim.block_entity_data(p((0, 1, 0))) else { panic!() };
    let off = from_snbt("{off:[I;1]}").unwrap();
    assert_eq!(m.get("disabled_slots"), rdk_core::nbt::path(&off, &["off"]));
}

/// `getInt` takes a number of any type. A book that is no item leaves the lectern without one, and
/// one whose count is out of range is one book.
#[test]
fn a_loaded_lectern_and_bookshelf_read_any_number() {
    use rdk_core::nbt::Nbt;
    let book = "id:\"minecraft:writable_book\",components:{\"minecraft:writable_book_content\":{pages:[{raw:\"a\"},{raw:\"b\"},{raw:\"c\"}]}}";
    for (tag, page) in [
        (format!("{{Book:{{{book},count:1}},Page:1b}}"), Some(1)),
        (format!("{{Book:{{{book},count:0}},Page:1}}"), Some(1)),
        ("{Book:{id:\"minecraft:air\",count:1},Page:1}".to_string(), None),
    ] {
        let mut t = T::new();
        t.put((0, 1, 0), "lectern[facing=north,has_book=true,powered=false]");
        t.sim.load_block_entity(p((0, 1, 0)), from_snbt(&tag).unwrap());
        let Some(Nbt::Compound(m)) = t.sim.block_entity_data(p((0, 1, 0))) else { panic!() };
        assert_eq!(m.contains_key("Book"), page.is_some(), "{tag}");
        assert_eq!(m.get("Page"), page.map(Nbt::Int).as_ref(), "{tag}");
    }
    let mut t = T::new();
    t.put((0, 1, 0), "chiseled_bookshelf[facing=north]");
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt("{last_interacted_slot:2b}").unwrap());
    let Some(Nbt::Compound(m)) = t.sim.block_entity_data(p((0, 1, 0))) else { panic!() };
    assert_eq!(m.get("last_interacted_slot"), Some(&Nbt::Int(2)));
}

/// `JukeboxBlock.getTicker` gives none without a record in the block's state, so a song that was
/// loaded into such a block plays on without end.
#[test]
fn a_jukebox_whose_block_shows_no_record_never_ends_its_song() {
    for (has, lit) in [("true", "false"), ("false", "true")] {
        let mut t = T::new();
        t.put((0, 1, 0), &format!("jukebox[has_record={has}]"));
        let tag = "{RecordItem:{id:\"minecraft:music_disc_cat\",count:1},ticks_since_song_started:3715L}";
        t.sim.load_block_entity(p((0, 1, 0)), from_snbt(tag).unwrap());
        assert!(t.sim.place(p((1, 1, 0)), t.s("redstone_lamp")).is_some());
        t.sim.run(20);
        assert_eq!(t.prop((1, 1, 0), "lit"), lit, "has_record={has}");
    }
}

/// `BlockEntity.preRemoveSideEffects`: a shelf is a `Container`, so its items spill out.
#[test]
fn a_broken_shelf_drops_what_stands_on_it() {
    let mut t = T::new();
    t.put((0, 1, 0), "oak_shelf[facing=north]");
    let tag = "{Items:[{Slot:0b,id:\"minecraft:diamond\",count:1},{Slot:2b,id:\"minecraft:brick\",count:5}]}";
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt(tag).unwrap());
    t.sim.mine(p((0, 1, 0)));
    let lying = |id: &str| {
        let of = |e: &rdk_sim::Entity| match &e.kind {
            rdk_sim::EntityKind::Item { stack, .. } if stack.item == id => stack.count,
            _ => 0,
        };
        t.sim.entities().iter().map(of).sum::<u32>()
    };
    assert_eq!((lying("minecraft:diamond"), lying("minecraft:brick")), (1, 5));
}

/// `JukeboxBlockEntity`: a record of an old version whose count reads as 0 is one record, and its
/// song goes on. The comparator reads it, and a hopper takes it out, which ends the song.
#[test]
fn a_loaded_record_without_a_count_plays_and_comes_out() {
    use rdk_core::nbt::Nbt;
    let tag = "{RecordItem:{id:\"minecraft:music_disc_11\",count:0},ticks_since_song_started:31L}";
    let saved = |t: &T, at| match t.sim.block_entity_data(p(at)) {
        Some(Nbt::Compound(m)) => m,
        _ => panic!("no block entity"),
    };
    let mut t = T::new();
    t.put((0, 1, 0), "jukebox[has_record=true]");
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt(tag).unwrap());
    let m = saved(&t, (0, 1, 0));
    assert_eq!(m.get("ticks_since_song_started"), Some(&Nbt::Long(31)));
    assert_eq!(rdk_core::nbt::path(&m["RecordItem"], &["count"]), Some(&Nbt::Int(1)));
    t.put((1, 0, 0), "stone");
    assert!(t.sim.place(p((1, 1, 0)), t.s("comparator[facing=west]")).is_some());
    t.sim.run(4);
    let Nbt::Compound(c) = t.sim.block_entity_data(p((1, 1, 0))).unwrap() else { panic!() };
    assert_eq!(c.get("OutputSignal"), Some(&Nbt::Int(11)));
    t.put((0, 0, 0), "hopper[enabled=true,facing=down]");
    t.sim.run(20);
    let m = saved(&t, (0, 1, 0));
    assert!(!m.contains_key("RecordItem") && !m.contains_key("ticks_since_song_started"), "{m:?}");
    assert_eq!(t.prop((0, 1, 0), "has_record"), "false");
    let Some(Nbt::List(items)) = saved(&t, (0, 0, 0)).remove("Items") else { panic!() };
    assert_eq!(items.len(), 1);
}

/// `BlockItem.canPlace`: a block does not go where its shape would meet an entity that blocks
/// building, by any click; one with no collision shape does, and so does one beside the entity.
#[test]
fn a_block_does_not_go_into_a_living_entity() {
    let want = |s: &str| StatePattern::parse(s).unwrap();
    let mut t = T::new();
    t.sim.summon_living("armor_stand", [0.5, 1.0, 0.5], &LivingOptions::default()).unwrap();
    assert_eq!(t.sim.place_like_player(p((0, 1, 0)), &want("calcite_slab[type=top]")), None);
    assert_eq!(t.click("stone", (0, 0, 0), Dir::Up, Dir::South), None);
    assert_eq!(t.name((0, 1, 0)), "air");
    assert!(t.sim.place_like_player(p((0, 1, 0)), &want("redstone_wire")).is_some());
    assert!(t.sim.place_like_player(p((1, 1, 0)), &want("stone")).is_some());
    // An armour stand is just under two blocks high, so only a slab's upper half is free of one
    // that stands half a block lower.
    let mut t = T::new();
    t.put((0, 0, 0), "calcite_slab[type=bottom]");
    t.sim.summon_living("armor_stand", [0.5, 0.5, 0.5], &LivingOptions::default()).unwrap();
    let placed = t.sim.place_like_player(p((0, 2, 0)), &want("calcite_slab[type=bottom]")).unwrap();
    assert!(t.sim.data().name(placed).contains("type=top"));
}
