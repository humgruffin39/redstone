//! `/loot`, `execute if predicate`, the selector option `predicate` and modifiers by id.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// A table that gives these stacks, one pool each.
fn table(items: &[(&str, u32)]) -> String {
    let pools = items.iter().map(|(id, count)| {
        let count = format!(r#"{{type:"set_count",count:{count}}}"#);
        format!(r#"{{rolls:1,entries:[{{type:"item",name:"{id}",modifier:{count}}}]}}"#)
    });
    format!("{{pools:[{}]}}", pools.collect::<Vec<_>>().join(","))
}

/// The items of the container at (3, 1, 3), by slot.
fn slots(s: &mut Sim) -> Vec<(i32, String, i32)> {
    run(s, "data modify storage t:t Items set value []");
    run(s, "data modify storage t:t Items set from block 3 1 3 Items");
    let items = s.command_storage("t:t").and_then(|t| path(t, &["Items"])).cloned();
    let Some(Nbt::List(items)) = items else { panic!("{items:?}") };
    let of = |item: &Nbt| {
        let Some(Nbt::Byte(slot)) = path(item, &["Slot"]) else { panic!("{item:?}") };
        let Some(Nbt::String(id)) = path(item, &["id"]) else { panic!("{item:?}") };
        let Some(Nbt::Int(count)) = path(item, &["count"]) else { panic!("{item:?}") };
        (*slot as i32, id.trim_start_matches("minecraft:").to_string(), *count)
    };
    items.iter().map(of).collect()
}

fn row(slot: i32, id: &str, count: i32) -> (i32, String, i32) {
    (slot, id.to_string(), count)
}

#[test]
fn loot_goes_into_containers() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "chest");
    let two = table(&[("stone", 40), ("dirt", 5)]);
    let loot = format!("loot insert 3 1 3 loot {two}");
    assert_eq!(result(&mut s, &loot), 2);
    // Like stacks join and the rest goes on to the next free slot.
    assert_eq!(result(&mut s, &loot), 2);
    assert_eq!(slots(&mut s), [row(0, "stone", 64), row(1, "dirt", 10), row(2, "stone", 16)]);
    ok(&mut s, "data remove block 3 1 3 Items");
    assert_eq!(result(&mut s, &format!("loot replace block 3 1 3 container.4 loot {two}")), 2);
    assert_eq!(slots(&mut s), [row(4, "stone", 40), row(5, "dirt", 5)]);
    // Slots past the drops are emptied and count too.
    ok(&mut s, "item replace block 3 1 3 container.7 with diamond");
    assert_eq!(result(&mut s, &format!("loot replace block 3 1 3 container.5 4 loot {two}")), 4);
    assert_eq!(slots(&mut s), [row(4, "stone", 40), row(5, "stone", 40), row(6, "dirt", 5)]);
    assert_eq!(result(&mut s, &format!("loot replace block 3 1 3 container.0 0 loot {two}")), 0);
    let none = failed("commands.item.target.not_a_container: 9 1 9");
    assert_eq!(run(&mut s, &format!("loot insert 9 1 9 loot {two}")), none);
    let far = failed("commands.item.target.no_such_slot: 27");
    assert_eq!(run(&mut s, &format!("loot replace block 3 1 3 container.27 loot {two}")), far);
    // A furnace takes nothing into its output, and only fuel as fuel.
    put(&mut s, (3, 1, 3), "furnace");
    assert_eq!(result(&mut s, &format!("loot insert 3 1 3 loot {}", table(&[("stone", 1), ("dirt", 1), ("coal", 1)]))), 2);
    assert_eq!(slots(&mut s), [row(0, "stone", 1), row(1, "coal", 1)]);
    ok(&mut s, "data remove block 3 1 3 Items");
    let iron = table(&[("iron_ingot", 1)]);
    assert_eq!(result(&mut s, &format!("loot replace block 3 1 3 container.1 loot {iron}")), 0);
    assert_eq!(slots(&mut s), []);
    // A shulker box may hold another when a command puts it in.
    put(&mut s, (3, 1, 3), "shulker_box");
    assert_eq!(result(&mut s, &format!("loot insert 3 1 3 loot {}", table(&[("shulker_box", 1)]))), 1);
}

