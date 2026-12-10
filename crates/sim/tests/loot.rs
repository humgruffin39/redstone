//! What broken blocks drop, by their loot tables in the game data: tools, enchantments, silk
//! touch and fortune, explosions and their decay, and the block entities whose contents go with the
//! item.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, NoteKind, Rules, Sim};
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

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

struct T {
    sim: Sim,
}

impl T {
    /// A floor of bedrock at y 0, which nothing breaks.
    fn new(seed: u64) -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(seed);
        let floor = sim.data().id_of(&BlockState::parse("bedrock").unwrap()).unwrap();
        for x in -6..=6 {
            for z in -6..=6 {
                sim.put(Pos::new(x, 0, z), floor);
            }
        }
        T { sim }
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(p(at), s);
    }

    /// A full stack of `item`, with the enchantments given as `id: level` pairs.
    fn tool(&self, item: &str, enchantments: &[(&str, i32)]) -> Stack {
        let mut st = self.sim.held(item);
        if !enchantments.is_empty() {
            let levels: Vec<String> = enchantments.iter().map(|(e, l)| format!("\"minecraft:{e}\":{l}")).collect();
            st.components = Some(format!("{{\"minecraft:enchantments\":{{{}}}}}", levels.join(",")));
        }
        st
    }

    fn mine(&mut self, at: (i32, i32, i32), tool: &Stack) {
        assert!(self.sim.mine_with(p(at), Some(tool)));
    }

    /// The stacks the loot tables gave since the last call, as recorded.
    fn drops(&mut self) -> Vec<(String, u32)> {
        self.sim.take_dropped().into_iter().flat_map(|d| d.items).collect()
    }

    /// The items lying in the world, by id and count.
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

    fn stacks(&self) -> Vec<Stack> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } => Some(stack.clone()),
                _ => None,
            })
            .collect()
    }
}

fn one(id: &str, n: u32) -> Vec<(String, u32)> {
    vec![(format!("minecraft:{id}"), n)]
}

#[test]
fn stone_gives_cobblestone_to_a_pickaxe_and_itself_to_silk_touch() {
    let mut t = T::new(1);
    t.put((0, 1, 0), "stone");
    let pick = t.tool("wooden_pickaxe", &[]);
    t.mine((0, 1, 0), &pick);
    assert_eq!(t.drops(), one("cobblestone", 1));
    assert_eq!(t.items(), one("cobblestone", 1), "and the item lies in the world");

    t.put((1, 1, 0), "stone");
    let silk = t.tool("wooden_pickaxe", &[("silk_touch", 1)]);
    t.mine((1, 1, 0), &silk);
    assert_eq!(t.drops(), one("stone", 1));
}

#[test]
fn fortune_multiplies_ore_drops_by_chance_and_silk_touch_keeps_the_ore() {
    let mut counts = std::collections::BTreeSet::new();
    for seed in 0..24 {
        let mut t = T::new(seed);
        t.put((0, 1, 0), "diamond_ore");
        let pick = t.tool("iron_pickaxe", &[("fortune", 3)]);
        t.mine((0, 1, 0), &pick);
        let d = t.drops();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0, "minecraft:diamond");
        counts.insert(d[0].1);
        assert!(t.sim.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("diamond_ore drops")));
    }
    // `ore_drops` at fortune III: one to four.
    assert!(counts.iter().all(|c| (1..=4).contains(c)), "{counts:?}");
    assert!(counts.len() > 1, "{counts:?}");

    let mut t = T::new(0);
    t.put((0, 1, 0), "diamond_ore");
    let pick = t.tool("iron_pickaxe", &[]);
    t.mine((0, 1, 0), &pick);
    assert_eq!(t.drops(), one("diamond", 1));
    t.put((0, 1, 0), "diamond_ore");
    let silk = t.tool("iron_pickaxe", &[("silk_touch", 1)]);
    t.mine((0, 1, 0), &silk);
    assert_eq!(t.drops(), one("diamond_ore", 1));
}

