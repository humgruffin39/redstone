//! What a crafter makes of the recipes that look at more than the kinds of their items, against
//! what `assemble` and `getRemainingItems` of each give in the game's code.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Data;
use rdk_sim::{Rules, Sim};
use std::sync::{Arc, OnceLock};

const CRAFTER: Pos = Pos::new(0, 1, 0);
const BARREL: Pos = Pos::new(1, 1, 0);
const LEVER: Pos = Pos::new(0, 1, -1);

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        Arc::new(GameData::from_json(&std::fs::read_to_string(path).expect("game data")).expect("game data"))
    })
    .clone()
}

/// A crafter with a lever beside it, facing a barrel.
fn sim() -> Sim {
    let data = data();
    let mut sim = Sim::new(data.clone(), Rules::detect(&data));
    let state = |s: &str| data.id_of(&BlockState::parse(s).unwrap()).unwrap();
    for x in -2..4 {
        for z in -2..3 {
            sim.put(Pos::new(x, 0, z), state("stone"));
        }
    }
    sim.place(CRAFTER, state("crafter[orientation=east_up]")).unwrap();
    sim.place(BARREL, state("barrel[facing=up]")).unwrap();
    sim.place(LEVER, state("lever[face=floor,facing=east]")).unwrap();
    sim
}

/// `(slot, item, components)`, with `item*n` for more than one.
type Item<'a> = (usize, &'a str, &'a str);

fn tag((slot, item, components): Item) -> String {
    let (id, count) = item.split_once('*').unwrap_or((item, "1"));
    let components = if components.is_empty() { String::new() } else { format!(",components:{components}") };
    format!("{{Slot:{slot}b,id:\"minecraft:{id}\",count:{count}{components}}}")
}

/// What the block entity at `pos` holds: slot, `item*n` and components.
fn held(sim: &Sim, pos: Pos) -> Vec<(usize, String, Option<Nbt>)> {
    let Some(Data::Container(inv)) = sim.block_entity(pos).map(|b| &b.data) else { panic!("a container") };
    let stacks = inv.items.iter().enumerate().filter_map(|(slot, st)| Some((slot, st.as_ref()?)));
    stacks
        .map(|(slot, st)| {
            let components = st.components.as_deref().map(|c| from_snbt(c).unwrap());
            (slot, format!("{}*{}", st.item.trim_start_matches("minecraft:"), st.count), components)
        })
        .collect()
}

/// Puts the items in the crafter and pulls the lever twice; what is in the barrel then.
fn craft(sim: &mut Sim, items: &[Item]) -> Vec<(usize, String, Option<Nbt>)> {
    let load = |sim: &mut Sim, pos, items: &str| {
        sim.load_block_entity(pos, from_snbt(&format!("{{Items:[{items}]}}")).unwrap());
    };
    load(sim, BARREL, "");
    load(sim, CRAFTER, &items.iter().map(|i| tag(*i)).collect::<Vec<_>>().join(","));
    assert!(sim.use_block(LEVER, Dir::North));
    sim.run(5);
    let out = held(sim, BARREL);
    assert!(sim.use_block(LEVER, Dir::North));
    sim.run(5);
    out
}

/// Checks that a grid makes the first of `out` and leaves the rest behind, in this order.
fn makes(items: &[Item], out: &[(&str, &str)]) {
    let mut sim = sim();
    let got = craft(&mut sim, items);
    let want: Vec<_> = out
        .iter()
        .enumerate()
        .map(|(k, (item, components))| {
            let item = if item.contains('*') { item.to_string() } else { format!("{item}*1") };
            (k, item, (!components.is_empty()).then(|| from_snbt(components).unwrap()))
        })
        .collect();
    assert_eq!(got, want, "{items:?}");
    assert!(sim.notes().is_empty(), "{items:?}: {:?}", sim.notes());
    let left = held(&sim, CRAFTER);
    assert_eq!(left.is_empty(), !out.is_empty(), "{items:?}: {left:?}");
}

#[test]
fn two_worn_items_are_mended_into_one() {
    makes(&[(0, "iron_sword", ""), (1, "iron_sword", "")], &[("iron_sword", "")]);
    // 50 and 10 of 250 left, and a twentieth of 250 more. Only curses stay.
    let worn = "{\"minecraft:damage\":200,\"minecraft:enchantments\":{\"minecraft:sharpness\":3,\"minecraft:vanishing_curse\":1}}";
    makes(
        &[(2, "iron_sword", worn), (6, "iron_sword", "{\"minecraft:damage\":240,\"minecraft:custom_name\":\"x\"}")],
        &[("iron_sword", "{\"minecraft:damage\":178,\"minecraft:enchantments\":{\"minecraft:vanishing_curse\":1}}")],
    );
    let brittle = "{\"minecraft:max_damage\":100,\"minecraft:damage\":90}";
    makes(
        &[(0, "iron_sword", brittle), (3, "iron_sword", brittle)],
        &[("iron_sword", "{\"minecraft:max_damage\":100,\"minecraft:damage\":75}")],
    );
    makes(
        &[(0, "iron_sword", "{\"minecraft:max_damage\":100}"), (3, "iron_sword", "{\"minecraft:damage\":200}")],
        &[("iron_sword", "{\"minecraft:damage\":88}")],
    );
    makes(&[(0, "iron_sword", ""), (1, "stone_sword", "")], &[]);
    makes(&[(0, "iron_sword", "{\"!minecraft:damage\":{}}"), (1, "iron_sword", "")], &[]);
    makes(&[(0, "iron_sword", ""), (1, "iron_sword", ""), (2, "iron_sword", "")], &[]);
}

