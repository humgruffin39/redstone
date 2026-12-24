//! Expected values follow the game's `ServerPlayerGameMode.useItemOn` and what it calls, not a
//! recorded run.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::{Data, Stack};
use rdk_sim::{Dimension, EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot, UseResult};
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

const AT: Pos = Pos { x: 2, y: 1, z: 0 };
const FLOOR: Pos = Pos { x: 2, y: 0, z: 0 };

impl T {
    fn new(creative: bool) -> T {
        T::in_dimension(creative, Dimension::Overworld)
    }

    fn in_dimension(creative: bool, dimension: Dimension) -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.set_dimension(&data, dimension);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data.clone(), rules);
        sim.seed(1);
        let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -8..=8 {
            for z in -8..=8 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        let player = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative, y_rot: -90.0, ..Default::default() });
        T { sim, player }
    }

    fn put(&mut self, at: Pos, text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(at, s);
    }

    fn name(&self, at: Pos) -> String {
        let name = self.sim.data().name(self.sim.get(at)).to_string();
        name.split('[').next().unwrap().trim_start_matches("minecraft:").to_string()
    }

    fn prop(&self, at: Pos, key: &str) -> String {
        self.sim.data().get(self.sim.get(at), key).unwrap_or("-").to_string()
    }

    fn stack(&self, item: &str, count: u32) -> Stack {
        Stack { count, ..self.sim.held(item) }
    }

    /// Puts a stack in the player's selected slot, 0.
    fn hold(&mut self, item: &str, count: u32) {
        let st = self.stack(item, count);
        self.sim.set_player_inventory_slot(self.player, 0, Some(st));
    }

    fn slot(&self, i: usize) -> Option<(String, u32)> {
        self.sim.player_inventory(self.player)[i]
            .as_ref()
            .filter(|s| s.count > 0)
            .map(|s| (s.item.trim_start_matches("minecraft:").to_string(), s.count))
    }

    fn click(&mut self, at: Pos, face: Dir) -> UseResult {
        self.click_with(Slot::MainHand, at, face)
    }

    fn click_with(&mut self, hand: Slot, at: Pos, face: Dir) -> UseResult {
        let v = Pos::new(0, 0, 0).offset(face);
        let hit = [
            at.x as f64 + 0.5 + v.x as f64 * 0.5,
            at.y as f64 + 0.5 + v.y as f64 * 0.5,
            at.z as f64 + 0.5 + v.z as f64 * 0.5,
        ];
        self.sim.player_use_item_on(self.player, hand, at, face, hit)
    }

    fn entities(&self, f: impl Fn(&EntityKind) -> bool) -> usize {
        self.sim.entities().iter().filter(|e| f(&e.kind)).count()
    }

    fn items(&self) -> Vec<(String, u32)> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } => {
                    Some((stack.item.trim_start_matches("minecraft:").to_string(), stack.count))
                }
                _ => None,
            })
            .collect()
    }
}

fn some(item: &str, count: u32) -> Option<(String, u32)> {
    Some((item.to_string(), count))
}

#[test]
fn a_player_places_blocks_from_its_hand() {
    let mut t = T::new(false);
    t.hold("dispenser", 5);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "dispenser");
    // The player looks east (yaw -90), and a dispenser faces back at it.
    assert_eq!(t.prop(AT, "facing"), "west");
    assert_eq!(t.slot(0), some("dispenser", 4));

    let mut t = T::new(true);
    t.hold("stone", 5);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.slot(0), some("stone", 5));
}

/// `Level.isUnobstructed`.
#[test]
fn a_block_does_not_go_where_a_player_stands() {
    let mut t = T::new(false);
    t.hold("stone", 5);
    assert_eq!(t.click(Pos::new(0, 0, 0), Dir::Up), UseResult::Fail);
    assert_eq!(t.name(Pos::new(0, 1, 0)), "air");
    assert_eq!(t.slot(0), some("stone", 5));
}

/// `isWithinBlockInteractionRange(pos, 1.0)`: 4.5 + 1 blocks from the eyes to the block's box.
#[test]
fn a_click_out_of_reach_does_nothing() {
    let mut t = T::new(false);
    t.put(Pos::new(8, 1, 0), "lever[face=floor,facing=north,powered=false]");
    assert_eq!(t.click(Pos::new(8, 1, 0), Dir::Up), UseResult::Pass);
    assert_eq!(t.prop(Pos::new(8, 1, 0), "powered"), "false");
    t.put(AT, "lever[face=floor,facing=north,powered=false]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "powered"), "true");
}

/// `isSecondaryUseActive` needs something in a hand: with empty hands the block still reacts.
#[test]
fn a_crouching_player_holding_something_does_not_use_the_block() {
    let mut t = T::new(false);
    t.put(AT, "note_block[note=0]");
    t.sim.player_by_id_mut(t.player).unwrap().crouching = true;
    t.hold("stone", 1);
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.prop(AT, "note"), "0");
    assert_eq!(t.name(Pos::new(1, 1, 0)), "stone");
    assert_eq!(t.slot(0), None);
    t.put(Pos::new(1, 1, 0), "air");
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.prop(AT, "note"), "1");
}

/// `ButtonBlock.useWithoutItem`.
#[test]
fn a_pressed_button_consumes_the_click() {
    let mut t = T::new(false);
    t.put(AT, "stone_button[face=floor,facing=north,powered=true]");
    t.hold("stone", 3);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Consume);
    assert_eq!(t.slot(0), some("stone", 3));
}

/// `FlintAndSteelItem.useOn`.
#[test]
fn flint_and_steel_lights_fire_tnt_and_campfires() {
    let mut t = T::new(false);
    t.hold("flint_and_steel", 1);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "fire");
    let worn = |t: &T| t.sim.player_inventory(t.player)[0].as_ref().map(damage_value);
    assert_eq!(worn(&t), Some(1));

    t.put(AT, "tnt");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "air");
    assert_eq!(t.entities(|k| matches!(k, EntityKind::PrimedTnt { .. })), 1);
    assert_eq!(worn(&t), Some(2));

    t.put(AT, "campfire[lit=false]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "lit"), "true");
    assert_eq!(worn(&t), Some(3));
}

