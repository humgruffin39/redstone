//! What a player's click does to a mob before and in its `mobInteract`: shears, spawn eggs and
//! creeper igniters; and mob heads that hide a player.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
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

impl T {
    /// A stone floor from -16 to 16 at y 0.
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn still(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    /// A player holding `count` of `item`.
    fn player(&mut self, item: &str, count: u32, max: u32) -> u64 {
        let held = Stack { item: format!("minecraft:{item}"), count, max, components: None };
        self.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(held), ..Default::default() })
    }

    fn click(&mut self, mob: u64, player: u64) -> bool {
        self.sim.interact_mob(mob, player, Slot::MainHand)
    }

    fn held(&self, player: u64) -> Option<Stack> {
        self.sim.living_by_id(player).unwrap().item(Slot::MainHand).cloned()
    }

    /// The wear of what the player holds, from its `minecraft:damage`.
    fn wear(&self, player: u64) -> i32 {
        let c = self.held(player).expect("a tool").components.unwrap_or_default();
        let Some(k) = c.find("damage") else { return 0 };
        c[k..].chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap()
    }

    fn of_type(&self, id: &str) -> usize {
        let id = format!("minecraft:{id}");
        self.sim.entities().iter().filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == id)).count()
    }

    fn items(&self, id: &str) -> u32 {
        let id = format!("minecraft:{id}");
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive && stack.item == id => Some(stack.count),
                _ => None,
            })
            .sum()
    }
}

/// `Sheep.mobInteract`, `SnowGolem.mobInteract` and `Bogged.mobInteract`: shears take what the mob
/// grows and wear by one (`hurtAndBreak(1, ...)`); a shorn one gives nothing and wears nothing.
#[test]
fn shears_in_the_hand_shear_and_wear() {
    for (mob, item) in [("sheep", "white_wool"), ("snow_golem", "carved_pumpkin"), ("bogged", "")] {
        let mut t = T::new();
        let m = t.still(mob, [0.5, 1.0, 0.5]);
        let p = t.player("shears", 1, 1);
        assert!(t.click(m, p), "{mob}");
        assert_eq!(t.wear(p), 1, "{mob}");
        if !item.is_empty() {
            assert!(t.items(item) > 0, "{mob}");
        }
        // A sheep still consumes the click.
        assert_eq!(t.click(m, p), mob == "sheep", "{mob}");
        assert_eq!(t.wear(p), 1, "{mob}");
    }
}

/// `Mob.attemptToShearEquipment`: shears take a horse's saddle off once nobody rides it, and wear.
#[test]
fn shears_take_a_saddle_off() {
    let mut t = T::new();
    let h = t.still("horse", [0.5, 1.0, 0.5]);
    let saddle = Stack { item: "minecraft:saddle".into(), count: 1, max: 1, components: None };
    t.sim.living_by_id_mut(h).unwrap().equipment[Slot::Saddle as usize] = Some(saddle);
    let rider = t.still("chicken", [0.5, 3.0, 0.5]);
    assert!(t.sim.start_riding(rider, h));
    let p = t.player("shears", 1, 1);
    t.click(h, p);
    assert!(t.sim.living_by_id(h).unwrap().item(Slot::Saddle).is_some());
    t.sim.stop_riding(rider);
    assert!(t.click(h, p));
    assert!(t.sim.living_by_id(h).unwrap().item(Slot::Saddle).is_none());
    assert_eq!((t.items("saddle"), t.wear(p)), (1, 1));
}

/// `Mob.attemptToShearEquipment`: only a piece in the slot it is made for comes off, and
/// `AbstractVillager.canShearEquipment` lets nothing go.
#[test]
fn shears_take_only_what_is_worn_as_it_should_be() {
    for (mob, slot, item, taken) in [
        ("horse", Slot::Saddle, "saddle", true),
        ("horse", Slot::Body, "saddle", false),
        ("horse", Slot::Body, "iron_horse_armor", true),
        ("horse", Slot::Saddle, "iron_horse_armor", false),
        ("wandering_trader", Slot::Saddle, "saddle", false),
    ] {
        let mut t = T::new();
        let m = t.still(mob, [0.5, 1.0, 0.5]);
        let worn = Stack { item: format!("minecraft:{item}"), count: 1, max: 1, components: None };
        t.sim.living_by_id_mut(m).unwrap().equipment[slot as usize] = Some(worn);
        let p = t.player("shears", 1, 1);
        t.click(m, p);
        assert_eq!(t.sim.living_by_id(m).unwrap().item(slot).is_none(), taken, "{item} as {slot:?} on a {mob}");
        assert_eq!((t.items(item), t.wear(p)), if taken { (1, 1) } else { (0, 0) });
    }
}