/// `RecipeCache` does not look at the sizes of the stacks, which mending does.
#[test]
fn a_crafter_takes_a_grid_it_knows_from_its_cache() {
    let two: [Item; 2] = [(0, "iron_sword", ""), (1, "iron_sword", "")];
    let mut sim = sim();
    assert_eq!(craft(&mut sim, &[(0, "iron_sword*2", ""), two[1]]), []);
    assert_eq!(craft(&mut sim, &two), []);
    // Ten other grids later it is forgotten.
    for damage in 1..=10 {
        let worn = format!("{{\"minecraft:damage\":{damage}}}");
        assert_eq!(craft(&mut sim, &[(0, "iron_sword", &worn), two[1]]).len(), 1);
    }
    assert_eq!(craft(&mut sim, &two).len(), 1);
}

#[test]
fn dyes_mix_into_leather() {
    makes(&[(0, "leather_boots", ""), (1, "red_dye", "")], &[("leather_boots", "{\"minecraft:dyed_color\":11546150}")]);
    makes(
        &[(0, "red_dye", ""), (4, "leather_boots", "{\"minecraft:damage\":3}"), (8, "white_dye", "")],
        &[("leather_boots", "{\"minecraft:damage\":3,\"minecraft:dyed_color\":14129300}")],
    );
    makes(
        &[(0, "blue_dye", ""), (1, "wolf_armor", "{\"minecraft:dyed_color\":3368601}")],
        &[("wolf_armor", "{\"minecraft:dyed_color\":3626401}")],
    );
    makes(&[(0, "leather_boots", ""), (1, "red_dye", "{\"!minecraft:dye\":{}}")], &[]);
    makes(&[(0, "leather_boots", ""), (1, "leather_boots", ""), (2, "red_dye", "")], &[]);
}

const STRIPE: &str = "{color:\"red\",pattern:\"minecraft:stripe_top\"}";

fn patterns(n: usize) -> String {
    format!("{{\"minecraft:banner_patterns\":[{}]}}", vec![STRIPE; n].join(","))
}

#[test]
fn a_banner_is_copied_onto_a_plain_one_and_stays() {
    let (six, seven) = (patterns(6), patterns(7));
    makes(&[(0, "white_banner", ""), (1, "white_banner", &six)], &[("white_banner*2", &six)]);
    makes(&[(0, "white_banner", ""), (1, "white_banner", &seven)], &[]);
    makes(&[(0, "white_banner", &six), (1, "white_banner", &six)], &[]);
    makes(&[(0, "white_banner", ""), (1, "white_banner", "")], &[]);
    makes(&[(0, "black_banner", ""), (1, "white_banner", &six)], &[]);
}

#[test]
fn a_shield_takes_the_patterns_and_color_of_a_banner() {
    let two = patterns(2);
    let with_color = |more: &str| format!("{{{more}\"minecraft:base_color\":\"light_gray\",{}", &two[1..]);
    makes(&[(0, "shield", ""), (1, "light_gray_banner", &two)], &[("shield", &with_color(""))]);
    makes(
        &[(0, "light_gray_banner", &two), (1, "shield", "{\"minecraft:damage\":9}")],
        &[("shield", &with_color("\"minecraft:damage\":9,"))],
    );
    makes(&[(0, "shield", ""), (1, "white_banner", "")], &[("shield", "{\"minecraft:base_color\":\"white\"}")]);
    makes(&[(0, "shield", &two), (1, "white_banner", "")], &[]);
}

#[test]
fn a_written_book_is_copied_and_stays() {
    let book = |more: &str| {
        format!("{{\"minecraft:written_book_content\":{{title:{{raw:\"t\"}},author:\"a\",pages:[{{raw:\"p\"}}]{more}}}}}")
    };
    let (first, second, third) = (book(""), book(",generation:1"), book(",generation:2"));
    makes(
        &[(0, "writable_book", ""), (1, "written_book", &first), (5, "writable_book", ""), (7, "writable_book", "")],
        &[("written_book*3", &second), ("written_book", &first)],
    );
    makes(
        &[(0, "written_book", &second), (1, "writable_book", "")],
        &[("written_book", &third), ("written_book", &second)],
    );
    makes(&[(0, "written_book", &third), (1, "writable_book", "")], &[]);
    makes(&[(0, "written_book", ""), (1, "writable_book", "")], &[]);
}