/// `FireChargeItem.useOn`.
#[test]
fn a_fire_charge_is_used_up() {
    let mut t = T::new(false);
    t.hold("fire_charge", 2);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "fire");
    assert_eq!(t.slot(0), some("fire_charge", 1));
}

/// Whether the level's generator, seeded with 5, stands where `before` leaves a fresh one.
fn drawn(t: &T, before: impl Fn(&mut rdk_sim::LegacyRandom)) -> bool {
    let mut want = rdk_sim::LegacyRandom::new(5);
    before(&mut want);
    t.sim.level_random().next_long() == want.next_long()
}

/// `FlintAndSteelItem.useOn` places the fire, whose `onPlace` draws its first delay, before its
/// sound. `FireChargeItem.useOn` plays its sound first.
#[test]
fn flint_and_steel_sounds_after_the_fire_is_there() {
    for (item, sounds) in [("flint_and_steel", 0), ("fire_charge", 2)] {
        let mut t = T::new(false);
        t.hold(item, 1);
        t.sim.seed_level_random(5);
        let now = t.sim.game_time();
        assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
        let mut want = rdk_sim::LegacyRandom::new(5);
        for _ in 0..sounds {
            want.next_float();
        }
        // `FireBlock.getFireTickDelay`.
        let delay = 30 + want.next_int(10) as u64;
        let ticks: Vec<u64> = t.sim.scheduled().iter().filter(|s| s.pos == AT).map(|s| s.trigger - now).collect();
        assert_eq!(ticks, [delay], "{item}");
    }
}

/// `TntBlock.useItemOn`.
#[test]
fn lighting_tnt_draws_the_sound_of_the_item() {
    for (item, draws) in [("flint_and_steel", 1), ("fire_charge", 2)] {
        let mut t = T::new(false);
        t.put(AT, "tnt");
        t.hold(item, 1);
        t.sim.seed_level_random(5);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        assert!(
            drawn(&t, |r| {
                // `PrimedTnt` draws its first motion.
                r.next_double();
                for _ in 0..draws {
                    r.next_float();
                }
            }),
            "{item}"
        );
    }
}

/// `BaseFireBlock.canBePlacedAt` and `BucketItem.emptyContents`.
#[test]
fn nothing_is_put_above_the_world() {
    let mut t = T::new(false);
    let top = Pos::new(0, 319, 0);
    t.put(top, "stone");
    t.sim.move_player(t.player, [2.5, 319.0, 0.5]);
    t.hold("flint_and_steel", 1);
    assert_eq!(t.click(top, Dir::Up), UseResult::Fail);
    assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(0));

    let mut t = T::in_dimension(false, Dimension::TheNether);
    let top = Pos::new(0, t.sim.dimension_type().min_y + t.sim.dimension_type().height - 1, 0);
    t.put(top, "stone");
    t.sim.move_player(t.player, [0.5, top.y as f64 + 1.0, 0.5]);
    t.sim.set_player_rotation(t.player, -90.0, 90.0);
    t.hold("water_bucket", 1);
    assert!(!t.sim.player_use_item(t.player, Slot::MainHand).consumes_action());
    assert_eq!(t.slot(0), some("water_bucket", 1));
}

/// `PotionItem.useOn`: the glass bottle is a `USE_REMAINDER`, which a creative player does not
/// get.
#[test]
fn a_water_bottle_makes_mud_and_leaves_glass() {
    for creative in [false, true] {
        let mut t = T::new(creative);
        t.put(AT, "dirt");
        let water = Stack {
            components: Some(r#"{"minecraft:potion_contents":{potion:"minecraft:water"}}"#.to_string()),
            ..t.sim.held("potion")
        };
        t.sim.set_player_inventory_slot(t.player, 0, Some(water));
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        assert_eq!(t.name(AT), "mud");
        let slots: Vec<String> = t.sim.player_inventory(t.player).iter().flatten().map(|s| s.item.clone()).collect();
        assert_eq!(slots, [if creative { "minecraft:potion" } else { "minecraft:glass_bottle" }]);
    }
}

/// `ItemStack.useOn` starts the `use_cooldown` in `applyAfterUseComponentSideEffects`, but not
/// after a failed use or a block's own reaction.
#[test]
fn an_item_used_on_a_block_rests() {
    for creative in [false, true] {
        let mut t = T::new(creative);
        let stone = Stack { components: Some("{\"minecraft:use_cooldown\":{seconds:0.29f}}".into()), ..t.stack("stone", 1) };
        let give = |t: &mut T| t.sim.set_player_inventory_slot(t.player, 0, Some(stone.clone()));
        give(&mut t);
        // The player stands there, so there is no room.
        assert_eq!(t.click(Pos::new(0, 0, 0), Dir::Up), UseResult::Fail);
        t.put(AT, "lever[face=floor]");
        assert!(t.click(AT, Dir::Up).consumes_action());
        assert_eq!(t.prop(AT, "powered"), "true");
        t.put(AT, "air");

        assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
        give(&mut t);
        t.sim.run(4);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Pass);
        t.sim.run(1);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    }
}

/// `PrimedTnt.getOwner` is the player, so the damage is `player_explosion`.
#[test]
fn tnt_a_player_lights_hurts_in_its_name() {
    let mut t = T::new(false);
    let at = Pos::new(4, 1, 0);
    t.put(at, "tnt");
    t.hold("flint_and_steel", 1);
    assert_eq!(t.click(at, Dir::Up), UseResult::Success);
    let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
    let cow = t.sim.summon_mob("iron_golem", [7.5, 1.0, 0.5], &opts).expect("a golem");
    t.sim.run(81);
    let golem = t.sim.living_by_id(cow).expect("the golem");
    assert!(golem.health < 100.0);
    assert_eq!(golem.last_hurt_by_mob, Some(t.player));
}