#[test]
fn loot_goes_to_entities_and_the_world() {
    let mut s = sim();
    let two = table(&[("stone", 40), ("dirt", 5)]);
    assert_eq!(result(&mut s, &format!("loot spawn 5 2 5 loot {two}")), 2);
    assert_eq!(count(&mut s, "@e[type=item,x=5.5,y=2,z=5.5,distance=..0.1]"), 2);
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    s.add_player([5.5, 1.0, 9.5], &PlayerOptions::default());
    assert_eq!(result(&mut s, &format!("loot give @a loot {two}")), 4);
    ok(&mut s, "execute if items entity @a[limit=1] container.* stone[count=40]");
    ok(&mut s, "summon zombie 9 1 5 {NoAI:1b}");
    let zombie = "@e[type=zombie,limit=1]";
    assert_eq!(result(&mut s, &format!("loot replace entity {zombie} weapon.mainhand loot {two}")), 2);
    ok(&mut s, &format!("execute if items entity {zombie} weapon.offhand dirt[count=5]"));
    assert!(syntax(&mut s, &format!("loot replace entity {zombie} weapon.* loot {two}")).starts_with("slot.only_single_allowed"));
    assert_eq!(syntax(&mut s, "loot spawn 5 2 5 loot a:b"), "argument.resource_or_id.no_such_element: a:b loot_table");
}

#[test]
fn loot_comes_from_blocks_kills_and_fishing() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "chest");
    put(&mut s, (5, 1, 5), "stone");
    let kind = |s: &mut Sim, source: &str| {
        ok(s, "data remove block 3 1 3 Items");
        (result(s, &format!("loot insert 3 1 3 {source}")), slots(s).into_iter().map(|r| r.1).collect::<Vec<_>>())
    };
    // Bare hands get nothing of `stone`; that is a success of 0.
    assert_eq!(kind(&mut s, "mine 5 1 5").0, 1);
    assert_eq!(kind(&mut s, "mine 5 1 5 diamond_pickaxe").1, ["cobblestone"]);
    let silk = "diamond_pickaxe[enchantments={silk_touch:1}]";
    assert_eq!(kind(&mut s, &format!("mine 5 1 5 {silk}")).1, ["stone"]);
    assert_eq!(state(&s, (5, 1, 5)), "stone");
    ok(&mut s, &format!("summon zombie 9 1 5 {{NoAI:1b,Tags:[z],equipment:{{mainhand:{{id:\"diamond_pickaxe\",count:1,components:{{enchantments:{{silk_touch:1}}}}}}}}}}"));
    ok(&mut s, "data remove block 3 1 3 Items");
    ok(&mut s, "execute as @e[tag=z] run loot insert 3 1 3 mine 5 1 5 mainhand");
    assert_eq!(slots(&mut s), [row(0, "stone", 1)]);
    let entity = failed("permissions.requires.entity");
    assert_eq!(run(&mut s, "loot insert 3 1 3 mine 5 1 5 mainhand"), entity);
    let none = failed("commands.drop.no_loot_table.block: minecraft:air");
    assert_eq!(run(&mut s, "loot insert 3 1 3 mine 5 2 5"), none);

    // An iron golem always gives iron, and stays as it is.
    ok(&mut s, "summon iron_golem 12 1 5 {NoAI:1b}");
    assert!(kind(&mut s, "kill @e[type=iron_golem,limit=1]").1.contains(&"iron_ingot".to_string()));
    assert_eq!(count(&mut s, "@e[type=iron_golem]"), 1);
    // A table of its own takes the place of its type's.
    ok(&mut s, "data modify entity @e[type=iron_golem,limit=1] DeathLootTable set value \"minecraft:entities/cow\"");
    assert!(!kind(&mut s, "kill @e[type=iron_golem,limit=1]").1.contains(&"iron_ingot".to_string()));
    ok(&mut s, "summon minecart 15 1 5");
    let none = failed("commands.drop.no_loot_table.entity: minecraft:minecart");
    assert_eq!(run(&mut s, "loot insert 3 1 3 kill @e[type=minecart,limit=1]"), none);

    // Blazes give rods only to players.
    ok(&mut s, "summon blaze 18 1 5 {NoAI:1b}");
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    for (by, any) in [("@a", true), ("@e[tag=z]", false)] {
        let mut rods = 0;
        for _ in 0..30 {
            ok(&mut s, "data remove storage t:t Items");
            run(&mut s, "data remove block 3 1 3 Items");
            run(&mut s, &format!("execute as {by} run loot insert 3 1 3 kill @e[type=blaze,limit=1]"));
            rods += slots(&mut s).len();
        }
        assert_eq!(rods > 0, any, "{by}");
    }

    let fish = r#"{pools:[{rolls:1,entries:[{type:"item",name:"cod"}],condition:{type:"match_tool",predicate:{items:"fishing_rod"}}}]}"#;
    assert_eq!(kind(&mut s, &format!("fish {fish} 5 1 5")).0, 0);
    assert_eq!(kind(&mut s, &format!("fish {fish} 5 1 5 fishing_rod")).1, ["cod"]);
}

