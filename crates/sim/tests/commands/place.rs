//! `/place`, `/locate poi`, and what a selector with a box finds of an ender dragon.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// The block at a place, without its properties.
fn kind(s: &Sim, at: (i32, i32, i32)) -> String {
    state(s, at).split('[').next().unwrap().to_string()
}

/// A row to the east: gold, an oak stair facing north, and an armour stand over the gold.
const ROW: &str = r#"{size:[2,1,1],DataVersion:5023,
    entities:[{pos:[0.5,1.0,0.5],blockPos:[0,1,0],nbt:{id:"minecraft:armor_stand"}}],
    palette:[{id:"minecraft:gold_block"},{id:"minecraft:oak_stairs",properties:{facing:"north"}}],
    blocks:[{pos:[0,0,0],state:0},{pos:[1,0,0],state:1}]}"#;

#[test]
fn templates_are_placed() {
    let mut s = sim();
    assert!(s.add_structure("my:row", &from_snbt(ROW).unwrap()));
    assert_eq!(result(&mut s, "place template my:row 3 1 3"), 1);
    assert_eq!((kind(&s, (3, 1, 3)), kind(&s, (4, 1, 3))), ("gold_block".to_string(), "oak_stairs".to_string()));
    assert_eq!(count(&mut s, "@e[type=armor_stand,x=3.5,y=2,z=3.5,distance=..0.1]"), 1);
    ok(&mut s, "place template my:row 3 1 6 clockwise_90");
    assert_eq!(kind(&s, (3, 1, 7)), "oak_stairs");
    ok(&mut s, "execute if block 3 1 7 oak_stairs[facing=east]");
    ok(&mut s, "place template my:row 3 1 10 180 left_right");
    ok(&mut s, "execute if block 2 1 10 oak_stairs[facing=north]");
    ok(&mut s, "place template my:row 6 1 10 none front_back");
    ok(&mut s, "execute if block 5 1 10 oak_stairs[facing=north]");
    // Without a position it goes to the sender.
    ok(&mut s, "place template my:row");
    assert_eq!(kind(&s, (0, 1, 0)), "gold_block");

    // Integrity leaves blocks out by the seed: the same ones each time.
    let kept = |s: &mut Sim, seed: i32| {
        run(s, "fill 10 1 10 11 1 10 air");
        ok(s, &format!("place template my:row 10 1 10 none none 0.5 {seed}"));
        (kind(s, (10, 1, 10)) != "air", kind(s, (11, 1, 10)) != "air")
    };
    let all: Vec<_> = (1..20).map(|k| kept(&mut s, k)).collect();
    assert_eq!(all, (1..20).map(|k| kept(&mut s, k)).collect::<Vec<_>>());
    assert!(all.contains(&(true, false)) && all.contains(&(false, true)));
    let before = s.notes().len();
    ok(&mut s, "place template my:row 10 1 10 none none 0.5");
    assert_eq!(s.notes().len(), before + 1);
    assert_eq!(result(&mut s, "place template my:row 10 1 10 none none 0 1"), 1);

    // A strict one updates nothing: a torch keeps standing on no floor.
    put(&mut s, (14, 1, 10), "stone");
    put(&mut s, (14, 2, 10), "torch");
    let air = r#"{size:[1,1,1],entities:[],DataVersion:5023,palette:[{id:"minecraft:air"}],blocks:[{pos:[0,0,0],state:0}]}"#;
    assert!(s.add_structure("my:air", &from_snbt(air).unwrap()));
    ok(&mut s, "place template my:air 14 1 10 none none 1 0 strict");
    assert_eq!(kind(&s, (14, 2, 10)), "torch");
    put(&mut s, (14, 1, 10), "stone");
    ok(&mut s, "place template my:air 14 1 10 none none 1 0");
    assert_eq!(kind(&s, (14, 2, 10)), "air");

    let none = r#"{size:[0,0,0],entities:[],DataVersion:5023,palette:[],blocks:[]}"#;
    assert!(s.add_structure("my:none", &from_snbt(none).unwrap()));
    assert_eq!(run(&mut s, "place template my:none 3 1 3"), failed("commands.place.template.failed"));
    let (kind, _) = run(&mut s, "place template my:other 3 1 3").expect("not run");
    assert_eq!(kind, ErrorKind::Unsupported);
    assert_eq!(syntax(&mut s, "place template my:row 3 1 3 90"), "argument.enum.invalid: 90");
    assert_eq!(run(&mut s, "place template my:row 3 999 3"), failed("argument.pos.outofworld"));
}

