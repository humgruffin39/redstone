//! A player entity using what it holds the way it looks (`ServerPlayerGameMode.useItem`): buckets,
//! boats, thrown items, bows, crossbows, tridents, food and armour. Expected values are read from
//! the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, Pickup, PlayerOptions, Rules, Sim, Slot, UseResult};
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
    player: u64,
}

/// Where the player's look down at 45 degrees meets the stone floor, and the block over it.
const FLOOR: Pos = Pos { x: 2, y: 0, z: 0 };
const AT: Pos = Pos { x: 2, y: 1, z: 0 };

impl T {
    /// A player at (0.5, 1, 0.5) on a stone floor looking east and 45 degrees down: from its eyes
    /// at 2.62 it meets the floor's top at x 2.12.
    fn new(creative: bool) -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data.clone(), rules);
        sim.seed(1);
        let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -8..=8 {
            for z in -8..=8 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        let player = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative, ..Default::default() });
        sim.set_player_rotation(player, -90.0, 45.0);
        T { sim, player }
    }

    fn put(&mut self, at: Pos, text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(at, s);
    }

    fn block(&self, at: Pos) -> String {
        self.sim.data().name(self.sim.get(at)).trim_start_matches("minecraft:").to_string()
    }

    fn prop(&self, at: Pos, key: &str) -> String {
        self.sim.data().get(self.sim.get(at), key).unwrap_or("-").to_string()
    }

    fn give(&mut self, slot: usize, item: &str, count: u32) {
        let st = Stack { count, ..self.sim.held(item) };
        self.sim.set_player_inventory_slot(self.player, slot, Some(st));
    }

    fn slot(&self, i: usize) -> Option<(String, u32)> {
        self.sim.player_inventory(self.player)[i]
            .as_ref()
            .filter(|s| s.count > 0)
            .map(|s| (s.item.trim_start_matches("minecraft:").to_string(), s.count))
    }

    fn use_item(&mut self) -> UseResult {
        self.sim.player_use_item(self.player, Slot::MainHand)
    }

    fn ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.sim.tick();
        }
    }

    fn hungry(&mut self) {
        let food = &mut self.sim.living_by_id_mut(self.player).unwrap().player.as_mut().unwrap().food;
        (food.food_level, food.saturation) = (10, 0.0);
    }

    fn arrow(&self) -> Option<(f64, Pickup, Option<u64>)> {
        self.sim.entities().iter().find_map(|e| match &e.kind {
            EntityKind::Arrow { pickup, .. } => Some((speed(e.vel), *pickup, self.sim.owner_of(e.uid))),
            _ => None,
        })
    }
}

fn speed(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn some(item: &str, count: u32) -> Option<(String, u32)> {
    Some((item.to_string(), count))
}

// Buckets.

#[test]
fn a_water_bucket_empties_beside_the_face_and_fills_again() {
    let mut t = T::new(false);
    t.give(0, "water_bucket", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.block(AT), "water[level=0]");
    assert_eq!(t.slot(0), some("bucket", 1));
    // An empty bucket's ray stops at the source.
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.block(AT), "air");
    assert_eq!(t.slot(0), some("water_bucket", 1));
    // Nothing there to take now.
    t.give(0, "bucket", 1);
    assert_eq!(t.use_item(), UseResult::Fail);
}

#[test]
fn a_creative_player_keeps_its_bucket() {
    let mut t = T::new(true);
    t.give(0, "lava_bucket", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.block(AT), "lava[level=0]");
    assert_eq!(t.slot(0), some("lava_bucket", 1));
}

/// `BucketItem.emptyContents`: a bubble column is a liquid (`blockState.liquid()`), so what is
/// poured over it destroys nothing: a sensor for `block_destroy` (frequency 12) hears none.
#[test]
fn a_bucket_breaks_no_bubble_column() {
    for (block, breaks) in [("bubble_column[drag=false]", false), ("short_grass", true)] {
        let mut t = T::new(false);
        t.put(AT, block);
        t.put(Pos::new(4, 1, 3), "calibrated_sculk_sensor[facing=north]");
        t.put(Pos::new(4, 1, 4), "target[power=12]");
        t.give(0, "lava_bucket", 1);
        assert_eq!(t.use_item(), UseResult::Success);
        assert_eq!(t.block(AT), "lava[level=0]");
        let mut heard = false;
        for _ in 0..12 {
            t.ticks(1);
            heard |= t.prop(Pos::new(4, 1, 3), "sculk_sensor_phase") == "active";
        }
        assert_eq!(heard, breaks, "{block}");
    }
}

/// Water goes into the block looked at when that takes it, unless the player sneaks.
#[test]
fn water_waterlogs_the_block_looked_at_unless_sneaking() {
    for sneaks in [false, true] {
        let mut t = T::new(false);
        t.put(FLOOR, "stone_slab[type=top,waterlogged=false]");
        t.sim.living_by_id_mut(t.player).unwrap().player.as_mut().unwrap().crouching = sneaks;
        // From the lower eyes the same spot is met less steeply.
        t.sim.set_player_rotation(t.player, -90.0, if sneaks { 38.0 } else { 45.0 });
        t.give(0, "water_bucket", 1);
        assert_eq!(t.use_item(), UseResult::Success);
        assert_eq!(t.prop(FLOOR, "waterlogged"), (!sneaks).to_string());
        assert_eq!(t.block(AT), if sneaks { "water[level=0]" } else { "air" });
    }
}

/// `CampfireBlock.placeLiquid` puts the fire out.
#[test]
fn water_puts_out_a_campfire() {
    let mut t = T::new(false);
    t.put(FLOOR, "campfire[lit=true,waterlogged=false]");
    t.give(0, "water_bucket", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!((t.prop(FLOOR, "lit"), t.prop(FLOOR, "waterlogged")), ("false".into(), "true".into()));
}

/// The outline of redstone wire, which has no collision, stops the look; the water washes it away.
#[test]
fn a_bucket_meets_blocks_without_collision() {
    let mut t = T::new(false);
    t.put(AT, "lever[face=floor,facing=north]");
    t.give(0, "water_bucket", 1);
    // The look enters the block over the floor at x 2 and y 1.12, below the lever's top, and
    // meets the floor before the lever, whose box starts at x 2.25.
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.block(AT), "water[level=0]");
    let mut t = T::new(false);
    // A flat rail fills the block's floor, and is met at its top, 2 sixteenths up.
    t.put(AT, "rail[shape=north_south,waterlogged=false]");
    t.give(0, "water_bucket", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.prop(AT, "waterlogged"), "true");
}