/// `SpawnEggItem.spawnOffspringFromSpawnEgg`: an egg of its own type gives the mob a baby where
/// it stands; an egg of another type does nothing to it.
#[test]
fn a_spawn_egg_gives_a_mob_a_baby() {
    for mob in ["cow", "zombie"] {
        let mut t = T::new();
        let m = t.still(mob, [0.5, 1.0, 0.5]);
        let p = t.player(&format!("{mob}_spawn_egg"), 2, 64);
        assert!(t.click(m, p), "{mob}");
        let id = format!("minecraft:{mob}");
        let babies: Vec<[f64; 3]> = t
            .sim
            .entities()
            .iter()
            .filter(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == id && l.is_baby()))
            .map(|e| e.pos)
            .collect();
        assert_eq!(babies, vec![[0.5, 1.0, 0.5]], "{mob}");
        assert_eq!(t.held(p).unwrap().count, 1);
    }
    // A spider has no young, and a pig's egg is not a cow's.
    for (mob, egg) in [("spider", "spider_spawn_egg"), ("cow", "pig_spawn_egg")] {
        let mut t = T::new();
        let m = t.still(mob, [0.5, 1.0, 0.5]);
        let p = t.player(egg, 1, 64);
        assert!(!t.click(m, p), "{mob}");
        assert_eq!(t.held(p).unwrap().count, 1);
        assert_eq!(t.of_type(mob), 1);
    }
}

/// `Creeper.mobInteract`: flint and steel wears by one, a fire charge is used up, and the creeper
/// blows up 30 ticks on.
#[test]
fn igniters_light_a_creeper() {
    for (item, max) in [("flint_and_steel", 1), ("fire_charge", 64)] {
        let mut t = T::new();
        let opts = MobOptions { reason: None, ..Default::default() };
        let c = t.sim.summon_mob("creeper", [0.5, 1.0, 0.5], &opts).unwrap();
        let p = t.player(item, 1, max);
        assert!(t.click(c, p), "{item}");
        if item == "fire_charge" {
            assert_eq!(t.held(p), None);
        } else {
            assert_eq!(t.wear(p), 1);
        }
        t.sim.run(32);
        assert!(t.sim.entity_index(c).is_none(), "{item}");
    }
}

/// `Player.interactOn` puts the held count back for a creative player, whose fire charge is not
/// used up.
#[test]
fn a_creative_player_keeps_the_fire_charge() {
    for count in [1, 5] {
        let mut t = T::new();
        let c = t.still("creeper", [0.5, 1.0, 0.5]);
        let held = Stack { item: "minecraft:fire_charge".into(), count, max: 64, components: None };
        let opts = PlayerOptions { creative: true, main_hand: Some(held), ..Default::default() };
        let p = t.sim.add_player([2.5, 1.0, 0.5], &opts);
        assert!(t.click(c, p));
        assert_eq!(t.held(p).map(|s| s.count), Some(count));
    }
}

/// `LivingEntity.getVisibilityPercent`: a zombie sees who wears a zombie head only half as far;
/// a skeleton is not fooled.
#[test]
fn a_zombie_head_halves_how_far_zombies_see() {
    let mut t = T::new();
    let z = t.still("zombie", [0.5, 1.0, 0.5]);
    let s = t.still("skeleton", [1.5, 1.0, 0.5]);
    let p = t.player("stick", 1, 64);
    let see = |t: &T, by: u64| {
        t.sim.visibility_percent(t.sim.entity_index(p).unwrap(), Some(t.sim.entity_index(by).unwrap()))
    };
    assert_eq!(see(&t, z), 1.0);
    let head = Stack { item: "minecraft:zombie_head".into(), count: 1, max: 64, components: None };
    t.sim.living_by_id_mut(p).unwrap().equipment[Slot::Head as usize] = Some(head);
    assert_eq!(see(&t, z), 0.5);
    assert_eq!(see(&t, s), 1.0);
}

/// `ItemUtils.createFilledResult`: milking with one bucket of several puts the milk in the
/// inventory.
#[test]
fn milk_goes_into_the_inventory() {
    let mut t = T::new();
    let c = t.still("cow", [0.5, 1.0, 0.5]);
    let p = t.player("bucket", 3, 16);
    assert!(t.click(c, p));
    assert_eq!(t.held(p).unwrap().count, 2);
    let i = t.sim.entity_index(p).unwrap();
    let inventory = &t.sim.player_state(i).unwrap().inventory;
    assert!(inventory.items.iter().flatten().any(|s| s.item == "minecraft:milk_bucket"));
}

/// `NameTagItem.interactLivingEntity`: a tag with no name does nothing; one with a name is used up
/// and keeps the mob (`setPersistenceRequired`), and makes a vindicator named Johnny hunt a cow
/// (`VindicatorJohnnyAttackGoal`).
#[test]
fn a_name_tag_keeps_a_mob_and_makes_a_johnny() {
    for (name, johnny) in [(None, false), (Some("\"Bob\""), false), (Some("\"Johnny\""), true), (Some("{text:\"Johnny\"}"), true)] {
        let mut t = T::new();
        let v = t.still("vindicator", [0.5, 1.0, 0.5]);
        let components = name.map(|n| format!("{{\"minecraft:custom_name\":{n}}}"));
        let held = Stack { item: "minecraft:name_tag".into(), count: 2, max: 64, components };
        let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(held), ..Default::default() });
        assert_eq!(t.click(v, p), name.is_some(), "{name:?}");
        assert_eq!(t.held(p).unwrap().count, if name.is_some() { 1 } else { 2 }, "{name:?}");
        let i = t.sim.entity_index(v).unwrap();
        assert_eq!(t.sim.mob_by_id(v).unwrap().persistent, name.is_some(), "{name:?}");
        assert_eq!(t.sim.raider(i).unwrap().johnny, johnny, "{name:?}");
    }
}
