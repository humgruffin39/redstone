//! `/give`, `/clear`, `/item` and the conditions on items and slots.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// A sim with one player.
fn with_player() -> (Sim, u64) {
    let mut s = sim();
    let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    (s, p)
}

/// What is in a slot of a player's inventory.
fn slot(s: &Sim, p: u64, n: usize) -> Option<(String, u32)> {
    s.player_inventory(p)[n].as_ref().map(|st| (st.item.trim_start_matches("minecraft:").to_string(), st.count))
}

fn has(item: &str, count: u32) -> Option<(String, u32)> {
    Some((item.to_string(), count))
}

/// The stacks lying about, with their age, pickup delay and whether they are for one player.
fn dropped(s: &Sim) -> Vec<(u32, i32, i32, bool)> {
    let of = |e: &rdk_sim::Entity| match &e.kind {
        rdk_sim::EntityKind::Item { stack, age, pickup_delay } => {
            let data = s.entity_data(e.uid).unwrap();
            Some((stack.count, *age, *pickup_delay, path(&data, &["Owner"]).is_some()))
        }
        _ => None,
    };
    s.entities().iter().filter(|e| e.alive).filter_map(of).collect()
}

#[test]
fn give_fills_the_inventory_and_drops_the_rest() {
    let (mut s, p) = with_player();
    assert_eq!(result(&mut s, "give @a stone 70"), 1);
    assert_eq!((slot(&s, p, 0), slot(&s, p, 1)), (has("stone", 64), has("stone", 6)));
    // One that cannot be picked up is shown for each stack.
    assert_eq!(dropped(&s), [(1, 5999, 32767, false), (1, 5999, 32767, false)]);
    s.run(2);
    assert_eq!(dropped(&s), []);

    ok(&mut s, "item fill entity @p inventory.* with dirt 64");
    ok(&mut s, "item fill entity @p hotbar.* with dirt 64");
    ok(&mut s, "give @p dirt 3");
    assert_eq!(dropped(&s), [(3, 0, 0, true)]);

    let most = "commands.give.failed.toomanyitems: 6400 minecraft:stone";
    assert_eq!(run(&mut s, "give @p stone 6401"), failed(most));
    assert_eq!(run(&mut s, "give @a[tag=none] stone"), failed("argument.entity.notfound.player"));
    assert_eq!(syntax(&mut s, "give @e stone"), "argument.player.entities");
    assert_eq!(syntax(&mut s, "give @p stone 0"), "argument.integer.low: 1 0");
}

/// `ItemEntity.playerTouch`: an item with a target is picked up by nobody else.
#[test]
fn what_is_dropped_for_one_player_is_not_for_another() {
    let (mut s, p) = with_player();
    let near = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    for range in ["inventory.*", "hotbar.*"] {
        ok(&mut s, &format!("item fill entity @a[limit=1,sort=arbitrary] {range} with dirt 64"));
    }
    ok(&mut s, "give @a[limit=1,sort=arbitrary] stone 3");
    assert_eq!(dropped(&s), [(3, 0, 0, true)]);
    s.run(3);
    assert_eq!((dropped(&s).len(), slot(&s, near, 0)), (1, None));
    ok(&mut s, "clear @a dirt");
    s.run(3);
    assert_eq!((dropped(&s).len(), slot(&s, p, 0)), (0, has("stone", 3)));

    // What is for one does not join what is for the other.
    ok(&mut s, "item fill entity @a hotbar.* with dirt 64");
    ok(&mut s, "item fill entity @a inventory.* with dirt 64");
    ok(&mut s, "give @a gravel");
    s.run(45);
    assert_eq!(dropped(&s).iter().map(|d| d.0).collect::<Vec<_>>(), [1, 1]);
}