#[test]
fn predicates_are_conditions() {
    let mut s = sim();
    ok(&mut s, "scoreboard objectives add o dummy");
    ok(&mut s, "summon pig 5 1 5 {Tags:[a]}");
    ok(&mut s, "summon pig 7 1 5 {Tags:[b]}");
    ok(&mut s, "scoreboard players set @e[tag=a] o 3");
    let holds = |s: &mut Sim, test: &str| {
        run(s, &format!("execute as @e[tag=a] store success score q o if predicate {test}"));
        s.score("q", "o") == Some(1)
    };
    assert!(holds(&mut s, r#"{type:"weather_check",raining:0b}"#) && !holds(&mut s, r#"{type:"weather_check",raining:1b}"#));
    let score = |range: &str| format!(r#"{{type:"entity_scores",entity:"this",scores:{{o:{range}}}}}"#);
    assert!(holds(&mut s, &score("3")) && holds(&mut s, &score("{min:2,max:4}")) && !holds(&mut s, &score("{min:4}")));
    ok(&mut s, "scoreboard objectives add p dummy");
    ok(&mut s, "scoreboard players set @e[tag=a] p 1");
    let both = |p: i32| format!(r#"{{type:"entity_scores",entity:"this",scores:{{o:3,p:{p}}}}}"#);
    assert!(holds(&mut s, &both(1)) && !holds(&mut s, &both(2)));
    // An entity or an objective without a score has none in any range.
    assert_eq!(count(&mut s, "@e[type=pig]"), 2);
    ok(&mut s, "scoreboard players set n o 0");
    let as_all = format!("execute as @e[type=pig] if predicate {} run scoreboard players add n o 1", score("{min:-9}"));
    ok(&mut s, &as_all);
    assert_eq!(s.score("n", "o"), Some(1));
    // Without an entity there is none to ask about.
    assert_eq!(run(&mut s, &format!("execute if predicate {}", score("3"))), failed("commands.execute.conditional.fail"));
    ok(&mut s, &format!("execute unless predicate {}", score("3")));
    let known = "argument.resource_or_id.no_such_element: a:b predicate";
    assert_eq!(syntax(&mut s, "execute if predicate a:b"), known);
    assert!(syntax(&mut s, "execute if predicate {a:1}").starts_with("argument.resource_or_id.failed_to_parse"));

    // `tool/can_shear` asks for a tool, which a selector never gives.
    assert_eq!(count(&mut s, "@e[type=pig,predicate=tool/can_shear]"), 0);
    assert_eq!(count(&mut s, "@e[type=pig,predicate=!tool/can_shear]"), 2);
    // One that is not there never holds.
    assert_eq!(count(&mut s, "@e[type=pig,predicate=!a:b]"), 0);
}

#[test]
fn item_modifiers_go_by_id() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "chest");
    ok(&mut s, "item replace block 3 1 3 container.0 with stone 3");
    ok(&mut s, "item modify block 3 1 3 container.0 t:marks");
    ok(&mut s, "execute if items block 3 1 3 container.0 stone[custom_data~{marked:1b}]");
    let unknown = "argument.resource_or_id.no_such_element: a:b item_modifier";
    assert_eq!(syntax(&mut s, "item modify block 3 1 3 container.0 a:b"), unknown);
}

/// `Codec.BOOL` takes any number, and a number's codec a byte.
#[test]
fn written_modifiers_take_any_kind_of_number() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "chest");
    let give = |s: &mut Sim, modifier: &str| {
        ok(s, "item replace block 3 1 3 container.0 with stone 2");
        ok(s, &format!("item modify block 3 1 3 container.0 {modifier}"));
        slots(s)[0].2
    };
    assert_eq!(give(&mut s, "{type:set_count,count:1b}"), 1);
    assert_eq!(give(&mut s, "{type:set_count,count:3,add:1}"), 5);
    assert_eq!(give(&mut s, "{type:set_count,count:3,add:0}"), 3);
    ok(&mut s, "item modify block 3 1 3 container.0 {type:set_custom_data,tag:{a:1b,b:2s,c:1}}");
    let held = "execute if data block 3 1 3 Items[{components:{'minecraft:custom_data':{a:1b,b:2s,c:1}}}]";
    assert_eq!(run(&mut s, held), None);
}

