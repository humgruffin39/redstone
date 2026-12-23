//! Commands, each with whether it is taken, whether it succeeds and what it returns.

use crate::bench::{Setup, World, abs, at, number};
use crate::report::Report;
use anyhow::Result;
use rdk_core::nbt::{Nbt, path, to_snbt};
use rdk_core::Area;

/// Runs a command and says what came of it: `refused` where it does not parse, else its success
/// and its result.
fn outcome(w: &mut World, cmd: &str) -> Result<String> {
    let m = "@e[type=marker,tag=out,limit=1]";
    w.command(&format!("data modify entity {m} data set value {{}}"))?;
    let line = format!("execute store success entity {m} data.ok int 1 store result entity {m} data.n int 1 run {cmd}");
    if let Err(e) = w.tell(&line) {
        w.notes.push(format!("`{cmd}` is refused by the simulator: {e:#}"));
        return Ok("refused".into());
    }
    let seen = w.entities(Area::new(at(-1, 0, -1), at(1, 2, 1)))?;
    let got = |k: &str| seen.iter().find(|e| e.id == "marker").and_then(|e| number(e.get(&["data", k])));
    Ok(match (got("ok"), got("n")) {
        (None, None) => "refused".into(),
        (ok, n) => format!("success {:?}, result {:?}", ok.unwrap_or(-1.0), n.unwrap_or(-1.0)),
    })
}

/// What the entity marker holds under `key`.
fn kept(w: &mut World, key: &str) -> Result<Option<String>> {
    let seen = w.entities(Area::new(at(-1, 0, -1), at(1, 2, 1)))?;
    Ok(seen.iter().find(|e| e.id == "marker").and_then(|e| e.get(&["data", key])).map(to_snbt))
}

fn fresh(w: &mut World) -> Result<()> {
    w.reset(&Setup::new((-3, 0, -3), (14, 8, 14)))?;
    w.fill(at(-3, 0, -3), at(14, 0, 14), "stone")?;
    w.summon("marker", [0.5, 1.0, 0.5], "{Tags:[out]}")
}