#[test]
fn items_take_components() {
    let (mut s, p) = with_player();
    ok(&mut s, r#"give @p diamond_sword[enchantments={sharpness:5},damage=3,repair_cost=0,!lore]"#);
    let st = s.player_inventory(p)[0].clone().unwrap();
    let have = from_snbt(st.components.as_deref().unwrap()).unwrap();
    assert_eq!(path(&have, &["minecraft:enchantments", "minecraft:sharpness"]), Some(&Nbt::Int(5)));
    // What is the item's own is not kept, and what is taken off is.
    assert_eq!(path(&have, &["minecraft:repair_cost"]), None);
    assert!(path(&have, &["!minecraft:lore"]).is_some());
    assert_eq!(told(&s), 0);

    ok(&mut s, "clear @p");
    ok(&mut s, "give @p diamond_sword[damage=0]");
    assert_eq!(s.player_inventory(p)[0].clone().unwrap().components, None);

    // A stack is as high as its component says.
    ok(&mut s, "clear @p");
    ok(&mut s, "give @p stone[max_stack_size=16] 20");
    assert_eq!((slot(&s, p, 0), slot(&s, p, 1)), (has("stone", 16), has("stone", 4)));

    // A value that is not checked is told.
    ok(&mut s, "give @p barrel[container=[{slot:0,item:{id:stone,count:64}}]]");
    assert_eq!(told(&s), 0);
    ok(&mut s, "give @p barrel[container=[{slot:0,item:{id:stone,count:65}}]]");
    assert_eq!(told(&s), 1);
    ok(&mut s, "give @p stone[lore=['a']]");
    assert_eq!(told(&s), 2);

    let overstacked = "arguments.item.overstacked: minecraft:diamond_sword 1";
    assert_eq!(run(&mut s, "item replace entity @p weapon with diamond_sword 2"), failed(overstacked));
    let both = "arguments.item.malformed: Item cannot be both damageable and stackable";
    assert_eq!(run(&mut s, "give @p diamond_sword[max_stack_size=2]"), failed(both));
    let worn = |n: i32, most: i32| {
        let why = format!("Item stack damage {n} was equal to or greater than maximum: {most}");
        failed(&format!("arguments.item.malformed: {why}"))
    };
    assert_eq!(run(&mut s, "give @p diamond_sword[damage=1561]"), worn(1561, 1561));
    assert_eq!(run(&mut s, "give @p diamond_sword[max_damage=5,damage=9]"), worn(5, 5));
    ok(&mut s, "give @p diamond_sword[damage=1560]");
    ok(&mut s, "give @p diamond_sword[damage=1561,unbreakable={}]");
    for (item, message) in [
        ("nothing", "argument.item.id.invalid: minecraft:nothing"),
        ("stone[nothing=1]", "arguments.item.component.unknown: minecraft:nothing"),
        ("stone[map_post_processing=1]", "arguments.item.component.unknown: minecraft:map_post_processing"),
        ("stone[damage=1,!damage]", "arguments.item.component.repeated: minecraft:damage"),
        ("stone[max_stack_size=100]", "arguments.item.component.malformed: minecraft:max_stack_size"),
        ("stone[enchantments={nothing:1}]", "arguments.item.component.malformed: minecraft:enchantments"),
        ("stone[damage=1,", "arguments.item.component.expected"),
    ] {
        assert_eq!(syntax(&mut s, &format!("give @p {item}")), message, "{item}");
    }
}

#[test]
fn clear_takes_matching_items_up_to_a_count() {
    let (mut s, p) = with_player();
    ok(&mut s, "item replace entity @p hotbar.0 with stone 10");
    ok(&mut s, "item replace entity @p hotbar.1 with oak_log 5");
    ok(&mut s, "item replace entity @p armor.head with stone 4");
    ok(&mut s, "item replace entity @p player.crafting.2 with stone 3");
    ok(&mut s, "item replace entity @p player.cursor with stone 2");
    // Nothing is taken when only counting.
    assert_eq!(result(&mut s, "clear @p stone 0"), 19);
    assert_eq!(result(&mut s, "clear @p stone 12"), 12);
    assert_eq!((slot(&s, p, 0), slot(&s, p, 39)), (None, has("stone", 2)));
    assert_eq!(result(&mut s, "clear @p #logs"), 5);
    assert_eq!(result(&mut s, "clear @p"), 7);
    assert_eq!(s.player_carried(p), None);
    assert_eq!(run(&mut s, "clear @p"), failed("clear.failed.single"));
    assert_eq!(run(&mut s, "clear"), failed("permissions.requires.player"));
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    assert_eq!(run(&mut s, "clear @a stone 0"), failed("clear.failed.multiple"));
}

#[test]
fn item_predicates_test_components() {
    let (mut s, _) = with_player();
    ok(&mut s, r#"give @p iron_sword[damage=50,custom_data={a:1,b:2},enchantments={sharpness:3}]"#);
    ok(&mut s, "give @p stone 7");
    for (predicate, count) in [
        ("*", 8),
        ("stone", 7),
        ("#swords", 1),
        ("*[damage]", 1),
        ("*[!damage]", 7),
        ("*[damage=50]", 1),
        ("*[damage=49]", 0),
        ("*[damage~{damage:{min:40}}]", 1),
        ("*[damage~{durability:{min:201}}]", 0),
        ("*[custom_data~{a:1}]", 1),
        ("*[custom_data={a:1}]", 0),
        ("*[enchantments={'sharpness':3}]", 1),
        ("*[enchantments~[{enchantments:'sharpness',levels:{min:4}}]]", 0),
        ("*[count=7]", 7),
        ("*[count~{max:6}]", 1),
        ("* [ damage = 50 | count = 7 ]", 8),
        ("*[damage=50,count=7]", 0),
        ("stone[]", 7),
    ] {
        let found = run(&mut s, &format!("clear @p {predicate} 0"));
        if count == 0 {
            assert_eq!(found, failed("clear.failed.single"), "{predicate}");
        } else {
            assert_eq!(found, None, "{predicate}");
            assert_eq!(result(&mut s, &format!("clear @p {predicate} 0")), count, "{predicate}");
        }
    }
    for (predicate, message) in [
        ("#nothing", "arguments.item.tag.unknown: minecraft:nothing"),
        ("stone[nothing]", "arguments.item.component.unknown: minecraft:nothing"),
        ("stone[nothing~{}]", "arguments.item.predicate.unknown: minecraft:nothing"),
        ("stone[damage~5]", "arguments.item.predicate.malformed: minecraft:damage"),
        ("stone[count='a']", "arguments.item.component.malformed: minecraft:count"),
        ("stone[damage=5", "argument.literal.incorrect: ]"),
    ] {
        assert_eq!(syntax(&mut s, &format!("clear @p {predicate}")), message, "{predicate}");
    }
}

#[test]
fn item_replace_fill_and_override_spread_items_over_slots() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "barrel");
    put(&mut s, (3, 1, 0), "dropper");
    let held = |s: &mut Sim, x: i32, item: &str| match run(s, &format!("execute if items block {x} 1 0 container.* {item}")) {
        None => result(s, &format!("execute if items block {x} 1 0 container.* {item}")),
        Some(e) => {
            assert_eq!(Some(e), failed("commands.execute.conditional.fail"));
            0
        }
    };
    assert_eq!(result(&mut s, "item replace block 2 1 0 container.* with stone 3"), 1);
    assert_eq!(held(&mut s, 2, "stone"), 3);
    assert_eq!(result(&mut s, "item fill block 2 1 0 container.* with stone 2"), 27);
    assert_eq!(held(&mut s, 2, "stone"), 54);
    assert_eq!(result(&mut s, "item override block 2 1 0 container.* with dirt"), 27);
    assert_eq!((held(&mut s, 2, "stone"), held(&mut s, 2, "dirt")), (0, 1));

    // Copies go from the source in its order, empty slots too, and what does not fit is left.
    ok(&mut s, "item replace block 2 1 0 container.2 with gravel 5");
    assert_eq!(result(&mut s, "item replace block 3 1 0 container.* from block 2 1 0 container.*"), 9);
    assert_eq!((held(&mut s, 3, "dirt"), held(&mut s, 3, "gravel")), (1, 5));
    assert_eq!(result(&mut s, "data get block 3 1 0 Items[1].Slot"), 2);
    let set = "item replace block 3 1 0 container.0 from block 2 1 0 container.2 {type:set_count,count:9}";
    ok(&mut s, set);
    assert_eq!(held(&mut s, 3, "gravel"), 14);
    // The items of a source come round again.
    ok(&mut s, "summon zombie 8 1 5 {NoAI:1b}");
    ok(&mut s, "item replace entity @e[type=zombie] weapon with stick");
    put(&mut s, (4, 1, 0), "dropper");
    assert_eq!(result(&mut s, "item fill block 4 1 0 container.* from entity @e[type=zombie] weapon.*"), 9);
    assert_eq!(held(&mut s, 4, "stick"), 5);

    // A modifier runs on empty slots too, which stay empty, and a stack stays within its height.
    assert_eq!(result(&mut s, "item modify block 3 1 0 container.* {type:set_count,count:90}"), 9);
    assert_eq!(held(&mut s, 3, "gravel"), 128);
    assert_eq!(result(&mut s, "item modify block 3 1 0 container.3 {type:set_count,count:1}"), 1);
    assert_eq!(result(&mut s, "data get block 3 1 0 Items"), 2);

    let none = failed("commands.item.target.no_such_slot: container.30");
    assert_eq!(run(&mut s, "item replace block 2 1 0 container.30 with stone"), none);
    let none = failed("commands.item.target.no_such_slot: container.9");
    assert_eq!(run(&mut s, "item modify block 3 1 0 container.9 {type:set_count,count:1}"), none);
    let none = failed("commands.item.source.no_such_slot: container.30");
    assert_eq!(run(&mut s, "item replace block 2 1 0 container.0 from block 2 1 0 container.30"), none);
    assert_eq!(run(&mut s, "item fill block 2 1 0 container.0 from block 2 1 0 container.30"), none);
    // `requireNonEmptySlotSource` is false for `override`, which empties its slots then.
    assert_eq!(result(&mut s, "item override block 3 1 0 container.* from block 2 1 0 container.30"), 9);
    assert_eq!(result(&mut s, "data get block 3 1 0 Items"), 0);
    let none = failed("commands.item.target.not_a_container: 0 0 0");
    assert_eq!(run(&mut s, "item replace block 0 0 0 container.0 with stone"), none);
    let none = failed("commands.item.source.not_a_container: 0 0 0");
    assert_eq!(run(&mut s, "execute if items block 0 0 0 container.0 stone"), none);

    // What is no range and no value is told.
    let command = "item replace block 2 1 0 container.99 with stone";
    assert_eq!(run(&mut s, command).map(|e| e.0), Some(ErrorKind::Unsupported));
    assert!(s.notes().iter().any(|n| n.what.contains("container.99")));
}