// Thrown items.

#[test]
fn thrown_items_leave_the_hand_at_the_game_s_speeds() {
    for (item, power) in [
        ("snowball", 1.5),
        ("ice_ball", 1.5),
        ("egg", 1.5),
        ("ender_pearl", 1.5),
        ("experience_bottle", 0.7),
        ("splash_potion", 0.5),
        ("lingering_potion", 0.5),
        ("wind_charge", 1.5),
    ] {
        let mut t = T::new(false);
        t.give(0, item, 1);
        assert_eq!(t.use_item(), UseResult::Success, "{item}");
        assert_eq!(t.slot(0), None, "{item}");
        let e = t
            .sim
            .entities()
            .iter()
            .find(|e| matches!(e.kind, EntityKind::Thrown { .. } | EntityKind::WindCharge { .. }))
            .unwrap_or_else(|| panic!("no {item}"));
        // `shootFromRotation` turns only the height by the offset, and `shoot` normalises first.
        assert!((speed(e.vel) - power).abs() < 0.05 * power + 0.1, "{item} {}", speed(e.vel));
        assert_eq!(t.sim.owner_of(e.uid), Some(t.player), "{item}");
    }
}

/// `UseCooldown`: a second for a pearl.
#[test]
fn an_ender_pearl_rests_for_a_second() {
    let mut t = T::new(true);
    t.give(0, "ender_pearl", 2);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.use_item(), UseResult::Pass);
    t.ticks(19);
    assert_eq!(t.use_item(), UseResult::Pass);
    t.ticks(1);
    assert_eq!(t.use_item(), UseResult::Success);
}

/// `UseCooldown.ticks`: the seconds of the stack's own component, `(int)(seconds * 20.0F)`, or
/// none once it is taken away. A bow let go rests too (`ItemStack.releaseUsing`).
#[test]
fn a_component_sets_the_cooldown() {
    let mut t = T::new(true);
    let with = |t: &T, item: &str, c: &str| Stack { count: 2, components: Some(c.into()), ..t.sim.held(item) };
    let pearl = with(&t, "ender_pearl", "{\"minecraft:use_cooldown\":{seconds:0.29f}}");
    t.sim.set_player_inventory_slot(t.player, 0, Some(pearl));
    assert_eq!(t.use_item(), UseResult::Success);
    t.ticks(4);
    assert_eq!(t.use_item(), UseResult::Pass);
    t.ticks(1);
    assert_eq!(t.use_item(), UseResult::Success);
    let mut t = T::new(true);
    let pearl = with(&t, "ender_pearl", "{\"!minecraft:use_cooldown\":{}}");
    t.sim.set_player_inventory_slot(t.player, 0, Some(pearl));
    assert_eq!((t.use_item(), t.use_item()), (UseResult::Success, UseResult::Success));
    let mut t = T::new(true);
    let bow = Stack { count: 1, ..with(&t, "bow", "{\"minecraft:use_cooldown\":{seconds:1.0f}}") };
    t.sim.set_player_inventory_slot(t.player, 0, Some(bow));
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(20);
    assert!(t.sim.player_release_item(t.player));
    assert_eq!(t.use_item(), UseResult::Pass);
}

// Weapons.

#[test]
fn a_bow_shoots_by_how_long_it_is_drawn() {
    let mut t = T::new(false);
    t.give(0, "bow", 1);
    // Nothing to shoot.
    assert_eq!(t.use_item(), UseResult::Fail);
    t.give(9, "arrow", 2);
    assert_eq!(t.use_item(), UseResult::Consume);
    // `getPowerForTime(2)` is 0.07, under the tenth it takes.
    t.ticks(2);
    assert!(t.sim.player_release_item(t.player));
    assert_eq!((t.arrow(), t.slot(9)), (None, some("arrow", 2)));
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(20);
    t.sim.player_release_item(t.player);
    let (v, pickup, owner) = t.arrow().expect("an arrow");
    assert!((v - 3.0).abs() < 0.2, "{v}");
    assert_eq!((pickup, owner), (Pickup::Allowed, Some(t.player)));
    assert_eq!(t.slot(9), some("arrow", 1));
    let bow = t.sim.player_inventory(t.player)[0].clone().expect("the bow");
    assert_eq!(damage_value(&bow), 1);
}

/// A creative player shoots without arrows, and only creative players pick those up.
#[test]
fn a_creative_bow_needs_no_arrows() {
    let mut t = T::new(true);
    t.give(0, "bow", 1);
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(20);
    t.sim.player_release_item(t.player);
    assert_eq!(t.arrow().expect("an arrow").1, Pickup::CreativeOnly);
}

#[test]
fn a_crossbow_loads_and_then_shoots() {
    let mut t = T::new(false);
    t.give(0, "crossbow", 1);
    t.give(9, "arrow", 1);
    assert_eq!(t.use_item(), UseResult::Consume);
    // 25 ticks to charge; the tick that sees all 25 used loads it.
    t.ticks(25);
    assert_eq!(t.slot(9), some("arrow", 1));
    t.ticks(1);
    assert_eq!(t.slot(9), None);
    t.sim.player_release_item(t.player);
    assert_eq!(t.arrow(), None);
    assert_eq!(t.use_item(), UseResult::Consume);
    let v = t.arrow().expect("an arrow").0;
    assert!((v - 3.15).abs() < 0.2, "{v}");
    assert!(!t.sim.living_by_id(t.player).unwrap().using.is_some());
}