#[test]
fn shears_keep_leaves_and_the_same_seed_gives_the_same_drops() {
    let mut t = T::new(3);
    t.put((0, 1, 0), "oak_leaves[distance=1,persistent=true,waterlogged=false]");
    let shears = t.tool("shears", &[]);
    t.mine((0, 1, 0), &shears);
    assert_eq!(t.drops(), one("oak_leaves", 1));

    let by_hand = |seed| {
        let mut t = T::new(seed);
        let mut all = Vec::new();
        for x in -5..=5 {
            t.put((x, 1, 0), "oak_leaves[distance=1,persistent=true,waterlogged=false]");
            assert!(t.sim.mine(p((x, 1, 0))));
            all.push(t.drops());
        }
        all
    };
    let a = by_hand(5);
    assert_eq!(a, by_hand(5));
    for d in a.iter().flatten() {
        assert!(["minecraft:oak_sapling", "minecraft:stick", "minecraft:apple"].contains(&d.0.as_str()), "{d:?}");
    }
}

#[test]
fn snow_gives_a_snowball_a_layer_only_to_an_entity() {
    let mut t = T::new(1);
    t.put((0, 1, 0), "snow[layers=3]");
    let shovel = t.tool("wooden_shovel", &[]);
    t.mine((0, 1, 0), &shovel);
    assert_eq!(t.drops(), one("snowball", 3));

    // With the block under it gone, it breaks by its shape update, with no entity, and
    // `entity_properties` fails.
    t.put((2, 1, 0), "dirt");
    t.put((2, 2, 0), "snow[layers=1]");
    assert!(t.sim.mine(p((2, 1, 0))));
    let dropped: Vec<_> = t.sim.take_dropped().into_iter().filter(|d| d.state.starts_with("snow")).collect();
    assert_eq!(dropped.len(), 1, "it broke");
    assert!(dropped[0].items.is_empty(), "{dropped:?}");
}

#[test]
fn a_tnt_explosion_drops_every_block_merged_into_stacks_of_sixteen() {
    let mut t = T::new(2);
    for x in -2..=2 {
        for y in 1..=4 {
            for z in -2..=2 {
                t.put((x, y, z), "dirt");
            }
        }
    }
    t.put((0, 2, 0), "air");
    t.sim.summon_tnt([0.5, 2.0, 0.5], [0.0, 0.0, 0.0], 1, 1);
    t.sim.run(1);
    let dropped = t.sim.take_dropped();
    let broken = dropped.len();
    let given: u32 = dropped.iter().flat_map(|d| d.items.iter()).map(|i| i.1).sum();
    assert!(broken > 20, "{broken} blocks broke");
    // `tnt_explosion_drop_decay` is off by default, so TNT gives no explosion radius to the loot
    // tables, and every block drops.
    assert_eq!(given as usize, broken);
    let lying: u32 = t.items().iter().filter(|i| i.0 == "minecraft:dirt").map(|i| i.1).sum();
    assert_eq!(lying, given, "every drop lies in the world");
    assert!(t.items().iter().all(|i| i.1 <= 16), "{:?}", t.items());
}

#[test]
fn a_shulker_box_takes_its_items_with_it() {
    let mut t = T::new(1);
    t.put((0, 1, 0), "shulker_box[facing=up]");
    let tag = from_snbt(r#"{Items:[{Slot:3b,id:"minecraft:diamond",count:5}]}"#).unwrap();
    t.sim.load_block_entity(p((0, 1, 0)), tag);
    let pick = t.tool("wooden_pickaxe", &[]);
    t.mine((0, 1, 0), &pick);
    let stacks = t.stacks();
    assert_eq!(stacks.len(), 1);
    assert_eq!(stacks[0].item, "minecraft:shulker_box");
    let comps = from_snbt(stacks[0].components.as_deref().expect("the contents")).unwrap();
    let Nbt::Compound(m) = comps else { panic!() };
    let Some(Nbt::List(slots)) = m.get("minecraft:container") else { panic!("{m:?}") };
    assert_eq!(slots.len(), 1);

    // An empty one is a plain shulker box.
    t.put((1, 1, 0), "shulker_box[facing=up]");
    t.sim.load_block_entity(p((1, 1, 0)), Nbt::Compound(Default::default()));
    t.mine((1, 1, 0), &pick);
    let plain = t.stacks().into_iter().filter(|s| s.components.is_none()).count();
    assert_eq!(plain, 1);
}