/// A chest of two is its own half only, and each change tells the comparator.
#[test]
fn a_half_of_a_double_chest_has_its_own_slots() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "chest[facing=north,type=left]");
    put(&mut s, (3, 1, 0), "chest[facing=north,type=right]");
    put(&mut s, (2, 0, 1), "stone");
    put(&mut s, (2, 1, 1), "comparator[facing=north]");
    assert_eq!(result(&mut s, "execute if slots block 2 1 0 container.*"), 27);
    ok(&mut s, "item fill block 2 1 0 container.* with stone 64");
    assert_eq!(run(&mut s, "execute if items block 3 1 0 container.* stone"), failed("commands.execute.conditional.fail"));
    s.run(4);
    assert!(state(&s, (2, 1, 1)).contains("powered=true"));
}

#[test]
fn entities_take_items_where_they_belong() {
    let (mut s, p) = with_player();
    ok(&mut s, "summon zombie 5 1 5 {NoAI:1b}");
    ok(&mut s, "summon donkey 7 1 5 {NoAI:1b,Tame:1b}");
    ok(&mut s, "summon chest_minecart 9 1 5");
    let slots = |s: &mut Sim, who: &str, range: &str| {
        result(s, &format!("execute if slots entity @e[type={who},limit=1] {range}"))
    };
    // Armour goes only where it is worn, but anything goes on the head and in the hands.
    let refused = failed("commands.item.target.failed.known_item");
    assert_eq!(run(&mut s, "item replace entity @e[type=zombie] armor.chest with stone"), refused);
    assert_eq!(run(&mut s, "item replace entity @e[type=zombie] armor.chest with iron_boots"), refused);
    ok(&mut s, "item replace entity @e[type=zombie] armor.chest with iron_chestplate");
    ok(&mut s, "item replace entity @e[type=zombie] armor.head with stone");
    ok(&mut s, "item replace entity @e[type=zombie] weapon.* with stick");
    assert_eq!(result(&mut s, "execute if items entity @e[type=zombie] weapon.* stick"), 1);
    assert_eq!(result(&mut s, "execute if items entity @e[type=zombie] armor.* *"), 2);

    // A chest makes room on a donkey, and nothing else goes there.
    assert_eq!(run(&mut s, "execute if slots entity @e[type=donkey] horse.*"), failed("commands.execute.conditional.fail"));
    assert_eq!(run(&mut s, "item replace entity @e[type=donkey] horse.chest with stone"), refused);
    ok(&mut s, "item replace entity @e[type=donkey] horse.chest with chest");
    assert_eq!(slots(&mut s, "donkey", "horse.*"), 15);
    ok(&mut s, "item replace entity @e[type=donkey] horse.4 with stone 9");
    assert_eq!(result(&mut s, "execute if items entity @e[type=donkey] horse.* stone"), 9);

    assert_eq!(slots(&mut s, "chest_minecart", "container.*"), 27);
    assert_eq!(result(&mut s, "item fill entity @e[type=chest_minecart] container.* with stone"), 27);
    assert_eq!(slots(&mut s, "player", "enderchest.*"), 27);
    // An entity without the slot is passed over, and the items start again for each.
    ok(&mut s, "item replace entity @e hotbar.0 with bread 2");
    assert_eq!(slot(&s, p, 0), has("bread", 2));
    ok(&mut s, "item replace entity @p player.crafting.0 with oak_log");
    assert_eq!(result(&mut s, "execute if items entity @p player.crafting.* *"), 1);

    ok(&mut s, "summon wandering_trader 11 1 5 {NoAI:1b}");
    let command = "item replace entity @e[type=wandering_trader] mob.inventory.0 with stone";
    assert_eq!(run(&mut s, command).map(|e| e.0), Some(ErrorKind::Unsupported));
    assert_eq!(s.player_menu_slots(p)[0].as_ref().unwrap().item, "minecraft:oak_planks");
    let command = "item replace entity @p hotbar.0 with stone 100";
    assert_eq!(syntax(&mut s, command), "argument.integer.big: 99 100");
}