#[test]
fn fireworks_take_the_colors_and_shapes_put_in() {
    let explosion = |of: &str| format!("{{\"minecraft:firework_explosion\":{{{of}}}}}");
    makes(
        &[(0, "gunpowder", ""), (1, "red_dye", ""), (2, "white_dye", "")],
        &[("firework_star", &explosion("shape:\"small_ball\",colors:[11743532,15790320]"))],
    );
    makes(
        &[(0, "gunpowder", ""), (1, "lime_dye", ""), (2, "creeper_head", ""), (3, "diamond", ""), (4, "glowstone_dust", "")],
        &[("firework_star", &explosion("shape:\"creeper\",colors:[4312372],has_trail:1b,has_twinkle:1b"))],
    );
    makes(&[(0, "gunpowder", ""), (1, "red_dye", ""), (2, "feather", ""), (3, "fire_charge", "")], &[]);
    makes(&[(0, "gunpowder", ""), (1, "feather", "")], &[]);
    let star = "shape:\"star\",colors:[1],has_trail:1b";
    makes(
        &[(0, "blue_dye", ""), (1, "firework_star", &explosion(&format!("{star},fade_colors:[5]"))), (2, "gray_dye", "")],
        &[("firework_star", &explosion(&format!("{star},fade_colors:[2437522,4408131]")))],
    );
    makes(
        &[(0, "firework_star", ""), (1, "black_dye", "")],
        &[("firework_star", &explosion("shape:\"small_ball\",fade_colors:[1973019]"))],
    );
    makes(
        &[(0, "paper", ""), (1, "gunpowder", ""), (2, "gunpowder", ""), (3, "firework_star", &explosion(star))],
        &[("firework_rocket*3", &format!("{{\"minecraft:fireworks\":{{flight_duration:2b,explosions:[{{{star}}}]}}}}"))],
    );
    makes(&[(0, "paper", ""), (1, "gunpowder", ""), (2, "gunpowder", ""), (3, "gunpowder", ""), (4, "gunpowder", "")], &[]);
}

#[test]
fn a_pot_keeps_what_its_sides_are_of() {
    makes(&[(1, "brick", ""), (3, "brick", ""), (5, "brick", ""), (7, "brick", "")], &[("decorated_pot", "")]);
    makes(
        &[(1, "brick", ""), (3, "angler_pottery_sherd", ""), (5, "brick", "{\"minecraft:repair_cost\":2}"), (7, "brick", "")],
        &[(
            "decorated_pot",
            "{\"minecraft:pot_decorations\":{back:{id:\"minecraft:brick\"},left:{id:\"minecraft:angler_pottery_sherd\"},\
             right:{id:\"minecraft:brick\",components:{\"minecraft:repair_cost\":2}},front:{id:\"minecraft:brick\"}}}",
        )],
    );
    makes(&[(0, "brick", ""), (3, "brick", ""), (5, "brick", ""), (7, "brick", "")], &[]);
}

#[test]
fn arrows_take_the_potion_in_their_midst() {
    let swift = "{\"minecraft:potion_contents\":{potion:\"minecraft:long_swiftness\"}}";
    let grid = |potion: &'static str| -> Vec<Item<'static>> {
        (0..9).map(|k| if k == 4 { (k, "lingering_potion", potion) } else { (k, "arrow", "") }).collect()
    };
    makes(&grid(swift), &[("tipped_arrow*8", swift)]);
    makes(&grid(""), &[("tipped_arrow*8", "")]);
    makes(&grid("{\"!minecraft:potion_contents\":{}}"), &[("tipped_arrow*8", "{\"!minecraft:potion_contents\":{}}")]);
}

#[test]
fn a_dyed_box_keeps_its_items_and_one_of_that_color_is_not_dyed() {
    let full = "{\"minecraft:container\":[{slot:3,item:{id:\"minecraft:stone\",count:5}}]}";
    makes(&[(0, "shulker_box", full), (1, "red_dye", "")], &[("red_shulker_box", full)]);
    makes(&[(0, "red_shulker_box", full), (1, "red_dye", "")], &[]);
}

#[test]
fn a_stew_has_the_effect_of_its_flower() {
    makes(
        &[(0, "bowl", ""), (1, "red_mushroom", ""), (2, "brown_mushroom", ""), (3, "allium", "")],
        &[("suspicious_stew", "{\"minecraft:suspicious_stew_effects\":[{id:\"minecraft:fire_resistance\",duration:60}]}")],
    );
}

/// Only the world's saved maps tell how large a map is, so nothing is made up.
#[test]
fn a_map_the_world_would_have_saved_is_noted() {
    let mut sim = sim();
    let id = "{\"minecraft:map_id\":7}";
    let grid: Vec<Item> = (0..9).map(|k| if k == 4 { (k, "filled_map", id) } else { (k, "paper", "") }).collect();
    assert_eq!(craft(&mut sim, &grid), []);
    assert!(sim.notes().iter().any(|n| n.what.contains("map_extending may craft this")), "{:?}", sim.notes());
    assert_eq!(sim.notes()[0].tick, 4);
    let blank: Vec<Item> = grid.iter().map(|&(k, item, _)| (k, item, "")).collect();
    makes(&blank, &[]);
}
