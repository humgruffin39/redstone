use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

fn with_player() -> (Sim, u64) {
    let mut s = sim();
    let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    (s, p)
}

fn slot(s: &Sim, p: u64, n: usize) -> Option<(String, u32)> {
    s.player_inventory(p)[n].as_ref().map(|st| (st.item.trim_start_matches("minecraft:").to_string(), st.count))
}

fn has(item: &str, count: u32) -> Option<(String, u32)> {
    Some((item.to_string(), count))
}

/// The count, age and pickup delay of each item on the ground, and whether it has an owner.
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
    // `/give` shows a fake item, which cannot be picked up, for each stack.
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

/// `ItemEntity.playerTouch`.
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

    // Items with different owners do not merge.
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
    // A component equal to the item's default is not stored, but a removed one is.
    assert_eq!(path(&have, &["minecraft:repair_cost"]), None);
    assert!(path(&have, &["!minecraft:lore"]).is_some());
    assert_eq!(told(&s), 0);

    ok(&mut s, "clear @p");
    ok(&mut s, "give @p diamond_sword[damage=0]");
    assert_eq!(s.player_inventory(p)[0].clone().unwrap().components, None);

    ok(&mut s, "clear @p");
    ok(&mut s, "give @p stone[max_stack_size=16] 20");
    assert_eq!((slot(&s, p, 0), slot(&s, p, 1)), (has("stone", 16), has("stone", 4)));

    // A component value that the simulator does not check is noted.
    ok(&mut s, "give @p barrel[container=[{slot:0,item:{id:stone,count:64}}]]");
    assert_eq!(told(&s), 0);
    ok(&mut s, "give @p stone[lore=['a']]");
    assert_eq!(told(&s), 1);
    // `ItemStackTemplate.CODEC` omits a count of 1, also in nested stacks.
    let inner = r#"{slot:0,item:{id:stone,count:1}},{slot:1,item:{id:barrel,components:{container:[{slot:2,item:{id:dirt,count:65}}]}}}"#;
    ok(&mut s, "clear @p");
    ok(&mut s, &format!("give @p barrel[container=[{inner}]]"));
    let st = s.player_inventory(p)[0].clone().unwrap();
    let want = r#"{"minecraft:container":[{slot:0,item:{id:"minecraft:stone"}},{slot:1,item:{id:"minecraft:barrel",
        components:{"minecraft:container":[{slot:2,item:{id:"minecraft:dirt",count:65}}]}}}]}"#;
    assert_eq!(from_snbt(st.components.as_deref().unwrap()).unwrap(), from_snbt(want).unwrap());

    // `ItemStack.validateContainedItemSizes`.
    let many = "arguments.item.malformed: Item stack with count of 65 was larger than maximum: 64";
    assert_eq!(run(&mut s, "give @p barrel[container=[{slot:0,item:{id:stone,count:65}}]]"), failed(many));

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
    let eggs = "give @p shulker_box[container=[{slot:0,item:{id:egg,count:17}}]]";
    let many = "arguments.item.malformed: Item stack with count of 17 was larger than maximum: 16";
    assert_eq!(run(&mut s, eggs), failed(many));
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
    // A maximum of 0 only counts.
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
    let held =
        |s: &mut Sim, x: i32, item: &str| match run(s, &format!("execute if items block {x} 1 0 container.* {item}")) {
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

    // Copying keeps the order of the source, includes empty slots, and drops what does not fit.
    ok(&mut s, "item replace block 2 1 0 container.2 with gravel 5");
    assert_eq!(result(&mut s, "item replace block 3 1 0 container.* from block 2 1 0 container.*"), 9);
    assert_eq!((held(&mut s, 3, "dirt"), held(&mut s, 3, "gravel")), (1, 5));
    assert_eq!(result(&mut s, "data get block 3 1 0 Items[1].Slot"), 2);
    let set = "item replace block 3 1 0 container.0 from block 2 1 0 container.2 {type:set_count,count:9}";
    ok(&mut s, set);
    assert_eq!(held(&mut s, 3, "gravel"), 14);
    // The source items repeat until the target is full.
    ok(&mut s, "summon zombie 8 1 5 {NoAI:1b}");
    ok(&mut s, "item replace entity @e[type=zombie] weapon with stick");
    put(&mut s, (4, 1, 0), "dropper");
    assert_eq!(result(&mut s, "item fill block 4 1 0 container.* from entity @e[type=zombie] weapon.*"), 9);
    assert_eq!(held(&mut s, 4, "stick"), 5);

    // A modifier also runs on empty slots, which stay empty, and the count is capped at the stack
    // size.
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
    // `requireNonEmptySlotSource` is false for `override`, which then empties its slots.
    assert_eq!(result(&mut s, "item override block 3 1 0 container.* from block 2 1 0 container.30"), 9);
    assert_eq!(result(&mut s, "data get block 3 1 0 Items"), 0);
    let none = failed("commands.item.target.not_a_container: 0 0 0");
    assert_eq!(run(&mut s, "item replace block 0 0 0 container.0 with stone"), none);
    let none = failed("commands.item.source.not_a_container: 0 0 0");
    assert_eq!(run(&mut s, "execute if items block 0 0 0 container.0 stone"), none);

    // Text that is not a slot range is read as a slot source id, and the game has none.
    let unknown = "argument.resource_or_id.no_such_element: minecraft:container.99 slot_source";
    assert_eq!(syntax(&mut s, "item replace block 2 1 0 container.99 with stone"), unknown);
}