/// `BlockTransformers`.
#[test]
fn tools_change_the_block_they_are_used_on() {
    for (tool, from, to) in [
        ("iron_shovel", "grass_block", "dirt_path"),
        ("iron_hoe", "dirt", "farmland"),
        ("iron_hoe", "coarse_dirt", "dirt"),
        ("iron_axe", "oak_log[axis=x]", "stripped_oak_log"),
        ("iron_axe", "waxed_copper_block", "copper_block"),
        ("iron_axe", "oxidized_copper", "weathered_copper"),
    ] {
        let mut t = T::new(false);
        t.put(AT, from);
        t.hold(tool, 1);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success, "{tool} on {from}");
        assert_eq!(t.name(AT), to, "{tool} on {from}");
        if from.starts_with("oak_log") {
            assert_eq!(t.prop(AT, "axis"), "x");
        }
        assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(1));
    }
}

/// A hoe takes the roots out of rooted dirt even under a block.
#[test]
fn shovels_and_hoes_need_air_above() {
    let mut t = T::new(false);
    t.put(AT, "grass_block");
    t.put(AT.above(), "stone");
    t.hold("iron_shovel", 1);
    assert_eq!(t.click(AT, Dir::West), UseResult::Pass);
    assert_eq!(t.name(AT), "grass_block");
    t.put(AT, "rooted_dirt");
    t.hold("iron_hoe", 1);
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.name(AT), "dirt");
    assert_eq!(t.items(), vec![("hanging_roots".to_string(), 1)]);
}

/// `playerHasBlockingItemUseIntent`.
#[test]
fn a_shield_in_the_off_hand_keeps_an_axe_from_stripping() {
    let mut t = T::new(false);
    t.put(AT, "oak_log");
    t.hold("iron_axe", 1);
    let shield = t.stack("shield", 1);
    t.sim.set_player_inventory_slot(t.player, 40, Some(shield));
    assert_eq!(t.click(AT, Dir::West), UseResult::Pass);
    t.sim.player_by_id_mut(t.player).unwrap().crouching = true;
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.name(AT), "stripped_oak_log");
}

/// `CauldronInteractions`. A creative player gets a filled bucket only if it has none.
#[test]
fn buckets_and_cauldrons_trade_their_contents() {
    let mut t = T::new(false);
    t.put(AT, "cauldron");
    t.hold("water_bucket", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!((t.name(AT).as_str(), t.prop(AT, "level").as_str()), ("water_cauldron", "3"));
    assert_eq!(t.slot(0), some("bucket", 1));
    // The full bucket does not fit in the hand with the empty ones.
    t.hold("bucket", 3);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "cauldron");
    assert_eq!((t.slot(0), t.slot(1)), (some("bucket", 2), some("water_bucket", 1)));

    let mut t = T::new(true);
    for _ in 0..2 {
        t.put(AT, "lava_cauldron");
        t.hold("bucket", 1);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    }
    assert_eq!((t.slot(0), t.slot(1), t.slot(2)), (some("bucket", 1), some("lava_bucket", 1), None));
}

/// `AbstractCauldronBlock`.
#[test]
fn lava_does_not_go_in_a_cauldron_under_water() {
    let mut t = T::new(false);
    t.put(AT, "cauldron");
    t.put(AT.above(), "water");
    t.hold("lava_bucket", 1);
    assert_eq!(t.click(AT, Dir::West), UseResult::Consume);
    assert_eq!((t.name(AT).as_str(), t.slot(0)), ("cauldron", some("lava_bucket", 1)));
}

#[test]
fn blocks_take_one_of_the_held_item() {
    let mut t = T::new(false);
    for (block, item) in
        [("lectern", "book"), ("composter[level=0]", "pumpkin_pie"), ("flower_pot", "poppy"), ("cake", "candle")]
    {
        let item = if item == "book" { "written_book" } else { item };
        t.put(AT, block);
        t.hold(item, 3);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success, "{item}");
        assert_eq!(t.slot(0), some(item, 2), "{item}");
    }
    t.put(AT, "potted_poppy");
    t.sim.set_player_inventory_slot(t.player, 0, None);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!((t.name(AT).as_str(), t.slot(0)), ("flower_pot", some("poppy", 1)));
    t.sim.set_player_inventory_slot(t.player, 0, None);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Consume);
}

/// `CakeBlock.eat`: 2 food and `2 * 0.1 * 2` saturation.
#[test]
fn a_hungry_player_eats_cake() {
    let mut t = T::new(false);
    t.put(AT, "cake");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Pass);
    let mut food = t.sim.player_food(t.player).unwrap();
    food.food_level = 10;
    food.saturation = 1.0;
    t.sim.set_player_food(t.player, food);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "bites"), "1");
    let food = t.sim.player_food(t.player).unwrap();
    assert_eq!(food.food_level, 12);
    assert!((food.saturation - 1.4).abs() < 1e-6, "{}", food.saturation);
}

/// `ShelfBlock.swapSingleItem`, and `ShelfBlock.swapHotbar` with the hotbar's last three slots.
#[test]
fn a_shelf_swaps_with_the_hand_or_the_hotbar() {
    let mut t = T::new(false);
    t.put(AT, "oak_shelf[facing=west,powered=false]");
    t.hold("stone", 5);
    // The middle of the front is slot 1.
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.slot(0), None);
    t.hold("dirt", 2);
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.slot(0), some("stone", 5));

    t.put(FLOOR, "redstone_block");
    t.put(AT, "oak_shelf[facing=west,powered=true]");
    let torch = t.stack("torch", 7);
    t.sim.set_player_inventory_slot(t.player, 8, Some(torch));
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.slot(8), None);
    assert_eq!(t.click(AT, Dir::West), UseResult::Success);
    assert_eq!(t.slot(8), some("torch", 7));
}

/// `CampfireBlockEntity.placeFood`. The recipe takes 600 ticks.
#[test]
fn food_cooks_on_a_campfire() {
    let mut t = T::new(false);
    t.put(AT, "campfire[lit=true]");
    t.hold("beef", 6);
    for left in [5, 4, 3, 2] {
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        assert_eq!(t.slot(0), some("beef", left));
    }
    assert_eq!(t.click(AT, Dir::Up), UseResult::Consume);
    t.sim.run(599);
    assert!(t.items().is_empty());
    t.sim.run(1);
    assert_eq!(t.items().iter().map(|i| i.1).sum::<u32>(), 4);
    assert!(t.items().iter().all(|i| i.0 == "cooked_beef"));
}