/// Looking into a container rolls its loot first.
#[test]
fn containers_roll_their_loot_before_they_are_read() {
    let mut s = sim();
    let table = r#"{LootTable:"minecraft:chests/simple_dungeon"}"#;
    ok(&mut s, &format!("setblock 2 1 0 barrel{table}"));
    ok(&mut s, &format!("summon chest_minecart 5 1 0 {table}"));
    assert_eq!(run(&mut s, "execute if items block 2 1 0 container.* *"), None);
    assert_eq!(run(&mut s, "execute if items entity @e[type=chest_minecart] container.* *"), None);
}

#[test]
fn item_frames_and_displays_have_one_slot() {
    let mut s = sim();
    put(&mut s, (3, 1, 0), "stone");
    ok(&mut s, "summon item_frame 3 2 0 {Facing:1b}");
    ok(&mut s, "summon item_display 6 1 0");
    for who in ["item_frame", "item_display"] {
        let slot = format!("entity @e[type={who}] contents");
        assert_eq!(result(&mut s, &format!("execute if slots {slot}")), 1, "{who}");
        ok(&mut s, &format!("item replace {slot} with stone"));
        assert_eq!(result(&mut s, &format!("execute if items {slot} stone")), 1, "{who}");
        assert_eq!(run(&mut s, &format!("execute if slots entity @e[type={who}] container.1")), failed("commands.execute.conditional.fail"));
    }
}

/// `ItemStackTemplate.create`: what an item holds is made anew when it is taken out, and nothing
/// is made of a tool that has worn out.
#[test]
fn a_worn_out_tool_is_lost_from_a_placed_box() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "dispenser[facing=east]");
    let held = |slot: i32, damage: i32| format!("{{slot:{slot},item:{{id:iron_axe,components:{{damage:{damage}}}}}}}");
    let holds = format!("container:[{},{}]", held(0, 250), held(1, 249));
    ok(&mut s, &format!("data merge block 2 1 0 {{Items:[{{Slot:0b,id:shulker_box,components:{{{holds}}}}}]}}"));
    put(&mut s, (2, 2, 0), "redstone_block");
    ok(&mut s, "setblock 2 1 1 redstone_block");
    s.run(6);
    assert_eq!(state(&s, (3, 1, 0)), "shulker_box[facing=east]");
    assert_eq!(result(&mut s, "data get block 3 1 0 Items"), 1);
    assert_eq!(result(&mut s, "data get block 3 1 0 Items[0].Slot"), 1);
}