/// `SlotCollection.Limited` and `Filtered`: a limit within a filter counts the slots that the
/// filter would leave out, empty ones too, and a filter within a limit does not.
#[test]
fn slot_sources_nest_from_the_inside() {
    let mut s = sim();
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    put(&mut s, (3, 1, 3), "chest");
    for (slot, stack) in [(1, "dirt 1"), (2, "stone 2"), (3, "dirt 3")] {
        ok(&mut s, &format!("item replace entity @p hotbar.{slot} with {stack}"));
    }
    let hotbar = r#"{type:"slot_range",source:"this",slots:"hotbar.*"}"#;
    let limit = |inner: &str| format!(r#"{{type:"limit_slots",limit:2,slot_source:{inner}}}"#);
    let dirt = |inner: &str| format!(r#"{{type:"filtered",item_filter:{{items:"minecraft:dirt"}},slot_source:{inner}}}"#);
    for (source, count) in [(dirt(&limit(hotbar)), 1), (limit(&dirt(hotbar)), 4)] {
        ok(&mut s, "item override block 3 1 3 container.* with air");
        ok(&mut s, &format!(r#"execute as @p run loot insert 3 1 3 loot {{pools:[{{rolls:1,entries:[{{type:"slots",slot_source:{source}}}]}}]}}"#));
        assert_eq!(slots(&mut s), [row(0, "dirt", count)], "{source}");
    }
}

/// `ValidationWrapper.validateStandAlone`: a table or a modifier that asks for a tool is refused as
/// the command is read, unless the command has one; a condition never passes instead.
#[test]
fn an_element_that_asks_for_too_much_is_refused() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "chest");
    let lacks = "argument.resource.validation_failed";
    assert_eq!(syntax(&mut s, "loot insert 3 1 3 loot minecraft:blocks/coal_ore"), lacks);
    ok(&mut s, "loot insert 3 1 3 fish minecraft:blocks/coal_ore 3 1 3");
    ok(&mut s, "loot insert 3 1 3 loot minecraft:chests/simple_dungeon");
    ok(&mut s, "item replace block 3 1 3 container.0 with stone 3");
    let bonus = "{type:apply_bonus,enchantment:fortune,formula:ore_drops}";
    assert_eq!(syntax(&mut s, &format!("item modify block 3 1 3 container.0 {bonus}")), lacks);
    // `MatchTool.test`: no tool passes no predicate, and `fish` without one gives an empty stack.
    let tool = "{type:match_tool,predicate:{}}";
    ok(&mut s, &format!("execute unless predicate {tool}"));
    ok(&mut s, "execute unless predicate {type:match_tool}");
    let one = format!("{{pools:[{{rolls:1,condition:{tool},entries:[{{type:item,name:stone}}]}}]}}");
    assert_eq!(result(&mut s, &format!("loot spawn 9 1 9 fish {one} 3 1 3")), 1);
    assert_eq!(result(&mut s, &format!("loot spawn 9 1 9 loot {one}")), 0);
    let by_player = "{type:killed_by_player}";
    ok(&mut s, &format!("execute unless predicate {by_player}"));
    let never = format!("{{type:filtered,item_filter:{{}},on_pass:{bonus},condition:{by_player}}}");
    ok(&mut s, &format!("item modify block 3 1 3 container.0 {never}"));
}

/// `EntityEquipmentPredicate.matches`: a saddle is asked about too, and an empty slot is an empty
/// stack, which a predicate that asks for nothing matches.
#[test]
fn a_predicate_asks_for_a_saddle() {
    let mut s = sim();
    ok(&mut s, "scoreboard objectives add o dummy");
    ok(&mut s, "summon pig 5 1 5 {Tags:[a],equipment:{saddle:{id:saddle}}}");
    ok(&mut s, "summon pig 7 1 5 {Tags:[b]}");
    let holds = |s: &mut Sim, tag: &str, want: &str| {
        let test = format!("{{type:entity_properties,entity:this,predicate:{{equipment:{{{want}}}}}}}");
        run(s, &format!("execute as @e[tag={tag}] store success score q o if predicate {test}"));
        s.score("q", "o") == Some(1)
    };
    assert!(holds(&mut s, "a", "saddle:{items:'minecraft:saddle'}"));
    assert!(!holds(&mut s, "b", "saddle:{items:'minecraft:saddle'}"));
    assert!(!holds(&mut s, "a", "saddle:{items:'minecraft:stone'}"));
    assert!(holds(&mut s, "b", "saddle:{}"));
}