#[test]
fn a_placed_block_keeps_its_items_components() {
    let mut t = T::new(false);
    let mut st = t.stack("shulker_box", 1);
    st.components = Some("{\"minecraft:container\":[{slot:4,item:{id:\"minecraft:stone\",count:9}}]}".to_string());
    t.sim.set_player_inventory_slot(t.player, 0, Some(st));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    let Data::Container(inv) = &t.sim.block_entity(AT).expect("the box").data else { panic!("no container") };
    assert_eq!(inv.items[4].as_ref().map(|s| (s.item.as_str(), s.count)), Some(("minecraft:stone", 9)));

    let mut t = T::new(false);
    let mut st = t.stack("redstone_lamp", 1);
    st.components = Some("{\"minecraft:block_state\":{lit:\"true\"}}".to_string());
    t.sim.set_player_inventory_slot(t.player, 0, Some(st));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "lit"), "true");
}

/// `ItemStackTemplate.create` makes nothing of a worn-out tool. An iron axe lasts 250.
#[test]
fn a_worn_out_tool_is_lost_from_what_a_player_uses() {
    let axe = |damage: i32| format!("{{id:iron_axe,components:{{damage:{damage}}}}}");
    let mut t = T::new(false);
    let mut st = t.stack("shulker_box", 1);
    st.components = Some(format!("{{'minecraft:container':[{{slot:4,item:{}}},{{slot:5,item:{}}}]}}", axe(250), axe(249)));
    t.sim.set_player_inventory_slot(t.player, 0, Some(st));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    let Data::Container(inv) = &t.sim.block_entity(AT).expect("the box").data else { panic!("no container") };
    assert_eq!((inv.items[4].is_some(), inv.items[5].is_some()), (false, true));

    for (damage, thrown) in [(250, 0), (249, 1)] {
        let mut t = T::new(false);
        let mut st = t.stack("bundle", 1);
        st.components = Some(format!("{{'minecraft:bundle_contents':[{}]}}", axe(damage)));
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        t.sim.player_use_item(t.player, Slot::MainHand);
        t.sim.run(3);
        assert_eq!(t.items().len(), thrown, "{damage}");
        let left = t.sim.player_inventory(t.player)[0].as_ref().and_then(|s| s.components.clone());
        assert!(!left.unwrap_or_default().contains("iron_axe"), "{damage}");
    }
}

/// `EnderEyeItem.useOn`.
#[test]
fn the_last_eye_opens_the_end_portal() {
    let mut t = T::new(false);
    let c = Pos::new(4, 1, 0);
    for k in -1..=1 {
        t.put(Pos::new(c.x + k, 1, c.z - 2), "end_portal_frame[facing=south,eye=true]");
        t.put(Pos::new(c.x + k, 1, c.z + 2), "end_portal_frame[facing=north,eye=true]");
        t.put(Pos::new(c.x + 2, 1, c.z + k), "end_portal_frame[facing=west,eye=true]");
        let eye = k != 0;
        t.put(Pos::new(c.x - 2, 1, c.z + k), &format!("end_portal_frame[facing=east,eye={eye}]"));
    }
    t.hold("ender_eye", 2);
    assert_eq!(t.click(Pos::new(c.x - 2, 1, c.z), Dir::Up), UseResult::Success);
    assert_eq!(t.slot(0), some("ender_eye", 1));
    for x in -1..=1 {
        for z in -1..=1 {
            assert_eq!(t.name(Pos::new(c.x + x, 1, c.z + z)), "end_portal");
        }
    }
}

/// `EndCrystalItem.useOn`, `ArmorStandItem.useOn` and `SpawnEggItem.useOn`.
#[test]
fn items_that_make_entities() {
    let mut t = T::new(false);
    t.put(FLOOR, "obsidian");
    t.hold("end_crystal", 2);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Fail);
    assert_eq!(t.slot(0), some("end_crystal", 1));
    assert_eq!(t.entities(|k| matches!(k, EntityKind::EndCrystal { show_bottom: false, .. })), 1);

    let mut t = T::new(false);
    t.hold("armor_stand", 2);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    let stand =
        t.sim.entities().iter().find(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:armor_stand"));
    let stand = stand.expect("a stand");
    assert_eq!(stand.pos, [2.5, 1.0, 0.5]);
    // Yaw -90 less 180, wrapped, in steps of 45.
    assert!(matches!(&stand.kind, EntityKind::Living(l) if l.y_rot == 90.0));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Fail);

    let mut t = T::new(false);
    t.hold("cow_spawn_egg", 2);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.entities(|k| matches!(k, EntityKind::Living(l) if l.id == "minecraft:cow")), 1);
    t.put(Pos::new(3, 1, 0), "spawner");
    assert_eq!(t.click(Pos::new(3, 1, 0), Dir::West), UseResult::Success);
    assert_eq!(t.slot(0), None);
    let data = t.sim.block_entity(Pos::new(3, 1, 0)).and_then(|b| b.nbt.clone()).expect("the spawner");
    let id = rdk_core::nbt::path(&data, &["SpawnData", "entity", "id"]).cloned();
    assert_eq!(id, Some(Nbt::String("minecraft:cow".to_string())));
}