#[test]
fn features_are_placed() {
    let mut s = sim();
    put(&mut s, (5, 0, 5), "grass_block");
    assert_eq!(result(&mut s, "place feature oak 5 1 5"), 1);
    assert_eq!(kind(&s, (5, 1, 5)), "oak_log");
    // The trunk is in the way of another.
    put(&mut s, (9, 0, 5), "stone");
    put(&mut s, (9, 2, 5), "stone");
    let fails = failed("commands.place.feature.failed");
    assert_eq!(run(&mut s, "place feature oak 9 1 5"), fails);
    let block = r#"{type:simple_block,to_place:{type:simple_state_provider,state:{Name:"gold_block"}}}"#;
    assert_eq!(result(&mut s, &format!("place feature {block} 12 1 5")), 1);
    assert_eq!(kind(&s, (12, 1, 5)), "gold_block");
    let known = "argument.resource_or_id.no_such_element: a:b worldgen/feature";
    assert_eq!(syntax(&mut s, "place feature a:b"), known);
    for command in ["place structure minecraft:igloo", "place jigsaw a:b c:d 3", "locate biome minecraft:plains"] {
        let (kind, _) = run(&mut s, command).expect("not run");
        assert_eq!(kind, ErrorKind::Unsupported);
    }
}

#[test]
fn points_of_interest_are_located() {
    let mut s = sim();
    put(&mut s, (3, 1, 4), "composter");
    put(&mut s, (0, 1, 7), "lectern");
    assert_eq!(result(&mut s, "locate poi farmer"), 5);
    assert_eq!(result(&mut s, "locate poi minecraft:librarian"), 7);
    assert_eq!(result(&mut s, "locate poi #acquirable_job_site"), 5);
    // The height does not count.
    assert_eq!(result(&mut s, "execute positioned 3 9 3 run locate poi farmer"), 1);
    let none = failed("commands.locate.poi.not_found: #minecraft:bee_home");
    assert_eq!(run(&mut s, "locate poi #bee_home"), none);
    let unknown = "argument.resource.not_found: minecraft:none minecraft:point_of_interest_type";
    assert_eq!(syntax(&mut s, "locate poi none"), unknown);
    let unknown = "argument.resource_tag.not_found: minecraft:none minecraft:point_of_interest_type";
    assert_eq!(syntax(&mut s, "locate poi #none"), unknown);
}

/// `Level.getEntities(type, box, ...)` offers the parts of each dragon in the box.
#[test]
fn a_box_finds_the_parts_of_a_dragon() {
    let mut s = sim();
    ok(&mut s, "summon ender_dragon 10 60 10 {Tags:[a]}");
    s.run(1);
    let near = "type=ender_dragon,x=10,y=60,z=10,distance=..60";
    assert_eq!(count(&mut s, "@e[type=ender_dragon]"), 1);
    assert_eq!(told(&s), 0);
    assert_eq!(count(&mut s, &format!("@e[{near}]")), 9);
    assert_eq!(told(&s), 1);
    assert_eq!(count(&mut s, "@e[x=10,y=60,z=10,distance=..60]"), 9);
    for (options, expected) in [
        ("tag=a", 1),
        ("tag=!a", 8),
        ("tag=", 8),
        ("name=\"Ender Dragon\"", 9),
        ("team=", 9),
        ("type=!ender_dragon", 0),
        ("scores={}", 9),
        ("nbt=!{Tags:[a]}", 8),
        ("limit=4", 4),
        ("x_rotation=5..6", 0),
    ] {
        let options = if options.starts_with("type") { near.replace("type=ender_dragon", options) } else { format!("{near},{options}") };
        assert_eq!(count(&mut s, &format!("@e[{options}]")), expected, "{options}");
    }
    // A corner of the dragon's own box holds none of them, the head's middle only it.
    let uid = s.entities().iter().find(|e| e.tags.iter().any(|t| t == "a")).unwrap().uid;
    let at = s.entities().iter().find(|e| e.uid == uid).unwrap().pos;
    let corner = format!("@e[x={},y={},z={},dx=0]", at[0] + 6.8, at[1] + 6.8, at[2] + 6.8);
    assert_eq!(count(&mut s, &corner), 1);
    // The distance is to each part's own place.
    let parts: Vec<[f64; 3]> = s.dragon_parts(uid).into_iter().map(|p| p.pos).collect();
    let [x, y, z] = *parts.last().unwrap();
    let off = |p: [f64; 3]| ((p[0] - x).powi(2) + (p[1] - y).powi(2) + (p[2] - z).powi(2)).sqrt();
    let far = parts.iter().chain([&at]).filter(|&&p| off(p) >= 3.0).count() as i32;
    assert!((1..=8).contains(&far));
    assert_eq!(count(&mut s, &format!("@e[type=ender_dragon,x={x},y={y},z={z},distance=3..60]")), far);
    // They come right after their dragon: a pig to the west is before it, one to the east after.
    ok(&mut s, "summon pig -20 60 10 {NoAI:1b,NoGravity:1b,Tags:[west]}");
    ok(&mut s, "summon pig 50 60 10 {NoAI:1b,NoGravity:1b,Tags:[east]}");
    ok(&mut s, "execute as @e[x=10,y=60,z=10,distance=..60,limit=1] run tag @s add first");
    assert_eq!(count(&mut s, "@e[tag=west,tag=first]"), 1);
    ok(&mut s, "execute as @e[x=10,y=60,z=10,distance=..60,limit=10] run tag @s add ten");
    assert_eq!(count(&mut s, "@e[tag=east,tag=ten]"), 0);
    assert_eq!(count(&mut s, "@e[x=10,y=60,z=10,distance=..60]"), 11);
}