/// `SlotCollection.Limited` also counts slots that an outer filter rejects, and a filter tests each
/// slot when it reaches it.
#[test]
fn slot_sources_are_written_out() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "dropper");
    let stones = |s: &mut Sim| result(s, "execute if items block 2 1 0 container.* *");
    let fill = |s: &mut Sim| {
        ok(s, "item override block 2 1 0 container.* with air");
        ok(s, "item replace block 2 1 0 container.1 with dirt 4");
        ok(s, "item replace block 2 1 0 container.2 with stone 2");
        ok(s, "item replace block 2 1 0 container.3 with dirt 5");
    };
    let all = r#"{type:"slot_range",slots:"container.*"}"#;
    let dirt = |inner: &str| format!(r#"{{type:"filtered",item_filter:{{items:"dirt"}},slot_source:{inner}}}"#);
    let limit = |n: i32, inner: &str| format!(r#"{{type:"limit_slots",limit:{n},slot_source:{inner}}}"#);
    let slots = |s: &mut Sim, of: &str| result(s, &format!("execute if slots block 2 1 0 {of}"));
    fill(&mut s);
    assert_eq!(slots(&mut s, all), 9);
    assert_eq!(slots(&mut s, &dirt(all)), 2);
    assert_eq!(slots(&mut s, &dirt(&limit(3, all))), 1);
    assert_eq!(slots(&mut s, &limit(1, &dirt(all))), 1);
    assert_eq!(slots(&mut s, &format!("[{all},{}]", dirt(all))), 11);

    assert_eq!(result(&mut s, &format!("item fill block 2 1 0 {} with gold_ingot", dirt(all))), 2);
    assert_eq!(result(&mut s, "execute if items block 2 1 0 container.* gold_ingot"), 2);
    fill(&mut s);
    assert_eq!(result(&mut s, &format!("item fill block 2 1 0 {} with gold_ingot", dirt(&limit(3, all)))), 1);
    assert_eq!(result(&mut s, "execute if items block 2 1 0 container.1 gold_ingot"), 1);
    // The second visit to a slot sees what the first one put there.
    fill(&mut s);
    let twice = format!("[{0},{0}]", dirt(r#"{type:"slot_range",slots:"container.1"}"#));
    assert_eq!(result(&mut s, &format!("item fill block 2 1 0 {twice} with gold_ingot")), 1);

    fill(&mut s);
    let count = "{type:set_count,count:7}";
    assert_eq!(result(&mut s, &format!("item modify block 2 1 0 {} {count}", dirt(all))), 2);
    assert_eq!(stones(&mut s), 16);
    put(&mut s, (3, 1, 0), "dropper");
    assert_eq!(result(&mut s, &format!("item replace block 3 1 0 container.* from block 2 1 0 {}", dirt(all))), 2);
    assert_eq!(result(&mut s, "execute if items block 3 1 0 container.0 dirt"), 7);

    let none = r#"{type:"empty"}"#;
    let unnamed = |of: &str| failed(&format!("commands.item.{of}.no_such_slot.unnamed"));
    assert_eq!(run(&mut s, &format!("item replace block 2 1 0 {none} with stone")), unnamed("target"));
    assert_eq!(run(&mut s, &format!("item modify block 2 1 0 {none} {count}")), unnamed("target"));
    assert_eq!(run(&mut s, &format!("item fill block 2 1 0 container.0 from block 3 1 0 {none}")), unnamed("source"));
    // `COMMAND_SLOT_SOURCE` has a container but no block entity.
    let lacks = r#"item replace block 2 1 0 {type:"slot_range",source:"block_entity",slots:"container.0"} with stone"#;
    assert_eq!(syntax(&mut s, lacks), "argument.resource.validation_failed");
}

/// `ContentsSlotSource`, whose component grows as needed (`GrowableMutableContainer`).
#[test]
fn slot_sources_reach_into_items() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "dropper");
    let within = |slot: i32, key: &str| {
        format!(r#"{{type:"contents",component:"{key}",slot_source:{{type:"slot_range",slots:"container.{slot}"}}}}"#)
    };
    ok(&mut s, "item replace block 2 1 0 container.0 with shulker_box[container=[{slot:1,item:{id:stone,count:3}}]]");
    ok(&mut s, "item replace block 2 1 0 container.1 with bundle");
    let boxed = within(0, "container");
    assert_eq!(result(&mut s, &format!("execute if slots block 2 1 0 {boxed}")), 2);
    assert_eq!(result(&mut s, &format!("execute if items block 2 1 0 {boxed} stone")), 3);
    // The three slots are the empty one, the stone's and a new one. The filter does not see a new
    // slot.
    put(&mut s, (3, 1, 0), "dropper");
    for k in 0..3 {
        ok(&mut s, &format!("item replace block 3 1 0 container.{k} with dirt {}", k + 1));
    }
    let three = r#"{type:"limit_slots",limit:3,slot_source:{type:"slot_range",slots:"container.*"}}"#;
    assert_eq!(result(&mut s, &format!("item replace block 2 1 0 {boxed} from block 3 1 0 {three}")), 3);
    let held = "data get block 2 1 0 Items[0].components.minecraft:container";
    assert_eq!(result(&mut s, &held.replace("minecraft:container", "'minecraft:container'")), 3);
    assert_eq!(result(&mut s, &format!("execute if items block 2 1 0 {boxed} dirt")), 6);
    assert_eq!(result(&mut s, &format!("item modify block 2 1 0 {boxed} {{type:set_count,count:9}}")), 3);
    assert_eq!(result(&mut s, &format!("execute if items block 2 1 0 {boxed} dirt")), 27);
    // `ItemStackTemplate.create` gives nothing for a worn-out tool or an oversized stack.
    let axe = "{slot:0,item:{id:iron_axe,components:{damage:250}}},{slot:1,item:{id:iron_axe,components:{damage:249}}}";
    let eggs = "{slot:2,item:{id:egg,count:17}}";
    let both = "{slot:3,item:{id:stone,components:{max_damage:5}}}";
    let boxed_eggs = format!("{{slot:4,item:{{id:shulker_box,components:{{container:[{eggs}]}}}}}}");
    let holds = format!("components:{{container:[{axe},{eggs},{both},{boxed_eggs}]}}");
    ok(&mut s, &format!("data merge block 3 1 0 {{Items:[{{Slot:0b,id:shulker_box,{holds}}}]}}"));
    assert_eq!(result(&mut s, &format!("execute if slots block 3 1 0 {boxed}")), 5);
    assert_eq!(result(&mut s, &format!("execute if items block 3 1 0 {boxed} *")), 1);
    // `fill` stops at 256 slots, and `override` pads with empty stacks.
    assert_eq!(result(&mut s, &format!("item fill block 2 1 0 {boxed} with stone")), 256);
    assert_eq!(result(&mut s, &format!("item override block 2 1 0 {boxed} with dirt")), 256);
    assert_eq!(result(&mut s, &format!("execute if slots block 2 1 0 {boxed}")), 1);

    // A bundle takes stacks while they fit, and merges equal ones.
    let bundled = within(1, "bundle_contents");
    assert_eq!(result(&mut s, &format!("item fill block 2 1 0 {bundled} with stone 20")), 3);
    assert_eq!(result(&mut s, &format!("execute if slots block 2 1 0 {bundled}")), 1);
    assert_eq!(result(&mut s, &format!("execute if items block 2 1 0 {bundled} stone")), 60);

    // `THIS_ENTITY` is the command source, not the owner of the container.
    ok(&mut s, "summon zombie 8 1 5 {NoAI:1b}");
    ok(&mut s, "item replace entity @e[type=zombie] weapon with stick 5");
    let mine = r#"{type:"slot_range",source:"this",slots:"weapon"}"#;
    let from = format!("execute as @e[type=zombie] run item replace block 3 1 0 container.8 from block 2 1 0 {mine}");
    ok(&mut s, &from);
    assert_eq!(result(&mut s, "execute if items block 3 1 0 container.8 stick"), 5);
}

#[test]
fn a_half_of_a_double_chest_has_its_own_slots() {
    let mut s = sim();
    put(&mut s, (2, 1, 0), "chest[facing=north,type=left]");
    put(&mut s, (3, 1, 0), "chest[facing=north,type=right]");
    put(&mut s, (2, 0, 1), "stone");
    put(&mut s, (2, 1, 1), "comparator[facing=north]");
    assert_eq!(result(&mut s, "execute if slots block 2 1 0 container.*"), 27);
    ok(&mut s, "item fill block 2 1 0 container.* with stone 64");
    assert_eq!(
        run(&mut s, "execute if items block 3 1 0 container.* stone"),
        failed("commands.execute.conditional.fail")
    );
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
    // Armour slots take only armour that fits, but the head and the hands take anything.
    let refused = failed("commands.item.target.failed.known_item");
    assert_eq!(run(&mut s, "item replace entity @e[type=zombie] armor.chest with stone"), refused);
    assert_eq!(run(&mut s, "item replace entity @e[type=zombie] armor.chest with iron_boots"), refused);
    ok(&mut s, "item replace entity @e[type=zombie] armor.chest with iron_chestplate");
    ok(&mut s, "item replace entity @e[type=zombie] armor.head with stone");
    ok(&mut s, "item replace entity @e[type=zombie] weapon.* with stick");
    assert_eq!(result(&mut s, "execute if items entity @e[type=zombie] weapon.* stick"), 1);
    assert_eq!(result(&mut s, "execute if items entity @e[type=zombie] armor.* *"), 2);

    // The chest slot of a donkey takes only a chest, which adds the other slots.
    assert_eq!(
        run(&mut s, "execute if slots entity @e[type=donkey] horse.*"),
        failed("commands.execute.conditional.fail")
    );
    assert_eq!(run(&mut s, "item replace entity @e[type=donkey] horse.chest with stone"), refused);
    ok(&mut s, "item replace entity @e[type=donkey] horse.chest with chest");
    assert_eq!(slots(&mut s, "donkey", "horse.*"), 15);
    ok(&mut s, "item replace entity @e[type=donkey] horse.4 with stone 9");
    assert_eq!(result(&mut s, "execute if items entity @e[type=donkey] horse.* stone"), 9);

    assert_eq!(slots(&mut s, "chest_minecart", "container.*"), 27);
    assert_eq!(result(&mut s, "item fill entity @e[type=chest_minecart] container.* with stone"), 27);
    assert_eq!(slots(&mut s, "player", "enderchest.*"), 27);
    // Entities without the slot are skipped, and the items start again for each entity.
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
        assert_eq!(
            run(&mut s, &format!("execute if slots entity @e[type={who}] container.1")),
            failed("commands.execute.conditional.fail")
        );
    }
}

/// `ItemStackTemplate.create` gives nothing for a worn-out tool.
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