/// `BaseSpawner.setEntityId` renames the spawn data in place. Drawn spawn data is the entry of the
/// potentials itself; loaded spawn data is a copy, even when it reads the same.
#[test]
fn an_egg_renames_the_potential_a_spawner_drew() {
    let at = Pos::new(3, 1, 0);
    let potentials = r#"SpawnPotentials:[{weight:1,data:{entity:{id:"minecraft:pig"}}}]"#;
    for (tag, renamed) in [
        (format!("{{{potentials}}}"), true),
        (format!(r#"{{SpawnData:{{entity:{{id:"minecraft:pig"}}}},{potentials}}}"#), false),
    ] {
        let mut t = T::new(false);
        t.hold("cow_spawn_egg", 1);
        t.put(at, "spawner");
        t.sim.load_block_entity(at, from_snbt(&tag).unwrap());
        assert_eq!(t.click(at, Dir::West), UseResult::Success);
        let data = t.sim.block_entity(at).and_then(|b| b.nbt.clone()).expect("the spawner");
        let id = |d: &Nbt| rdk_core::nbt::path(d, &["entity", "id"]).cloned();
        let Some(Nbt::List(l)) = rdk_core::nbt::path(&data, &["SpawnPotentials"]) else { panic!("{data:?}") };
        let entry = rdk_core::nbt::path(&l[0], &["data"]).and_then(id);
        let want = if renamed { "minecraft:cow" } else { "minecraft:pig" };
        assert_eq!(entry, Some(Nbt::String(want.into())), "{tag}");
        assert_eq!(rdk_core::nbt::path(&data, &["SpawnData"]).and_then(id), Some(Nbt::String("minecraft:cow".into())));
    }
}

/// `HoneycombItem.useOn` and `BoneMealItem.useOn`.
#[test]
fn honeycomb_and_bone_meal_are_used_up() {
    let mut t = T::new(false);
    t.put(AT, "copper_block");
    t.hold("honeycomb", 2);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!((t.name(AT).as_str(), t.slot(0)), ("waxed_copper_block", some("honeycomb", 1)));
    assert_eq!(t.click(AT, Dir::Up), UseResult::Pass);
    assert_eq!(t.slot(0), some("honeycomb", 1));
    t.put(FLOOR, "farmland");
    t.put(AT, "wheat[age=0]");
    t.hold("bone_meal", 2);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.slot(0), some("bone_meal", 1));
}

/// `LodestoneTracker`: only a single compass changes in the hand.
#[test]
fn a_compass_remembers_a_lodestone() {
    let mut t = T::new(false);
    t.put(AT, "lodestone");
    t.hold("compass", 2);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!((t.slot(0), t.slot(1)), (some("compass", 1), some("compass", 1)));
    let tracked = t.sim.player_inventory(t.player)[1].clone().unwrap();
    let comps = from_snbt(&tracked.components.unwrap()).unwrap();
    let pos = rdk_core::nbt::path(&comps, &["minecraft:lodestone_tracker", "target", "pos"]).cloned();
    assert!(matches!(pos, Some(Nbt::IntArray(a)) if a.iter().copied().collect::<Vec<i32>>() == [2, 1, 0]));
}

#[test]
fn a_compass_remembers_the_dimension_of_a_lodestone() {
    for (dimension, id) in [
        (Dimension::Overworld, "minecraft:overworld"),
        (Dimension::TheNether, "minecraft:the_nether"),
        (Dimension::TheEnd, "minecraft:the_end"),
    ] {
        let mut t = T::in_dimension(false, dimension);
        t.put(AT, "lodestone");
        t.hold("compass", 1);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        let tracked = t.sim.player_inventory(t.player)[0].clone().unwrap();
        let comps = from_snbt(&tracked.components.unwrap()).unwrap();
        let kept = rdk_core::nbt::path(&comps, &["minecraft:lodestone_tracker", "target", "dimension"]).cloned();
        assert!(matches!(kept, Some(Nbt::String(d)) if d == id), "{id}");
    }
}

/// Stone (hardness 1.5) loses `6 / 1.5 / 30` a tick to an iron pickaxe. The server accepts the
/// client's word from 0.7 on, which is 5 ticks after the start.
#[test]
fn a_player_digs_as_fast_as_its_tool() {
    let mut t = T::new(false);
    t.put(AT, "stone");
    t.hold("iron_pickaxe", 1);
    t.sim.run(2);
    assert!(!t.sim.player_start_digging(t.player, AT));
    t.sim.run(5);
    assert!(t.sim.player_stop_digging(t.player, AT));
    assert_eq!(t.name(AT), "air");
    assert_eq!(t.items(), vec![("cobblestone".to_string(), 1)]);
    assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(1));

    // After a stop that came too early, `ServerPlayerGameMode.tick` goes on with
    // `gameTicks - delayedTickStart`: the block breaks 7 ticks after the start, at `0.1333 * 8`.
    for start in [2, 7] {
        let mut t = T::new(false);
        t.put(AT, "stone");
        t.hold("iron_pickaxe", 1);
        t.sim.run(start);
        t.sim.player_start_digging(t.player, AT);
        t.sim.run(4);
        assert!(!t.sim.player_stop_digging(t.player, AT));
        assert_eq!(t.name(AT), "stone");
        t.sim.run(2);
        assert_eq!(t.name(AT), "stone", "started in tick {start}");
        t.sim.run(1);
        assert_eq!(t.name(AT), "air", "started in tick {start}");
    }
}

/// `JukeboxBlockEntity.onSongChanged` calls `setChanged`, which reaches a comparator behind a full
/// block.
#[test]
fn a_comparator_behind_a_block_sees_the_record_go() {
    let mut t = T::new(false);
    t.put(AT, "jukebox[has_record=false]");
    t.put(AT.offset(Dir::East), "stone");
    let comparator = AT.offset(Dir::East).offset(Dir::East);
    t.put(comparator, "comparator[facing=west]");
    t.hold("music_disc_cat", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    t.sim.run(4);
    assert_eq!(t.prop(comparator, "powered"), "true");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    t.sim.run(4);
    assert_eq!(t.prop(comparator, "powered"), "false");
}

/// `LeverBlock.useWithoutItem` calls `pull` with no player, so the shrieker has nobody to shriek
/// at. A button's event names the player.
#[test]
fn a_shrieker_answers_a_button_but_not_a_lever() {
    for (block, shrieks) in [("lever[face=floor]", false), ("stone_button[face=floor]", true)] {
        let mut t = T::new(false);
        t.put(AT, block);
        t.put(Pos::new(4, 1, 0), "sculk_sensor");
        let shrieker = Pos::new(6, 1, 0);
        t.put(shrieker, "sculk_shrieker[can_summon=false]");
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        let mut heard = false;
        let mut shrieked = false;
        for _ in 0..15 {
            t.sim.run(1);
            heard |= t.prop(Pos::new(4, 1, 0), "sculk_sensor_phase") == "active";
            shrieked |= t.prop(shrieker, "shrieking") == "true";
        }
        assert!(heard, "{block}");
        assert_eq!(shrieked, shrieks, "{block}");
    }
}

/// `ServerPlayerGameMode.useItemOn` opens `getMenuProvider` for a spectator. A shulker box checks
/// the room for its lid only in `useWithoutItem`.
#[test]
fn a_spectator_looks_into_a_blocked_shulker_box() {
    let mut t = T::new(false);
    t.put(AT, "shulker_box[facing=up]");
    t.put(AT.above(), "stone");
    let ghost = PlayerOptions { spectator: true, ..Default::default() };
    t.player = t.sim.add_player([0.5, 1.0, 0.5], &ghost);
    assert_eq!(t.click(AT, Dir::West), UseResult::Consume);
    assert!(t.sim.player_has_container_open(t.player, AT));
}

/// `playerDestroy` costs 0.005 exhaustion. A block of no hardness wears no tool.
#[test]
fn breaking_without_the_right_tool_drops_nothing() {
    let mut t = T::new(false);
    t.put(AT, "stone");
    assert!(t.sim.player_destroy_block(t.player, AT));
    assert!(t.items().is_empty());
    assert_eq!(t.sim.player_food(t.player).unwrap().exhaustion, 0.0);
    t.put(AT, "redstone_wire");
    t.hold("iron_pickaxe", 1);
    assert!(t.sim.player_start_digging(t.player, AT));
    assert_eq!(t.items(), vec![("redstone".to_string(), 1)]);
    assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(0));
    assert_eq!(t.sim.player_food(t.player).unwrap().exhaustion, 0.005);
}