#[test]
fn a_trident_is_thrown_after_half_a_second() {
    let mut t = T::new(false);
    t.give(0, "trident", 1);
    t.use_item();
    t.ticks(9);
    t.sim.player_release_item(t.player);
    assert_eq!(t.arrow(), None);
    t.use_item();
    t.ticks(10);
    t.sim.player_release_item(t.player);
    let (v, pickup, _) = t.arrow().expect("a trident");
    assert!((v - 2.5).abs() < 0.2, "{v}");
    assert_eq!((pickup, t.slot(0)), (Pickup::Allowed, None));
}

// Food.

#[test]
fn bread_takes_32_ticks_and_feeds_five() {
    let mut t = T::new(false);
    t.give(0, "bread", 2);
    // A full player does not start.
    assert_eq!(t.use_item(), UseResult::Fail);
    t.hungry();
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(31);
    assert_eq!(t.slot(0), some("bread", 2));
    t.ticks(1);
    assert_eq!(t.slot(0), some("bread", 1));
    // 5 food, and 5 * 0.6 * 2 saturation.
    let food = t.sim.player_food(t.player).unwrap();
    assert_eq!((food.food_level, food.saturation), (15, 6.0));
}

#[test]
fn stew_leaves_a_bowl_and_milk_clears_effects() {
    let mut t = T::new(false);
    t.hungry();
    t.give(0, "mushroom_stew", 1);
    t.use_item();
    t.ticks(32);
    assert_eq!(t.slot(0), some("bowl", 1));
    t.sim.add_effect(t.player, "minecraft:speed", 1000, 0);
    t.give(0, "milk_bucket", 1);
    t.use_item();
    t.ticks(32);
    assert_eq!(t.slot(0), some("bucket", 1));
    assert!(t.sim.living_by_id(t.player).unwrap().effects.is_empty());
}

// The rest.

#[test]
fn a_boat_goes_on_the_water_looked_at() {
    let mut t = T::new(false);
    t.give(0, "oak_boat", 1);
    // The boat does not fit in a pool one block wide, between stone higher than the water.
    t.put(FLOOR, "water[level=0]");
    assert_eq!(t.use_item(), UseResult::Fail);
    for x in 1..=3 {
        for z in -1..=1 {
            t.put(Pos::new(x, 0, z), "water[level=0]");
        }
    }
    assert_eq!(t.use_item(), UseResult::Success);
    let boat = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Boat(_))).expect("a boat");
    // The source's top is 8 ninths up, met on the way down at x 0.5 + 2.62 - 8/9.
    let top = 8.0f32 as f64 / 9.0;
    assert!((boat.pos[1] - top).abs() < 1.0e-6, "{:?}", boat.pos);
    assert_eq!(t.slot(0), None);
}