pub fn command_lines(w: &mut World, r: &mut Report) -> Result<()> {
    let b = abs(at(3, 1, 3));
    let c = abs(at(6, 1, 3));

    // Items in and out of slots; after each, what the barrel holds.
    fresh(w)?;
    let box_ = r#"shulker_box[container=[{slot:1,item:{id:stone,count:3}}]]"#;
    let steps = [
        format!("setblock {b} barrel"),
        format!("item replace block {b} container.0 with stone 3"),
        format!(r#"item modify block {b} container.* {{type:"set_count",count:2}}"#),
        format!(r#"item modify block {b} container.3 {{type:"set_count",count:2}}"#),
        format!("item fill block {b} container.5 from block {b} container.4"),
        format!("item override block {b} container.5 from block {b} container.4"),
        format!("item fill block {b} container.6 from block {b} container.0"),
        format!("item replace block {b} container.7 from block {b} container.4"),
        format!("item replace block {b} container.99 with stone"),
        format!("item replace block {b} container.8 with dirt[!custom_name] 70"),
        format!("setblock {c} dropper"),
        format!("item replace block {c} container.0 with {box_}"),
        format!("item replace block {c} container.1 with bundle"),
        format!("item replace block {c} container.2 with dirt 4"),
        format!(
            r#"item fill block {c} {{type:"filtered",item_filter:{{items:"dirt"}},slot_source:{{type:"slot_range",slots:"container.*"}}}} with gold_ingot"#
        ),
        format!(
            r#"item fill block {c} {{type:"contents",component:"bundle_contents",slot_source:{{type:"slot_range",slots:"container.1"}}}} with stone 20"#
        ),
        format!(r#"item replace block {c} {{type:"empty"}} with stone"#),
        format!(
            r#"item fill block {c} {{type:"contents",component:"container",slot_source:{{type:"slot_range",slots:"container.0"}}}} with stone"#
        ),
        format!(r#"item modify block {b} container.0 {{type:"apply_bonus",enchantment:"fortune",formula:"ore_drops"}}"#),
        format!("loot insert {b} loot minecraft:blocks/coal_ore"),
        format!("loot insert {b} fish minecraft:blocks/coal_ore {b}"),
        format!("loot insert {b} loot minecraft:chests/nothing_at_all"),
    ];
    for s in &steps {
        let out = outcome(w, s)?;
        r.exact(s.clone(), out);
        let mut holds = Vec::new();
        for p in [at(3, 1, 3), at(6, 1, 3)] {
            holds.push(w.block_tag(p)?.as_ref().and_then(|t| path(t, &["Items"])).map(to_snbt));
        }
        // What loot draws is left to chance.
        if !s.contains("fish") {
            r.exact(format!("{s}: what the blocks hold"), holds);
        }
    }

    let chest = outcome(w, &format!("loot insert {b} loot minecraft:chests/simple_dungeon"))?;
    r.exact("the loot of a dungeon's chest, whose number is drawn, succeeds", chest.starts_with("success 1.0"));

    // A function with one line that does not parse is not loaded.
    for (i, line) in [
        format!("loot insert {b} loot minecraft:blocks/coal_ore"),
        format!("loot insert {b} fish minecraft:blocks/coal_ore {b}"),
        format!("loot insert {b} loot minecraft:chests/simple_dungeon"),
        format!(r#"item modify block {b} container.0 {{type:"apply_bonus",enchantment:"fortune",formula:"ore_drops"}}"#),
        r#"execute if predicate {type:"killed_by_player"}"#.to_string(),
    ]
    .iter()
    .enumerate()
    {
        let loaded = w.function(&format!("t:line{i}"), &["time query gametime", line]).is_ok();
        r.exact(format!("a function that holds `{line}` loads"), loaded);
    }

    // Entities: effects, saddles and predicates.
    fresh(w)?;
    w.summon("pig", [5.5, 1.0, 5.5], r#"{CustomName:"a",NoAI:1b}"#)?;
    w.summon("pig", [7.5, 1.0, 5.5], r#"{CustomName:"b",NoAI:1b,equipment:{saddle:{id:"minecraft:saddle",count:1}}}"#)?;
    for s in [
        "effect give @e[type=pig] speed 10",
        "effect give @e[type=pig] speed 10 1",
        "effect give @e[type=pig] speed 5 0",
        "effect give @e[type=pig] instant_health",
        "effect give @e[type=pig] freezing 60",
        "effect give @e[type=pig] #minecraft:no_such_tag 10",
        "effect clear @e[type=pig] speed",
        "effect clear @e[type=pig] speed",
        "effect clear @e[type=pig]",
        r#"execute as @e[type=pig] if predicate {type:"entity_properties",entity:"this",predicate:{equipment:{saddle:{items:"minecraft:saddle"}}}}"#,
        r#"execute as @e[type=pig,name=a] if predicate {type:"entity_properties",entity:"this",predicate:{equipment:{saddle:{items:"minecraft:saddle"}}}}"#,
        r#"execute as @e[type=pig,name=a] if predicate {type:"entity_properties",entity:"this",predicate:{equipment:{saddle:{count:0}}}}"#,
        r#"execute if predicate {type:"killed_by_player"}"#,
        r#"execute if predicate {type:"match_tool",predicate:{}}"#,
        r#"execute unless predicate {type:"match_tool",predicate:{}}"#,
    ] {
        let out = outcome(w, s)?;
        r.exact(s, out);
    }

    // Loot without a tool, numbers and times.
    fresh(w)?;
    let far = abs(at(9, 1, 9));
    let fish = format!(
        r#"loot spawn {far} fish {{pools:[{{rolls:1,condition:{{type:"match_tool",predicate:{{}}}},entries:[{{type:"item",name:"stone"}}]}}]}} {b}"#
    );
    let out = outcome(w, &fish)?;
    r.exact("loot from fishing that asks for any tool", out);
    let lying = w.entities(Area::new(at(8, 0, 8), at(10, 3, 10)))?.len();
    r.exact("loot from fishing that asks for any tool: items", lying);
    for s in [
        "time add 0.5t",
        "time add 0.49t",
        "time add 1.5t",
        "time add 0.05s",
        "time add 2147483648t",
        "time add 2147483647t",
        "time add 89478.5d",
        "time add 1e2t",
        "time add -1t",
        "compute default integer {type:\"div\",left:-2147483648,right:-1}",
        "compute default integer {type:\"div\",left:7,right:-2}",
        "compute default integer {type:\"div\",left:1,right:0}",
        "compute default float {type:\"div\",left:5.0,right:2.0}",
        "execute positioned 10.0 1 20.0 rotated 0 60 run worldborder center ^1 ^2",
        "execute positioned 10.0 1 20.0 rotated 90 0 run worldborder center ^1 ^2",
        "execute positioned 10.0 1 20.0 run worldborder center ^1 ~2",
        "worldborder center 0 0",
        "execute positioned 3000 1 0 rotated 0 0 run forceload add ^ ^16",
        "forceload query 3000 16",
        "forceload query 3000 0",
        "forceload remove 3000 0 3000 16",
    ] {
        let out = outcome(w, s)?;
        r.exact(s, out);
    }

    // Tags: numbers put into what holds another kind, and stacks that are refused.
    fresh(w)?;
    let sign = abs(at(3, 1, 3));
    for waxed in ["256d", "0.5d", "256", "0b", "300.7f", "true"] {
        w.command(&format!("setblock {sign} air"))?;
        let out = outcome(w, &format!("setblock {sign} oak_sign{{is_waxed:{waxed}}}"))?;
        let tag = w.block_tag(at(3, 1, 3))?;
        r.exact(format!("a sign with is_waxed {waxed}"), (out, tag.as_ref().and_then(|t| path(t, &["is_waxed"])).map(to_snbt)));
    }
    let m = "entity @e[type=marker,tag=out,limit=1]";
    for (list, value) in [
        ("[B;1b]", "300.7d"),
        ("[B;1b]", "300"),
        ("[B;1b]", "-1.5f"),
        ("[B;1b]", "1e30d"),
        ("[B;1b]", "\"a\""),
        ("[I;1]", "3000000000L"),
        ("[I;1]", "3e9d"),
        ("[I;1]", "2.9d"),
        ("[I;1]", "-2.9f"),
        ("[L;1L]", "1e30d"),
        ("[L;1L]", "2.9f"),
        ("[1,2]", "300.7d"),
    ] {
        w.command("data modify storage t:b a set value 0")?;
        w.command(&format!("data modify storage t:b a set value {list}"))?;
        let out = outcome(w, &format!("data modify storage t:b a append value {value}"))?;
        w.command(&format!("data modify {m} data.v set from storage t:b a"))?;
        let v = kept(w, "v")?;
        r.exact(format!("{value} put at the end of {list}"), (out, v));
    }
    for (what, source) in [
        ("float", r#"{type:"div",left:5.0,right:2.0}"#),
        ("integer", r#"{type:"div",left:1,right:0}"#),
        ("integer", r#"{type:"div",left:7,right:2}"#),
        ("float", r#"{type:"div",left:1.0,right:0.0}"#),
    ] {
        w.command("data modify storage t:c v set value 9")?;
        let out = outcome(w, &format!("data modify storage t:c v set compute default {what} {source}"))?;
        w.command(&format!("data modify {m} data.v set from storage t:c v"))?;
        let v = kept(w, "v")?;
        r.exact(format!("data set to a computed {what} {source}"), (out, v));
    }
    w.command(&format!("setblock {b} barrel"))?;
    for item in [
        "wooden_pickaxe[damage=58]",
        "wooden_pickaxe[damage=59]",
        "wooden_pickaxe[damage=60]",
        "barrel[container=[{slot:0,item:{id:stone,count:65}}]]",
        "barrel[container=[{slot:0,item:{id:stone,count:64}}]]",
        "stone[max_stack_size=16] 17",
        "bundle[bundle_contents=[{id:stone,count:65}]]",
        "barrel[container=[{slot:0,item:{id:barrel,components:{container:[{slot:0,item:{id:stone,count:65}}]}}}]]",
        "crossbow[charged_projectiles=[{id:arrow,count:65}]]",
        "wooden_pickaxe[max_damage=10,damage=10]",
        "wooden_pickaxe[unbreakable={},damage=59]",
    ] {
        w.command(&format!("item replace block {b} container.0 with air"))?;
        let out = outcome(w, &format!("item replace block {b} container.0 with {item}"))?;
        let tag: Option<Nbt> = w.block_tag(at(3, 1, 3))?;
        r.exact(format!("a slot set to {item}"), (out, tag.as_ref().and_then(|t| path(t, &["Items"])).map(to_snbt)));
    }

    // A box in a dispenser that holds a worn-out tool, which only the data command can put there.
    let (d, up) = (abs(at(8, 1, 8)), at(9, 1, 8));
    w.command(&format!("setblock {d} dispenser[facing=east]"))?;
    w.command(&format!(
        r#"data modify block {d} Items set value [{{Slot:0b,id:"minecraft:shulker_box",count:1,components:{{"minecraft:container":[{{slot:0,item:{{id:"minecraft:wooden_pickaxe",count:1,components:{{"minecraft:damage":59}}}}}},{{slot:1,item:{{id:"minecraft:stone",count:1}}}}]}}}}]"#
    ))?;
    let before = w.block_tag(at(8, 1, 8))?.as_ref().and_then(|t| path(t, &["Items"])).map(to_snbt);
    r.exact("a box with a worn-out tool in a dispenser", before);
    w.set(at(8, 0, 8), "redstone_block")?;
    w.tick(8)?;
    let placed = (w.block(up)?, w.block_tag(up)?.as_ref().and_then(|t| path(t, &["Items"])).map(to_snbt));
    r.exact("a box with a worn-out tool, placed", placed);

    frost_walker(w, r)
}

/// Mobs in boots of frost walking put over water, with and without the rule that lets them.
fn frost_walker(w: &mut World, r: &mut Report) -> Result<()> {
    for griefing in [true, false] {
        w.reset(&Setup::new((-6, 0, -6), (30, 6, 6)))?;
        w.command(&format!("gamerule mob_griefing {griefing}"))?;
        w.fill(at(-6, 0, -6), at(30, 1, 6), "stone")?;
        w.fill(at(-5, 1, -5), at(29, 1, 5), "water[level=0]")?;
        for (i, mob) in ["zombie", "armor_stand"].iter().enumerate() {
            let x = 4 + 16 * i as i32;
            w.put(&[(at(x, 1, 0), "stone", ""), (at(x + 3, 1, 0), "stone", "")])?;
            let tag = r#"{NoAI:0b,Tags:[w],attributes:[{id:"minecraft:movement_speed",base:0.0d}],equipment:{feet:{id:"minecraft:iron_boots",count:1,components:{"minecraft:enchantments":{"minecraft:frost_walker":2}}}}}"#;
            w.summon(mob, [x as f64 + 0.5, 2.0, 0.5], tag)?;
        }
        w.tick(5)?;
        w.command("execute as @e[tag=w] at @s run tp @s ~3 ~ ~")?;
        w.tick(5)?;
        r.events(format!("mob_griefing {griefing}: what frost walkers freeze"), w.changes()?);
    }
    w.command("gamerule mob_griefing true")
}