/// A full shulker box drops even in creative.
#[test]
fn a_creative_player_breaks_at_once() {
    let mut t = T::new(true);
    t.put(AT, "stone");
    t.hold("iron_sword", 1);
    assert!(!t.sim.player_start_digging(t.player, AT));
    t.hold("iron_pickaxe", 1);
    assert!(t.sim.player_start_digging(t.player, AT));
    assert!(t.items().is_empty());
    assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(0));

    let mut box_ = t.stack("shulker_box", 1);
    box_.components = Some("{\"minecraft:container\":[{slot:4,item:{id:\"minecraft:stone\",count:9}}]}".to_string());
    t.sim.set_player_inventory_slot(t.player, 0, Some(box_));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    t.sim.set_player_inventory_slot(t.player, 0, None);
    assert!(t.sim.player_start_digging(t.player, AT));
    let dropped = t.sim.entities().iter().find_map(|e| match &e.kind {
        EntityKind::Item { stack, .. } => stack.components.clone(),
        _ => None,
    });
    assert!(dropped.expect("the box with its items").contains("minecraft:stone"));
}

/// `LivingEntity.drop`.
#[test]
fn a_player_drops_what_it_holds() {
    let mut t = T::new(false);
    t.hold("stone", 5);
    assert!(t.sim.player_drop_selected(t.player, false));
    let one = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).expect("an item").uid;
    assert_eq!(t.slot(0), some("stone", 4));
    let e = t.sim.entities().iter().find(|e| e.uid == one).unwrap();
    assert!(matches!(&e.kind, EntityKind::Item { stack, pickup_delay: 40, .. } if stack.count == 1));
    // East at 0.3, with up to 0.02 to any side.
    assert!((e.vel[0] - 0.3).abs() < 0.021 && e.vel[2].abs() < 0.021, "{:?}", e.vel);
    t.sim.player_drop_selected(t.player, true);
    assert_eq!(t.slot(0), None);
}

/// `Level.mayInteract`.
#[test]
fn a_player_leaves_blocks_beyond_the_border_alone() {
    let mut t = T::new(true);
    t.put(AT, "lever[face=floor,facing=north]");
    // The border is 2 blocks from the centre, so the block at x 2 lies just beyond it.
    t.sim.world_border_mut().set_size(4.0);
    let hit = [2.5, 1.5, 0.5];
    assert_eq!(t.sim.player_use_item_on(t.player, Slot::MainHand, AT, Dir::Up, hit), UseResult::Pass);
    assert_eq!(t.prop(AT, "powered"), "false");
    assert!(!t.sim.player_start_digging(t.player, AT));
    assert_eq!(t.name(AT), "lever");
    t.sim.world_border_mut().set_size(40.0);
    assert_eq!(t.sim.player_use_item_on(t.player, Slot::MainHand, AT, Dir::Up, hit), UseResult::Success);
    assert_eq!(t.prop(AT, "powered"), "true");
}

#[test]
fn a_click_opens_the_menus_of_blocks() {
    for block in ["dropper", "hopper", "crafter", "crafting_table"] {
        let mut t = T::new(true);
        t.put(AT, block);
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success, "{block}");
        assert!(!t.sim.player_menu_slots(t.player).is_empty(), "{block}");
    }
}

/// `ShearsItem.useOn` sets a growing plant's tip to its last age.
#[test]
fn shears_stop_a_plant_from_growing() {
    let mut t = T::new(false);
    t.put(AT, "twisting_vines[age=3]");
    t.hold("shears", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "age"), "25");
    assert_eq!(t.sim.player_inventory(t.player)[0].as_ref().map(damage_value), Some(1));
    assert_eq!(t.click(AT, Dir::Up), UseResult::Pass);
}

/// `handleUseItemOn` swings the hand after a successful click, which resets the attack ticker.
#[test]
fn a_successful_click_starts_the_attack_over() {
    let mut t = T::new(false);
    t.sim.run(30);
    let ticker = |t: &T| t.sim.living_by_id(t.player).unwrap().player.as_ref().unwrap().attack_strength_ticker;
    assert!(ticker(&t) >= 30);
    t.hold("stone", 1);
    t.sim.run(30);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(ticker(&t), 0);
}

/// `FireworkRocketItem.useOn`.
#[test]
fn a_gliding_player_sets_no_rocket_on_a_block() {
    let mut t = T::new(false);
    t.hold("firework_rocket", 2);
    t.sim.move_player(t.player, [0.5, 2.5, 0.5]);
    let elytra = t.sim.held("elytra");
    t.sim.living_by_id_mut(t.player).unwrap().equipment[Slot::Chest as usize] = Some(elytra);
    assert!(t.sim.player_start_gliding(t.player));
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Pass);
    assert_eq!(t.slot(0), some("firework_rocket", 2));
}