/// `BoatItem.getBoat` gives the boat its `ENTITY_DATA` before `noCollision` is asked, so a `Pos`
/// there takes it out of a pool it does not fit in.
#[test]
fn a_boat_fits_where_its_data_puts_it() {
    let mut t = T::new(false);
    t.put(FLOOR, "water[level=0]");
    let boats = |t: &T| t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Boat(_))).count();
    for (y, fits) in [("0.0d", false), ("5.0d", true)] {
        let data = format!(r#"{{"minecraft:entity_data":{{id:"minecraft:oak_boat",Pos:[2.5d,{y},0.5d]}}}}"#);
        let st = Stack { components: Some(data), ..t.sim.held("oak_boat") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        assert_eq!(t.use_item(), if fits { UseResult::Success } else { UseResult::Fail }, "{y}");
        t.ticks(1);
        assert_eq!(boats(&t), fits as usize, "{y}");
    }
}

#[test]
fn a_helmet_is_put_on_and_swapped() {
    let mut t = T::new(false);
    t.give(0, "iron_helmet", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!((t.slot(0), t.slot(39)), (None, some("iron_helmet", 1)));
    t.give(0, "diamond_helmet", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!((t.slot(0), t.slot(39)), (some("iron_helmet", 1), some("diamond_helmet", 1)));
    // A shield is not swapped into the off hand.
    t.give(0, "shield", 1);
    assert_eq!(t.use_item(), UseResult::Consume);
    assert_eq!(t.slot(0), some("shield", 1));
}

/// `INSTRUMENT_PLAY` reaches a sculk sensor.
#[test]
fn a_goat_horn_wakes_a_sculk_sensor() {
    let mut t = T::new(false);
    t.put(Pos::new(4, 1, 0), "sculk_sensor");
    t.give(0, "goat_horn", 1);
    t.ticks(3);
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(8);
    assert_eq!(t.prop(Pos::new(4, 1, 0), "sculk_sensor_phase"), "active");
    assert_eq!(t.use_item(), UseResult::Pass);
}

// The brush.

/// The tenth brush, 10 ticks after each other, frees what the sand hides beside the face
/// brushed, leaves sand and wears the brush by one.
#[test]
fn a_brush_digs_out_what_sand_hides() {
    let mut t = T::new(false);
    t.put(FLOOR.below(), "stone");
    t.put(FLOOR, "suspicious_sand[dusted=0]");
    t.sim.load_block_entity(FLOOR, from_snbt("{item:{id:\"minecraft:emerald\",count:1}}").unwrap());
    t.give(0, "brush", 1);
    let hit = [2.12, 1.0, 0.5];
    assert_eq!(t.sim.player_use_item_on(t.player, Slot::MainHand, FLOOR, rdk_core::Dir::Up, hit), UseResult::Consume);
    let mut dusted = Vec::new();
    for _ in 0..94 {
        t.ticks(1);
        dusted.push(t.prop(FLOOR, "dusted"));
    }
    // The fifth tick of every ten brushes; one, three and six brushes show.
    assert_eq!([3, 4, 23, 24, 53, 54, 93].map(|k| dusted[k].clone()), ["0", "1", "1", "2", "2", "3", "3"]);
    t.ticks(1);
    assert_eq!(t.block(FLOOR), "sand");
    let item = t.sim.entities().iter().find_map(|e| match &e.kind {
        EntityKind::Item { stack, .. } => Some((stack.item.clone(), e.pos)),
        _ => None,
    });
    assert_eq!(item.map(|i| i.0).as_deref(), Some("minecraft:emerald"));
    let brush = t.sim.player_inventory(t.player)[0].clone().expect("the brush");
    assert_eq!(damage_value(&brush), 1);
}

/// `BRUSH_COOLDOWN_TICKS`: a player who starts over brushes every five ticks, but only those at
/// least ten apart count, so the third is not yet the one that shows.
#[test]
fn brushing_faster_digs_no_faster() {
    let mut t = T::new(false);
    t.put(FLOOR.below(), "stone");
    t.put(FLOOR, "suspicious_sand[dusted=0]");
    t.sim.load_block_entity(FLOOR, from_snbt("{item:{id:\"minecraft:emerald\",count:1}}").unwrap());
    t.give(0, "brush", 1);
    let mut dusted = Vec::new();
    for _ in 0..5 {
        t.sim.player_use_item_on(t.player, Slot::MainHand, FLOOR, rdk_core::Dir::Up, [2.12, 1.0, 0.5]);
        t.ticks(5);
        t.sim.player_release_item(t.player);
        dusted.push(t.prop(FLOOR, "dusted"));
    }
    assert_eq!(dusted, ["1", "1", "1", "1", "2"]);
}

/// `checkReset`: 40 ticks after the last brush the dust settles again.
#[test]
fn sand_left_alone_settles_again() {
    let mut t = T::new(false);
    t.put(FLOOR.below(), "stone");
    t.put(FLOOR, "suspicious_sand[dusted=0]");
    t.sim.load_block_entity(FLOOR, from_snbt("{item:{id:\"minecraft:emerald\",count:1}}").unwrap());
    t.give(0, "brush", 1);
    t.sim.player_use_item_on(t.player, Slot::MainHand, FLOOR, rdk_core::Dir::Up, [2.12, 1.0, 0.5]);
    t.ticks(6);
    assert_eq!(t.prop(FLOOR, "dusted"), "1");
    t.sim.player_release_item(t.player);
    t.ticks(36);
    assert_eq!(t.prop(FLOOR, "dusted"), "1");
    t.ticks(8);
    assert_eq!(t.prop(FLOOR, "dusted"), "0");
}

// Fishing.

/// A pool of still water two deep under the player's look, wide enough to be open water.
fn pool(t: &mut T) {
    for x in 0..=8 {
        for z in -4..=4 {
            t.put(Pos::new(x, -2, z), "stone");
            for y in -1..=0 {
                let wall = x == 0 || x == 8 || z.abs() == 4;
                t.put(Pos::new(x, y, z), if wall { "stone" } else { "water[level=0]" });
            }
        }
    }
}

/// The bobber leaves 0.3 before the player's eyes. A fish bites after 100 to 600 ticks and the
/// 20 to 80 it swims; reeled in then it gives one thing and experience, and wears the rod by 1.
#[test]
fn a_fish_bites_and_is_landed() {
    let mut t = T::new(false);
    pool(&mut t);
    t.give(0, "fishing_rod", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    let (uid, _) = t.sim.fishing_hook(t.player).expect("a bobber");
    let at = t.sim.entities().iter().find(|e| e.uid == uid).unwrap().pos;
    assert!((at[0] - 0.8).abs() < 1e-6 && (at[1] - 2.62).abs() < 1e-5 && (at[2] - 0.5).abs() < 1e-3, "{at:?}");
    let mut waited = 0;
    while !t.sim.fishing_hook(t.player).expect("the bobber").1.biting() {
        t.ticks(1);
        waited += 1;
        assert!(waited < 1500, "no fish");
    }
    assert!(waited > 120, "{waited}");
    assert!(t.sim.fishing_hook(t.player).unwrap().1.open_water());
    assert_eq!(t.use_item(), UseResult::Success);
    assert!(t.sim.fishing_hook(t.player).is_none());
    let count = |f: fn(&EntityKind) -> bool| t.sim.entities().iter().filter(|e| e.alive && f(&e.kind)).count();
    assert_eq!(count(|k| matches!(k, EntityKind::Item { .. })), 1);
    assert_eq!(count(|k| matches!(k, EntityKind::ExperienceOrb { value: 1..=6, .. })), 1);
    assert_eq!(damage_value(t.sim.player_inventory(t.player)[0].as_ref().unwrap()), 1);
}

/// A bobber hooks the mob it hits, and pulls it a tenth of the way to the player for 5 damage.
#[test]
fn a_bobber_hooks_a_mob_and_pulls_it() {
    let mut t = T::new(false);
    t.sim.set_player_rotation(t.player, -90.0, 10.0);
    let opts = MobOptions { no_ai: true, ..Default::default() };
    let cow = t.sim.summon_mob("cow", [4.5, 1.0, 0.5], &opts).expect("a cow");
    t.give(0, "fishing_rod", 1);
    t.use_item();
    t.ticks(20);
    let (uid, hook) = t.sim.fishing_hook(t.player).expect("a bobber");
    assert_eq!(hook.hooked(), Some(cow));
    let of = |t: &T, id: u64| t.sim.entities().iter().find(|e| e.uid == id).map(|e| (e.pos, e.vel)).unwrap();
    let (bobber, before) = (of(&t, uid).0, of(&t, cow).1);
    t.use_item();
    let after = of(&t, cow).1;
    let want = (0.5 - bobber[0]) * 0.1;
    assert!((after[0] - before[0] - want).abs() < 1e-9, "{before:?} {after:?} {want}");
    assert_eq!(damage_value(t.sim.player_inventory(t.player)[0].as_ref().unwrap()), 5);
}

/// `Player.getMoveSimulationType` is `AUTHORITATIVE_SIDE_AND_SERVER`, so `pullEntity` pulls a player.
#[test]
fn a_bobber_pulls_a_player() {
    let mut t = T::new(false);
    t.sim.set_player_rotation(t.player, -90.0, 10.0);
    let other = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    t.give(0, "fishing_rod", 1);
    t.use_item();
    t.ticks(20);
    let (uid, hook) = t.sim.fishing_hook(t.player).expect("a bobber");
    assert_eq!(hook.hooked(), Some(other));
    let of = |t: &T, id: u64| t.sim.entities().iter().find(|e| e.uid == id).map(|e| (e.pos, e.vel)).unwrap();
    let (bobber, before) = (of(&t, uid).0, of(&t, other).1);
    t.use_item();
    let pulled = of(&t, other).1[0] - before[0];
    assert!((pulled - (0.5 - bobber[0]) * 0.1).abs() < 1.0e-9, "{pulled}");
}

/// `shouldStopFishing`: the bobber goes when no hand holds a rod.
#[test]
fn a_bobber_goes_when_the_rod_is_put_away() {
    let mut t = T::new(false);
    pool(&mut t);
    t.give(0, "fishing_rod", 1);
    t.use_item();
    t.ticks(5);
    assert!(t.sim.fishing_hook(t.player).is_some());
    t.give(0, "stick", 1);
    t.ticks(1);
    assert!(t.sim.fishing_hook(t.player).is_none());
}

/// Riptide in rain flings the player 3 blocks a tick for level 3, lifts it off the ground by 1.2,
/// and the first mob it touches takes the spin's 8 damage and turns it back.
#[test]
fn a_riptide_trident_spins_the_player_into_a_mob() {
    let mut t = T::new(false);
    t.put(Pos::new(0, 1, 0), "water[level=0]");
    t.sim.set_player_rotation(t.player, -90.0, 0.0);
    let trident = Stack { components: Some("{\"minecraft:enchantments\":{\"minecraft:riptide\":3}}".into()), ..t.sim.held("trident") };
    t.sim.set_player_inventory_slot(t.player, 0, Some(trident));
    t.ticks(1);
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(10);
    t.sim.player_release_item(t.player);
    let me = |t: &T| t.sim.entities().iter().find(|e| e.uid == t.player).map(|e| (e.pos, e.vel)).unwrap();
    let (pos, vel) = me(&t);
    assert!((pos[1] - 2.2).abs() < 1e-6, "{pos:?}");
    assert!((vel[0] - 3.0).abs() < 1e-5, "{vel:?}");
    let opts = MobOptions { no_ai: true, ..Default::default() };
    let cow = t.sim.summon_mob("cow", [4.5, 2.0, 0.5], &opts).expect("a cow");
    t.sim.move_player(t.player, [4.2, 2.0, 0.5]);
    t.ticks(1);
    // The attack strength counts from the last swing: 11 ticks of the trident's 18 or more.
    let health = t.sim.living_by_id(cow).unwrap().health;
    assert!(health < 10.0, "{health}");
    assert!(me(&t).1[0] < 0.0);
}

/// `checkAutoSpinAttack`: a player whose speed takes it into a wall spins no more, and the next mob
/// it touches is not hurt. The server's own move decides that: its client saying so is not enough.
#[test]
fn a_wall_ends_a_riptide_spin() {
    for (wall, claimed) in [(false, false), (false, true), (true, true)] {
        let mut t = T::new(false);
        t.put(Pos::new(0, 1, 0), "water[level=0]");
        t.sim.set_player_rotation(t.player, -90.0, 0.0);
        if wall {
            t.put(Pos::new(2, 2, 0), "stone");
            t.put(Pos::new(2, 3, 0), "stone");
        }
        let trident =
            Stack { components: Some("{\"minecraft:enchantments\":{\"minecraft:riptide\":3}}".into()), ..t.sim.held("trident") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(trident));
        t.ticks(1);
        assert_eq!(t.use_item(), UseResult::Consume);
        t.ticks(10);
        t.sim.player_release_item(t.player);
        assert!(t.sim.walk_player_into(t.player, [1.0, 2.2, 0.5], false, claimed));
        t.ticks(1);
        let cow = t.sim.summon_mob("cow", [4.5, 2.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).expect("a cow");
        t.sim.move_player(t.player, [4.2, 2.0, 0.5]);
        t.ticks(1);
        assert_eq!(t.sim.living_by_id(cow).unwrap().health < 10.0, !wall, "{wall} {claimed}");
    }
}

/// `BundleItem.onUseTick`: one stack at once, the next on the 12th tick, then every other tick.
#[test]
fn a_bundle_is_emptied_stack_by_stack() {
    let mut t = T::new(false);
    let list = ["dirt", "stone", "sand"].map(|id| format!("{{id:\"minecraft:{id}\",count:2}}")).join(",");
    let bundle = Stack { components: Some(format!("{{\"minecraft:bundle_contents\":[{list}]}}")), ..t.sim.held("bundle") };
    t.sim.set_player_inventory_slot(t.player, 0, Some(bundle));
    assert_eq!(t.use_item(), UseResult::Success);
    let out = |t: &T| t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Item { .. })).count();
    let counts: Vec<usize> = (0..16)
        .map(|_| {
            t.ticks(1);
            out(&t)
        })
        .collect();
    assert_eq!(counts, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 3, 3]);
}

/// `playRemoveOneSound` and `playDropContentsSound` each draw a pitch from the level's generator.
#[test]
fn a_bundle_emptied_by_use_draws_two_pitches() {
    let full = r#"{"minecraft:bundle_contents":[{id:"minecraft:stone",count:3}]}"#;
    let mut draws = ["{}", full].map(|contents| {
        let mut t = T::new(false);
        // The first tick draws the weather.
        t.ticks(1);
        let bundle = Stack { components: Some(contents.to_string()), ..t.sim.held("bundle") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(bundle));
        t.use_item();
        t.sim.seed_level_random(5);
        t.ticks(1);
        t.sim.level_random()
    });
    draws[0].next_float();
    draws[0].next_float();
    assert_eq!(draws[0].next_long(), draws[1].next_long());
}

// Entities.

/// An empty frame takes one of the item held, then each click turns it an eighth, which a
/// comparator behind it reads.
#[test]
fn an_item_frame_takes_an_item_and_turns() {
    let mut t = T::new(false);
    t.put(Pos::new(2, 1, 0), "stone");
    let frame = t.sim.summon_item_frame(false, Pos::new(1, 1, 0), rdk_core::Dir::West, None, 0);
    t.give(0, "diamond", 3);
    let shown = |t: &T| {
        t.sim.entities().iter().find_map(|e| match &e.kind {
            EntityKind::Attached(a) => match &a.kind {
                rdk_sim::AttachedKind::ItemFrame { item, rotation, .. } => Some((item.clone().map(|s| (s.item, s.count)), *rotation)),
                _ => None,
            },
            _ => None,
        })
    };
    assert!(t.sim.player_interact(t.player, frame, Slot::MainHand));
    assert_eq!(shown(&t), Some((Some(("minecraft:diamond".into(), 1)), 0)));
    assert_eq!(t.slot(0), some("diamond", 2));
    assert!(t.sim.player_interact(t.player, frame, Slot::MainHand));
    assert_eq!(shown(&t).unwrap().1, 1);
    assert_eq!(t.slot(0), some("diamond", 2));
}

/// `ItemFrame.setItem` and `setRotation` tell the comparator behind the frame's block, which
/// reads `getAnalogOutput`: one for the item and one for each eighth turned.
#[test]
fn a_comparator_reads_a_frame_a_player_fills_and_turns() {
    let mut t = T::new(true);
    t.put(Pos::new(2, 1, 0), "stone");
    t.put(Pos::new(3, 1, 0), "comparator[facing=west,mode=compare,powered=false]");
    t.put(Pos::new(4, 1, 0), "redstone_wire[east=none,north=none,power=0,south=none,west=side]");
    let frame = t.sim.summon_item_frame(false, Pos::new(1, 1, 0), rdk_core::Dir::West, None, 0);
    t.give(0, "diamond", 3);
    for power in ["1", "2", "3"] {
        assert!(t.sim.player_interact(t.player, frame, Slot::MainHand));
        t.ticks(4);
        assert_eq!(t.prop(Pos::new(4, 1, 0), "power"), power);
    }
    assert_eq!(t.slot(0), some("diamond", 3));
}

/// `Cushion.interact`: one player sits on it, unless sneaking.
#[test]
fn a_player_sits_on_a_cushion() {
    let mut t = T::new(false);
    let cushion = t.sim.summon_cushion([1.5, 1.0, 0.5], "red").expect("a cushion");
    t.sim.player_by_id_mut(t.player).unwrap().crouching = true;
    assert!(!t.sim.player_interact(t.player, cushion, Slot::MainHand));
    t.sim.player_by_id_mut(t.player).unwrap().crouching = false;
    assert!(t.sim.player_interact(t.player, cushion, Slot::MainHand));
    assert_eq!(t.sim.vehicle_of(t.player), Some(cushion));
}

/// `MinecartFurnace.interact`: coal is burnt and pushes it away; anything else is only a click.
#[test]
fn a_furnace_minecart_is_fed() {
    let mut t = T::new(false);
    let cart = t.sim.summon_minecart("furnace_minecart", [1.5, 1.0, 0.5], [0.0; 3]).expect("a cart");
    t.give(0, "coal", 2);
    assert!(t.sim.player_interact(t.player, cart, Slot::MainHand));
    assert_eq!(t.slot(0), some("coal", 1));
    t.give(0, "stick", 1);
    assert!(t.sim.player_interact(t.player, cart, Slot::MainHand));
    assert_eq!(t.slot(0), some("stick", 1));
}

/// `ArmorStand.interact`: armour goes where it is worn, a sword needs arms, and an empty hand
/// takes what is at the height clicked.
#[test]
fn an_armor_stand_is_dressed_and_undressed() {
    let mut t = T::new(false);
    let stand = t.sim.summon_living("minecraft:armor_stand", [1.5, 1.0, 0.5], &Default::default()).expect("a stand");
    let worn = |t: &T, s: Slot| t.sim.living_by_id(stand).unwrap().item(s).map(|s| s.item.clone());
    t.give(0, "iron_helmet", 1);
    assert!(t.sim.player_interact(t.player, stand, Slot::MainHand));
    assert_eq!(worn(&t, Slot::Head).as_deref(), Some("minecraft:iron_helmet"));
    assert_eq!(t.slot(0), None);
    t.give(0, "iron_boots", 1);
    assert!(t.sim.player_interact(t.player, stand, Slot::MainHand));
    t.give(0, "iron_sword", 1);
    assert!(!t.sim.player_interact(t.player, stand, Slot::MainHand));
    t.sim.set_player_inventory_slot(t.player, 0, None);
    assert!(t.sim.player_interact_at(t.player, stand, Slot::MainHand, 0.2));
    assert_eq!(t.slot(0), some("iron_boots", 1));
    t.sim.set_player_inventory_slot(t.player, 0, None);
    assert!(t.sim.player_interact_at(t.player, stand, Slot::MainHand, 1.7));
    assert_eq!(t.slot(0), some("iron_helmet", 1));
    assert_eq!(worn(&t, Slot::Head), None);
}

/// `ArmorStand.swapItem`: a stand takes one of a stack, and no more while it wears that.
#[test]
fn an_armor_stand_takes_one_of_a_stack() {
    let mut t = T::new(false);
    let stand = t.sim.summon_living("minecraft:armor_stand", [1.5, 1.0, 0.5], &Default::default()).expect("a stand");
    t.give(0, "carved_pumpkin", 3);
    assert!(t.sim.player_interact(t.player, stand, Slot::MainHand));
    let head = t.sim.living_by_id(stand).unwrap().item(Slot::Head).cloned().expect("a pumpkin");
    assert_eq!((head.item.as_str(), head.count), ("minecraft:carved_pumpkin", 1));
    assert!(!t.sim.player_interact(t.player, stand, Slot::MainHand));
    assert_eq!(t.slot(0), some("carved_pumpkin", 2));
}

/// `BottleItem.use`: a bottle fills from the water source looked at, which stays.
#[test]
fn a_glass_bottle_fills_from_water() {
    let mut t = T::new(false);
    t.give(0, "glass_bottle", 2);
    assert_eq!(t.use_item(), UseResult::Pass);
    t.put(AT, "water[level=0]");
    assert_eq!(t.use_item(), UseResult::Success);
    assert_eq!(t.slot(0), some("glass_bottle", 1));
    assert_eq!(t.slot(1), some("potion", 1));
    assert_eq!(t.block(AT), "water[level=0]");
}

/// `PlaceOnFluidBlockItem.use`: a lily pad and frogspawn go over the source looked at, which counts
/// as a use, and nowhere when the look meets nothing.
#[test]
fn a_lily_pad_goes_on_the_water_looked_at() {
    for item in ["lily_pad", "frogspawn"] {
        let mut t = T::new(false);
        t.give(0, item, 2);
        assert_eq!(t.use_item(), UseResult::Fail, "{item} on stone");
        t.put(FLOOR, "water[level=0]");
        assert_eq!(t.use_item(), UseResult::Success, "{item}");
        assert_eq!(t.block(AT), item);
        assert_eq!(t.slot(0), some(item, 1));
        assert_eq!(t.sim.player_stat(t.player, &format!("minecraft.used:minecraft.{item}")), 1);

        // The look ends 4.5 blocks away at (5, 2, 0), and water lies under the block over that.
        t.sim.set_player_rotation(t.player, -90.0, 0.0);
        t.put(Pos::new(5, 2, 0), "water[level=1]");
        let still = Pos::new(4, 2, 0);
        t.put(still, "water[level=1]");
        assert_eq!(t.use_item(), UseResult::Pass, "{item} on nothing");
    }
}

/// `MobBucketItem.getFluidContext` is `NONE` even without a fluid: a sulfur cube goes into the
/// water, not before it.
#[test]
fn a_sulfur_cube_is_let_out_through_water() {
    let mut t = T::new(false);
    t.put(AT, "water[level=0]");
    t.give(0, "sulfur_cube_bucket", 1);
    assert_eq!(t.use_item(), UseResult::Success);
    let cube = t.sim.entities().iter().find(|e| e.uid != t.player).expect("a cube").pos;
    assert_eq!(cube[0], 2.5, "{cube:?}");
}

/// `ItemStack.processDurabilityChange`: a throw wears neither a creative player's trident nor an
/// unbreakable one.
#[test]
fn a_trident_that_does_not_wear() {
    let wear = |creative: bool, components: Option<&str>| {
        let mut t = T::new(creative);
        let trident = Stack { components: components.map(Into::into), ..t.sim.held("trident") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(trident));
        assert_eq!(t.use_item(), UseResult::Consume);
        t.ticks(10);
        t.sim.player_release_item(t.player);
        t.sim
            .entities()
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Arrow { stack, .. } => Some(damage_value(stack)),
                _ => None,
            })
            .expect("a thrown trident")
    };
    assert_eq!(wear(false, None), 1);
    assert_eq!(wear(true, None), 0);
    assert_eq!(wear(false, Some("{\"minecraft:unbreakable\":{}}")), 0);
}

/// `Item.Properties.spear` gives `UseEffects` without `interactVibrations`: sculk hears a shield
/// lowered, but no spear.
#[test]
fn a_spear_is_held_out_in_silence() {
    for (item, phase) in [("shield", "active"), ("iron_spear", "inactive")] {
        let mut t = T::new(false);
        t.put(Pos::new(4, 1, 0), "sculk_sensor");
        t.give(0, item, 1);
        t.ticks(3);
        assert_eq!(t.use_item(), UseResult::Consume);
        t.ticks(3);
        // `ITEM_INTERACT_FINISH`; starting makes no vibration.
        t.sim.player_release_item(t.player);
        t.ticks(5);
        assert_eq!(t.prop(Pos::new(4, 1, 0), "sculk_sensor_phase"), phase, "{item}");
    }
}

/// `Entity.canInteractWithLevel`: a bobber lets go of a mob as it dies, before the body is gone.
#[test]
fn a_bobber_lets_go_of_the_dead() {
    let mut t = T::new(false);
    t.sim.set_player_rotation(t.player, -90.0, 10.0);
    let cow = t.sim.summon_mob("cow", [4.5, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).expect("a cow");
    t.give(0, "fishing_rod", 1);
    t.use_item();
    t.ticks(20);
    assert_eq!(t.sim.fishing_hook(t.player).expect("a bobber").1.hooked(), Some(cow));
    t.sim.living_by_id_mut(cow).unwrap().health = 0.0;
    t.ticks(2);
    assert!(t.sim.living_by_id(cow).is_some(), "it still lies there");
    assert_eq!(t.sim.fishing_hook(t.player).expect("a bobber").1.hooked(), None);
}

/// `ITEM_USED`: an item held up to block counts once it blocks, a spyglass as it is raised, and a
/// crossbow that breaks as it shoots counts as air.
#[test]
fn items_held_in_use_count_when_the_game_says() {
    let used = |t: &T, item: &str| t.sim.player_stat(t.player, &format!("minecraft.used:minecraft.{item}"));
    let mut t = T::new(false);
    let blocks = Some("{\"minecraft:blocks_attacks\":{}}".to_string());
    let stick = Stack { count: 1, components: blocks, ..t.sim.held("stick") };
    t.sim.set_player_inventory_slot(t.player, 0, Some(stick));
    assert_eq!(t.use_item(), UseResult::Consume);
    assert_eq!(used(&t, "stick"), 0);
    let mut t = T::new(false);
    t.give(0, "spyglass", 1);
    assert_eq!(t.use_item(), UseResult::Consume);
    assert_eq!(used(&t, "spyglass"), 1);
    for (damage, counts) in [(0, [1, 0]), (464, [0, 1])] {
        let mut t = T::new(false);
        let loaded = format!("{{\"minecraft:damage\":{damage},\"minecraft:charged_projectiles\":[{{id:\"minecraft:arrow\",count:1}}]}}");
        let bow = Stack { count: 1, components: Some(loaded), ..t.sim.held("crossbow") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(bow));
        assert_eq!(t.use_item(), UseResult::Consume);
        assert_eq!(["crossbow", "air"].map(|i| used(&t, i)), counts, "{damage}");
    }
}

/// `Player.interactOn` passes while the item in the hand cools down.
#[test]
fn an_item_cooling_down_clicks_no_entity() {
    let mut t = T::new(false);
    let cart = t.sim.summon_minecart("minecart", [1.5, 1.0, 1.5], [0.0; 3]).unwrap();
    t.give(0, "ender_pearl", 2);
    t.use_item();
    assert!(!t.sim.player_interact(t.player, cart, Slot::MainHand));
    t.ticks(20);
    assert!(t.sim.player_interact(t.player, cart, Slot::MainHand));
}

/// `Entity.spawnAtLocation` drops no broken item.
#[test]
fn a_mob_drops_no_broken_item() {
    for (damage, dropped) in [(249, true), (250, false)] {
        let mut t = T::new(false);
        let said = t.sim.run_command(
            Pos::new(3, 1, 3),
            &format!(
                "summon zombie ~ ~ ~ {{NoAI:1b,equipment:{{mainhand:{{id:\"iron_sword\",count:1,\
                 components:{{damage:{damage}}}}}}},drop_chances:{{mainhand:2.0f}}}}"
            ),
        );
        assert!(said.is_empty(), "{said:?}");
        let zombie = t.sim.entities().last().unwrap().uid;
        t.sim.damage_entity_by(zombie, "minecraft:player_attack", 1000.0, t.player);
        let swords = t.sim.entities().iter().filter(
            |e| matches!(&e.kind, EntityKind::Item { stack, .. } if e.alive && stack.item == "minecraft:iron_sword"),
        );
        assert_eq!(swords.count() == 1, dropped, "{damage}");
    }
}

/// `FishingHook.syncronizedRandom` keeps its first seed, 0, until a bite is reeled in, so every
/// bobber's first bite pulls it down alike: `-0.4F * Mth.nextFloat(syncronizedRandom, 0.6F, 1.0F)`.
#[test]
fn every_first_bite_pulls_as_hard() {
    let pull = |seed: u64| {
        let mut t = T::new(false);
        t.sim.seed(seed as _);
        pool(&mut t);
        t.give(0, "fishing_rod", 1);
        assert_eq!(t.use_item(), UseResult::Success);
        let uid = t.sim.fishing_hook(t.player).expect("a bobber").0;
        for _ in 0..1500 {
            t.ticks(1);
            if t.sim.fishing_hook(t.player).expect("the bobber").1.biting() {
                return t.sim.entities().iter().find(|e| e.uid == uid).unwrap().vel[1];
            }
        }
        panic!("no fish");
    };
    let first = pull(1);
    assert!((2..6).all(|seed| (pull(seed) - first).abs() < 0.01), "{first}");
}

/// `ItemStack.applyAfterUseComponentSideEffects`: a stack's own `use_remainder` goes to the hand a
/// use has emptied, else to the inventory, but not for a creative player.
#[test]
fn a_component_sets_what_a_use_leaves() {
    const STICKS: &str = "{\"minecraft:use_remainder\":{id:\"minecraft:stick\",count:2}}";
    for (item, creative) in [("snowball", false), ("bread", false), ("stone", false), ("snowball", true)] {
        let mut t = T::new(creative);
        t.hungry();
        let st = Stack { count: 2, components: Some(STICKS.into()), ..t.sim.held(item) };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        let mut left = Vec::new();
        for n in 0..2 {
            match item {
                "stone" => {
                    let at = Pos::new(3 + n, 0, 3);
                    t.put(at, "stone");
                    let hit = [3.5 + n as f64, 1.0, 3.5];
                    let used = t.sim.player_use_item_on(t.player, Slot::MainHand, at, rdk_core::Dir::Up, hit);
                    assert_eq!(used, UseResult::Success);
                }
                "bread" => {
                    assert_eq!(t.use_item(), UseResult::Consume);
                    t.ticks(32);
                }
                _ => assert_eq!(t.use_item(), UseResult::Success),
            }
            left.push((t.slot(0), t.slot(1)));
        }
        let want = if creative {
            [(some(item, 2), None), (some(item, 2), None)]
        } else {
            [(some(item, 1), some("stick", 2)), (some("stick", 2), some("stick", 2))]
        };
        assert_eq!(left, want, "{item} {creative}");
    }
}

/// The same after a release (`ItemStack.releaseUsing`): a trident that is thrown leaves its
/// remainder in the hand.
#[test]
fn a_thrown_trident_leaves_its_remainder() {
    let mut t = T::new(false);
    let components = Some("{\"minecraft:use_remainder\":\"minecraft:stick\"}".to_string());
    let st = Stack { components, ..t.sim.held("trident") };
    t.sim.set_player_inventory_slot(t.player, 0, Some(st));
    assert_eq!(t.use_item(), UseResult::Consume);
    t.ticks(10);
    assert!(t.sim.player_release_item(t.player));
    assert_eq!(t.slot(0), some("stick", 1));
}

/// Without the component of its type a honey bottle leaves nothing.
#[test]
fn a_removed_remainder_leaves_nothing() {
    for (components, left) in [(None, some("glass_bottle", 1)), (Some("{\"!minecraft:use_remainder\":{}}"), None)] {
        let mut t = T::new(false);
        let st = Stack { count: 1, components: components.map(String::from), ..t.sim.held("honey_bottle") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        assert_eq!(t.use_item(), UseResult::Consume);
        t.ticks(40);
        assert_eq!(t.slot(0), left);
    }
}

/// `Mob.usePlayerItem` gives the remainder of what a mob is fed.
#[test]
fn feeding_a_mob_leaves_the_remainder() {
    for (components, left) in [(None, None), (Some("{\"minecraft:use_remainder\":{id:\"minecraft:bowl\"}}"), some("bowl", 1))] {
        let mut t = T::new(false);
        let cow = t.sim.summon_mob("cow", [2.5, 1.0, 0.5], &Default::default()).expect("a cow");
        let st = Stack { count: 1, components: components.map(String::from), ..t.sim.held("wheat") };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        assert!(t.sim.interact_mob(cow, t.player, Slot::MainHand));
        assert_eq!(t.slot(0), left);
    }
}