/// `BedBlock.destroyOnUse`.
#[test]
fn a_bed_blows_up_in_the_nether() {
    let foot = Pos::new(1, 1, 2);
    let head = Pos::new(2, 1, 2);
    for (bed, crater) in [("red_bed", true), ("straw_bed", false)] {
        let mut t = T::in_dimension(false, Dimension::TheNether);
        t.put(foot, &format!("{bed}[facing=east,part=foot]"));
        t.put(head, &format!("{bed}[facing=east,part=head]"));
        assert_eq!(t.click(foot, Dir::Up), UseResult::Success);
        assert_ne!(t.name(foot), bed);
        assert_ne!(t.name(head), bed);
        let floor = t.name(Pos::new(2, 0, 2));
        assert_eq!(floor != "stone", crater, "{bed}: {floor}");
        assert!(t.sim.living_by_id(t.player).is_none_or(|l| l.sleeping.is_none()));
    }
}

/// `RespawnAnchorBlock.useWithoutItem`: setting the same spawn again only takes the click.
#[test]
fn a_respawn_anchor_works_in_the_nether() {
    let mut t = T::in_dimension(false, Dimension::TheNether);
    t.put(AT, "respawn_anchor[charges=1]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Consume);
    assert_eq!(t.name(AT), "respawn_anchor");

    let mut t = T::new(false);
    t.put(AT, "respawn_anchor[charges=1]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_ne!(t.name(AT), "respawn_anchor");
}

/// `BucketItem.emptyContents`.
#[test]
fn water_evaporates_in_the_nether() {
    for (item, block) in [("water_bucket", "air"), ("lava_bucket", "lava")] {
        let mut t = T::in_dimension(false, Dimension::TheNether);
        t.sim.living_by_id_mut(t.player).unwrap().x_rot = 45.0;
        t.hold(item, 1);
        assert_eq!(t.sim.player_use_item(t.player, Slot::MainHand), UseResult::Success, "{item}");
        assert_eq!(t.slot(0), some("bucket", 1));
        let poured = (-3..=5).any(|x| t.name(Pos::new(x, 1, 0)) == "lava");
        assert_eq!(poured, block == "lava", "{item}");
        assert!((-3..=5).all(|x| t.name(Pos::new(x, 1, 0)) != "water"));
    }
}

/// `DebugStickItem.canDestroyBlock`: a hit chooses the next property, in alphabetical order.
#[test]
fn a_debug_stick_chooses_a_property_and_cycles_it() {
    let mut t = T::new(true);
    t.sim.living_by_id_mut(t.player).unwrap().player.as_mut().unwrap().operator = true;
    t.put(AT, "observer[facing=north,powered=false]");
    t.hold("debug_stick", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "facing"), "east");
    // Nothing is chosen yet, so the first hit takes `facing` and the second `powered`.
    for _ in 0..2 {
        assert!(!t.sim.player_destroy_block(t.player, AT));
    }
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(t.prop(AT, "powered"), "true");
    assert_eq!(t.prop(AT, "facing"), "east");
}

/// `Sheep.mobInteract` uses the dye up in creative too, but not on a sheep of that colour or a
/// sheared one.
#[test]
fn a_dye_colours_a_sheep() {
    let mut t = T::new(false);
    let sheep = t.sim.summon_mob("minecraft:sheep", [2.0, 1.0, 0.5], &MobOptions::default()).unwrap();
    t.sim.set_sheep_wool(sheep, "white", false);
    t.hold("red_dye", 3);
    assert!(t.sim.player_interact(t.player, sheep, Slot::MainHand));
    assert_eq!(t.sim.sheep_wool(sheep), Some(("red", false)));
    assert_eq!(t.slot(0), some("red_dye", 2));
    assert!(t.sim.player_interact(t.player, sheep, Slot::MainHand));
    assert_eq!(t.slot(0), some("red_dye", 2));
    t.sim.set_sheep_wool(sheep, "white", true);
    assert!(!t.sim.player_interact(t.player, sheep, Slot::MainHand));
    assert_eq!(t.slot(0), some("red_dye", 2));

    let mut t = T::new(true);
    let sheep = t.sim.summon_mob("minecraft:sheep", [2.0, 1.0, 0.5], &MobOptions::default()).unwrap();
    t.sim.set_sheep_wool(sheep, "white", false);
    t.hold("red_dye", 3);
    assert!(t.sim.player_interact(t.player, sheep, Slot::MainHand));
    assert_eq!(t.slot(0), some("red_dye", 2));
}

/// `KnowledgeBookItem.use` fails when the book teaches nothing, but still uses it up.
#[test]
fn a_knowledge_book_is_used_up() {
    let mut t = T::new(false);
    t.hold("knowledge_book", 1);
    assert_eq!(t.sim.player_use_item(t.player, Slot::MainHand), UseResult::Fail);
    assert_eq!(t.slot(0), None);
}

/// `BeehiveBlock.useItemOn` shrinks the bottles in creative too.
#[test]
fn a_creative_player_s_bottles_are_used_up_on_a_hive() {
    let mut t = T::new(true);
    t.hold("glass_bottle", 2);
    for want in [[some("glass_bottle", 1), some("honey_bottle", 1)], [some("honey_bottle", 1), some("honey_bottle", 1)]] {
        t.put(AT, "beehive[honey_level=5]");
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        assert_eq!([t.slot(0), t.slot(1)], want);
    }
}

/// `harvest/sweet_berry_bush`: 1 or 2 berries by the table's own sequence, and 1 more when fully
/// grown.
#[test]
fn harvests_give_what_their_loot_tables_say() {
    let mut t = T::new(false);
    t.sim.set_player_inventory_slot(t.player, 0, None);
    let more = t.sim.with_random_sequence("minecraft:harvest/sweet_berry_bush", |next| [(); 12].map(|_| 1 + next(2) as u32));
    let mut before = 0;
    let mut given = |t: &T| {
        let all: u32 = t.items().iter().map(|i| i.1).sum();
        std::mem::replace(&mut before, all).abs_diff(all)
    };
    for (n, more) in more.into_iter().enumerate() {
        let age = 2 + n % 2;
        t.put(AT, &format!("sweet_berry_bush[age={age}]"));
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
        assert_eq!(given(&t), more + n as u32 % 2, "bush {n}");
    }
    t.put(AT, "cave_vines[berries=true]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(given(&t), 1);
    t.put(AT, "pumpkin");
    t.hold("shears", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!(given(&t), 4);
}

/// `Player.blockActionRestricted` and `ItemStack.useOn`.
#[test]
fn an_adventurer_touches_only_what_its_items_allow() {
    let mut t = T::new(false);
    t.sim.player_by_id_mut(t.player).unwrap().adventure = true;
    let give = |t: &mut T, item: &str, components: &str| {
        let st = Stack { components: Some(components.into()), ..t.stack(item, 5) };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
    };
    t.hold("stone", 5);
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Pass);
    give(&mut t, "stone", "{\"minecraft:can_place_on\":{blocks:\"minecraft:dirt\"}}");
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Pass);
    give(&mut t, "stone", "{\"minecraft:can_place_on\":[{blocks:\"minecraft:dirt\"},{blocks:\"#minecraft:base_stone_overworld\"}]}");
    assert_eq!(t.click(FLOOR, Dir::Up), UseResult::Success);
    assert_eq!(t.name(AT), "stone");
    assert!(!t.sim.player_destroy_block(t.player, AT));
    t.hold("diamond_pickaxe", 1);
    assert!(!t.sim.player_destroy_block(t.player, AT));
    give(&mut t, "stick", "{\"minecraft:can_break\":{blocks:\"minecraft:stone\"}}");
    assert!(t.sim.player_destroy_block(t.player, AT));
    assert_eq!(t.name(AT), "air");
    // The predicate asks for the state too.
    let slab = "{\"minecraft:can_break\":{blocks:\"minecraft:oak_slab\",state:{type:\"top\"}}}";
    give(&mut t, "stick", slab);
    t.put(AT, "oak_slab[type=bottom,waterlogged=false]");
    assert!(!t.sim.player_destroy_block(t.player, AT));
    t.put(AT, "oak_slab[type=top,waterlogged=false]");
    assert!(t.sim.player_destroy_block(t.player, AT));
    // These blocks need the right to build; a lever does not.
    t.sim.set_player_inventory_slot(t.player, 0, None);
    for (block, prop) in [
        ("repeater[delay=1,facing=north,locked=false,powered=false]", "delay"),
        ("comparator[facing=north,mode=compare,powered=false]", "mode"),
        ("daylight_detector[inverted=false,power=0]", "inverted"),
        ("candle[candles=1,lit=true,waterlogged=false]", "lit"),
    ] {
        t.put(AT, block);
        let before = t.prop(AT, prop);
        t.click(AT, Dir::Up);
        assert_eq!(t.prop(AT, prop), before, "{block}");
        t.sim.player_by_id_mut(t.player).unwrap().adventure = false;
        t.click(AT, Dir::Up);
        assert_ne!(t.prop(AT, prop), before, "{block}");
        t.sim.player_by_id_mut(t.player).unwrap().adventure = true;
    }
    t.put(AT, "lever[face=floor,facing=north,powered=false]");
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    // `TntBlock.prime` lights nothing, but the click is used.
    t.put(AT, "tnt[unstable=false]");
    t.hold("flint_and_steel", 1);
    assert_eq!(t.click(AT, Dir::Up), UseResult::Success);
    assert_eq!((t.name(AT).as_str(), t.entities(|k| matches!(k, EntityKind::PrimedTnt { .. }))), ("tnt", 0));
}

/// `CushionItem.recalculateContextForSpecialCollisionShapes`: the look goes on to the collision
/// shape, so a click on the inside of a cauldron counts as one on its bottom.
#[test]
fn a_cushion_aimed_into_a_cauldron_lies_on_its_bottom() {
    let mut t = T::new(false);
    t.put(AT, "cauldron");
    let y = AT.y as f64 + 0.25;
    let held = Some(t.stack("white_cushion", 2));
    let above = t.sim.add_player([2.5, 3.0, 0.5], &PlayerOptions { main_hand: held, ..Default::default() });
    let used = t.sim.player_use_item_on(above, Slot::MainHand, AT, Dir::North, [2.5, y, 0.5]);
    let at: Vec<_> = t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Attached(_))).map(|e| e.pos).collect();
    assert_eq!((used, at), (UseResult::Success, vec![[2.5, y, 0.5]]));
}

/// `ITEM_USED`: water poured onto water counts what is left in the hand.
#[test]
fn blocks_count_the_items_they_use() {
    let used = |creative: bool, block: &str, item: &str, count: u32, of: &[&str]| {
        let mut t = T::new(creative);
        t.put(AT, block);
        let water = (item == "potion").then(|| "{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}".to_string());
        let st = Stack { components: water, ..t.stack(item, count) };
        t.sim.set_player_inventory_slot(t.player, 0, Some(st));
        assert_eq!(t.click(AT, Dir::Up), UseResult::Success, "{block} {item}");
        of.iter().map(|i| t.sim.player_stat(t.player, &format!("minecraft.used:minecraft.{i}"))).collect::<Vec<_>>()
    };
    assert_eq!(used(false, "composter[level=6]", "pumpkin_pie", 1, &["pumpkin_pie"]), [1]);
    assert_eq!(used(false, "composter[level=7]", "pumpkin_pie", 1, &["pumpkin_pie"]), [0]);
    assert_eq!(used(false, "campfire[lit=true]", "iron_shovel", 1, &["iron_shovel"]), [0]);
    let bottle = ["potion", "air"];
    assert_eq!(used(false, "cauldron", "potion", 1, &bottle), [1, 0]);
    assert_eq!(used(false, "water_cauldron[level=1]", "potion", 1, &bottle), [0, 1]);
    assert_eq!(used(false, "water_cauldron[level=1]", "potion", 2, &bottle), [1, 0]);
    assert_eq!(used(true, "water_cauldron[level=1]", "potion", 1, &bottle), [1, 0]);
}
