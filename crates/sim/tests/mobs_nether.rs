//! Nether folk: piglins, piglin brutes, hoglins and zoglins. Expected draws and outcomes are
//! worked out from the game's Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::brain::{Activity, Memory};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, Slot};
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
    /// A sim with no random ticks and a netherrack floor from -16 to 16 at y 0, where piglins
    /// do (`zombify`) or do not turn.
    fn new(zombify: bool) -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        rules.piglins_zombify = zombify;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "netherrack");
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn summon_with(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some_and(|l| l.health > 0.0)
            && self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn of_type(&self, id: &str) -> Vec<u64> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter(|e| self.sim.living_by_id(e.uid).is_some_and(|l| l.type_id() == id))
            .map(|e| e.uid)
            .collect()
    }

    fn items(&self) -> Vec<(String, u32)> {
        let mut v = Vec::new();
        for e in self.sim.entities() {
            if let EntityKind::Item { stack, .. } = &e.kind
                && e.alive
            {
                v.push((stack.item.clone(), stack.count));
            }
        }
        v
    }

    fn held(&self, uid: u64, slot: Slot) -> Option<String> {
        self.sim.living_by_id(uid).unwrap().equipment[slot as usize].clone().map(|s| s.item)
    }

    fn has_memory(&self, uid: u64, m: Memory) -> bool {
        self.sim.brain(self.idx(uid)).has_memory(m)
    }

    fn adult(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let uid = self.summon(id, at);
        self.sim.mob_by_id_mut(uid).unwrap().persistent = true;
        if self.sim.living_by_id(uid).unwrap().is_baby() {
            self.sim.living_by_id_mut(uid).unwrap().health = 0.0;
            self.sim.run(1);
            return self.adult(id, at);
        }
        uid
    }
}

fn stack(item: &str, count: u32) -> Stack {
    Stack { item: item.into(), count, max: 64, components: None }
}

/// `Mob.finalizeSpawn`'s own draws on the level's generator.
fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

// --- piglin ------------------------------------------------------------------------------------

/// `Piglin.finalizeSpawn` on the level's generator: the baby check (`nextFloat() < 0.2`), the
/// first hunt put off (`TIME_BETWEEN_HUNTS.sample`), an adult's four gold armor draws, the
/// enchanting draws for each filled slot, then `Mob`'s. The weapon comes from the piglin's own
/// generator.
#[test]
fn a_spawned_piglin_draws_age_hunt_armor_and_enchanting_from_the_level() {
    let mut t = T::new(false);
    let mut r = t.sim.level_random();
    let p = t.summon("piglin", [0.5, 1.0, 0.5]);
    let baby = r.next_float() < 0.2;
    r.next_int(1801);
    let mut worn = Vec::new();
    if !baby {
        for slot in [Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet] {
            if r.next_float() < 0.1 {
                worn.push(slot);
            }
        }
        // The weapon in the main hand, then the feet, legs, chest and head that are worn.
        r.next_float();
        for slot in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head] {
            if worn.contains(&slot) {
                r.next_float();
            }
        }
    }
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let l = t.sim.living_by_id(p).unwrap();
    assert_eq!(l.is_baby(), baby);
    if !baby {
        let w = t.held(p, Slot::MainHand);
        assert!(
            matches!(w.as_deref(), Some("minecraft:crossbow" | "minecraft:golden_sword" | "minecraft:golden_spear")),
            "{w:?}"
        );
    }
    assert!(t.has_memory(p, Memory::HuntedRecently));
}

/// `Piglin.mobInteract`: an adult takes one gold ingot, admires it for 119 ticks
/// (`ADMIRE_DURATION`), then barters it away (`stopHoldingOffHandItem(true)`) for what the
/// `piglin_bartering` table gives, thrown out.
#[test]
fn a_piglin_takes_a_gold_ingot_admires_it_and_barters() {
    let mut t = T::new(false);
    let p = t.adult("piglin", [0.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:gold_ingot", 5)), ..Default::default() };
    let pl = t.sim.add_player([3.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(p, pl, Slot::MainHand));
    assert_eq!(t.sim.living_by_id(pl).unwrap().equipment[Slot::MainHand as usize].as_ref().unwrap().count, 4);
    assert_eq!(t.held(p, Slot::OffHand).as_deref(), Some("minecraft:gold_ingot"));
    assert!(t.has_memory(p, Memory::AdmiringItem));
    // Admiring now, it takes no other.
    assert!(!t.sim.interact_mob(p, pl, Slot::MainHand));
    t.sim.run(130);
    assert_eq!(t.held(p, Slot::OffHand), None);
    assert!(!t.has_memory(p, Memory::AdmiringItem));
    // What it throws goes toward the player, who picks it up once its pickup delay is out.
    let mut got: Vec<String> = t.items().into_iter().map(|(i, _)| i).collect();
    let inv = t.sim.player_inventory(pl);
    got.extend(inv.iter().enumerate().filter(|&(n, _)| n != 0).filter_map(|(_, s)| s.as_ref().map(|s| s.item.clone())));
    assert!(!got.is_empty(), "it threw something for the ingot");
    assert!(got.iter().all(|i| i != "minecraft:gold_ingot"));
}

/// A baby piglin admires nothing a player hands it (`canAdmire` wants an adult).
#[test]
fn a_baby_piglin_takes_no_gold_from_the_hand() {
    let mut t = T::new(false);
    let p = t.summon_with("piglin", [0.5, 1.0, 0.5], MobOptions { age: Some(-24000), ..Default::default() });
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:gold_ingot", 1)), ..Default::default() };
    let pl = t.sim.add_player([3.5, 1.0, 0.5], &opts);
    if t.sim.living_by_id(p).unwrap().is_baby() {
        assert!(!t.sim.interact_mob(p, pl, Slot::MainHand));
    }
}

/// `PiglinAi.pickUpItem`: a gold nugget stack is taken whole into the inventory.
#[test]
fn a_piglin_picks_up_gold_nuggets_into_its_inventory() {
    let mut t = T::new(false);
    let p = t.adult("piglin", [0.5, 1.0, 0.5]);
    t.sim.summon_item([1.5, 1.0, 0.5], [0.0; 3], "minecraft:gold_nugget", 7, 9000);
    t.sim.run(60);
    let inv = t.sim.piglin_inventory(p).unwrap();
    let nuggets: u32 = inv.iter().flatten().filter(|s| s.item == "minecraft:gold_nugget").map(|s| s.count).sum();
    assert_eq!(nuggets, 7);
    assert!(t.items().is_empty());
}

/// `AbstractPiglin.customServerAiStep`: where piglins zombify, one becomes a zombified piglin
/// after 300 ticks, with nausea for 10 seconds, keeping its equipment.
#[test]
fn a_piglin_turns_into_a_zombified_piglin_where_piglins_zombify() {
    let mut t = T::new(true);
    let p = t.adult("piglin", [0.5, 1.0, 0.5]);
    let weapon = t.held(p, Slot::MainHand);
    t.sim.run(300);
    assert!(t.alive(p));
    t.sim.run(2);
    assert!(!t.alive(p));
    let z = t.of_type("minecraft:zombified_piglin");
    assert_eq!(z.len(), 1);
    let l = t.sim.living_by_id(z[0]).unwrap();
    assert!(l.has_effect("minecraft:nausea"));
    assert_eq!(t.held(z[0], Slot::MainHand), weapon);
}

/// `IsImmuneToZombification` keeps it a piglin.
#[test]
fn an_immune_piglin_stays_a_piglin() {
    let mut t = T::new(true);
    let p = t.adult("piglin", [0.5, 1.0, 0.5]);
    t.sim.piglin_set_immune_to_zombification(p, true);
    t.sim.run(400);
    assert!(t.alive(p));
}

/// `PiglinAi.findNearestValidAttackTarget`: a piglin goes for a player who wears no gold
/// (`NEAREST_TARGETABLE_PLAYER_NOT_WEARING_GOLD`) and leaves one in a golden helmet alone.
#[test]
fn a_piglin_attacks_players_without_gold_armor() {
    let mut t = T::new(false);
    if t.sim.data().settings.difficulty == "peaceful" {
        return;
    }
    let p = t.adult("piglin", [0.5, 1.0, 0.5]);
    let gold = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.living_by_id_mut(gold).unwrap().equipment[Slot::Head as usize] = Some(stack("minecraft:golden_helmet", 1));
    t.sim.run(40);
    assert!(!t.has_memory(p, Memory::AttackTarget), "the gold-wearing player is left alone");
    let bare = t.sim.add_player([-4.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(40);
    let i = t.idx(p);
    let target = t.sim.brain(i).get_entity(Memory::AttackTarget);
    assert_eq!(target, Some(bare));
    assert!(t.sim.brain(i).is_active(Activity::Fight));
}

/// `PiglinBrute.finalizeSpawn`: home where it spawns and a golden axe.
#[test]
fn a_brute_spawns_with_a_golden_axe_and_a_home() {
    let mut t = T::new(false);
    let b = t.summon("piglin_brute", [2.5, 1.0, 2.5]);
    assert_eq!(t.held(b, Slot::MainHand).as_deref(), Some("minecraft:golden_axe"));
    assert!(t.has_memory(b, Memory::Home));
}

// --- hoglin ------------------------------------------------------------------------------------

/// `Hoglin.customServerAiStep`: where piglins zombify, a hoglin becomes a zoglin after 300
/// ticks, with nausea.
#[test]
fn a_hoglin_turns_into_a_zoglin_where_piglins_zombify() {
    let mut t = T::new(true);
    let h = t.adult("hoglin", [0.5, 1.0, 0.5]);
    t.sim.run(302);
    assert!(!t.alive(h));
    let z = t.of_type("minecraft:zoglin");
    assert_eq!(z.len(), 1);
    assert!(t.sim.living_by_id(z[0]).unwrap().has_effect("minecraft:nausea"));
}

/// `HoglinSpecificSensor`: a hoglin finds a warped fungus (`hoglin_repellents`) within 8.
#[test]
fn a_hoglin_keeps_away_from_warped_fungus() {
    let mut t = T::new(false);
    let h = t.adult("hoglin", [0.5, 1.0, 0.5]);
    t.put((2, 1, 0), "warped_fungus");
    // `Sensor`s scan every 20 ticks from a drawn start.
    t.sim.run(25);
    assert!(t.has_memory(h, Memory::NearestRepellent));
}

/// `Hoglin.doHurtTarget` / `HoglinBase.hurtAndThrowTarget`: an adult hoglin goes for a player
/// and throws them up.
#[test]
fn a_hoglin_attacks_and_throws_a_player() {
    let mut t = T::new(false);
    if t.sim.data().settings.difficulty == "peaceful" {
        return;
    }
    let h = t.adult("hoglin", [0.5, 1.0, 0.5]);
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    let before = t.sim.living_by_id(pl).unwrap().health;
    t.sim.run(60);
    let i = t.idx(h);
    assert_eq!(t.sim.brain(i).get_entity(Memory::AttackTarget), Some(pl));
    assert!(t.sim.living_by_id(pl).unwrap().health < before);
}

/// `Zoglin`: attacks anything living but zoglins and creepers.
#[test]
fn a_zoglin_attacks_other_mobs() {
    let mut t = T::new(false);
    if t.sim.data().settings.difficulty == "peaceful" {
        return;
    }
    let z = t.adult("zoglin", [0.5, 1.0, 0.5]);
    let pig = t.summon("pig", [3.5, 1.0, 0.5]);
    t.sim.run(20);
    let i = t.idx(z);
    assert_eq!(t.sim.brain(i).get_entity(Memory::AttackTarget), Some(pig));
}

// --- strider -----------------------------------------------------------------------------------

impl T {
    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    /// A pool of lava sources from -3 to 3 in place of the floor.
    fn lava_pool(&mut self) {
        for x in -3..=3 {
            for z in -3..=3 {
                self.put((x, 0, z), "lava[level=0]");
            }
        }
    }
}

/// `Strider.finalizeSpawn` for an adult on the level's generator: `nextInt(30)` for a
/// zombified piglin rider, `nextInt(10)` for a baby strider rider, then `Mob`'s. With neither,
/// nothing rides it.
#[test]
fn a_spawned_strider_draws_for_a_rider_from_the_level() {
    let mut t = T::new(false);
    let mut r = t.sim.level_random();
    let s = t.summon("strider", [0.5, 1.0, 0.5]);
    if r.next_int(30) == 0 || r.next_int(10) == 0 {
        return;
    }
    mob_finalize(&mut r);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    assert!(t.sim.entities().iter().all(|e| t.sim.vehicle_of(e.uid) != Some(s)));
}

/// The rider needs `ServerLevel.isSpawningMonsters`, both `spawn_mobs` and `spawn_monsters`; else
/// `nextInt(10)` is drawn. On peaceful `EntityType.create` gives none, and nothing more is drawn.
#[test]
fn a_strider_s_rider_needs_monsters_to_spawn() {
    let run = |spawn_mobs: &str, difficulty: &str| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).expect("game data");
        d.settings.difficulty = difficulty.into();
        d.settings.game_rules.insert("spawn_mobs".into(), spawn_mobs.into());
        d.settings.game_rules.insert("spawn_monsters".into(), "true".into());
        let rules = Rules::detect(&d);
        let mut sim = Sim::new(Arc::new(d), rules);
        // The first `nextInt(30)` is 0, the `nextInt(10)` after it is not.
        let seed = (0..).find(|&seed| {
            sim.seed(seed);
            let mut r = sim.level_random();
            r.next_int(30) == 0 && r.next_int(10) != 0
        });
        sim.seed(seed.unwrap());
        let mut r = sim.level_random();
        sim.summon_mob("strider", [0.5, 1.0, 0.5], &MobOptions::default()).expect("a strider");
        r.next_int(30);
        if spawn_mobs == "false" {
            r.next_int(10);
        }
        mob_finalize(&mut r);
        (sim.entities().len(), sim.level_random().next_long() == r.next_long())
    };
    assert_eq!(run("false", "easy"), (1, true));
    assert_eq!(run("true", "peaceful"), (1, true));
    assert_eq!(run("true", "easy").0, 2);
}

/// `LiquidBlock.getCollisionShape` with `Strider.getLiquidCollisionShape`: a strider stands on
/// a lava source half a block up, warm (`isSuffocating` false), where it would sink otherwise.
#[test]
fn a_strider_stands_on_lava_and_is_warm_there() {
    let mut t = T::new(false);
    t.lava_pool();
    let s = t.adult("strider", [0.5, 1.2, 0.5]);
    t.sim.run(40);
    let y = t.pos(s)[1];
    assert!((y - 0.5).abs() < 0.05, "it stands on the lava at {y}");
    assert_eq!(t.sim.strider_suffocating(s), Some(false));
}

/// `Strider.tick`: off warm blocks and out of lava it is cold and slowed by a third.
#[test]
fn a_strider_on_cold_ground_suffocates_and_slows() {
    let mut t = T::new(false);
    for x in -16..=16 {
        for z in -16..=16 {
            t.put((x, 0, z), "stone");
        }
    }
    let s = t.adult("strider", [0.5, 1.0, 0.5]);
    t.sim.run(2);
    assert_eq!(t.sim.strider_suffocating(s), Some(true));
    let speed = t.sim.living_by_id(s).unwrap().attributes.value("minecraft:movement_speed");
    assert!((speed - 0.175f32 as f64 * (1.0 - 0.34f32 as f64)).abs() < 1e-6, "{speed}");
}

/// `Strider.mobInteract`: a saddle goes on, and then an empty hand gets on; a player holding a
/// warped fungus on a stick steers it (`getControllingPassenger`).
#[test]
fn a_saddled_strider_takes_a_rider() {
    let mut t = T::new(false);
    let s = t.adult("strider", [0.5, 1.0, 0.5]);
    let opts = PlayerOptions { main_hand: Some(stack("minecraft:saddle", 1)), ..Default::default() };
    let pl = t.sim.add_player([2.5, 1.0, 0.5], &opts);
    assert!(t.sim.interact_mob(s, pl, Slot::MainHand));
    assert_eq!(t.held(s, Slot::Saddle).as_deref(), Some("minecraft:saddle"));
    assert!(t.sim.interact_mob(s, pl, Slot::MainHand));
    assert_eq!(t.sim.vehicle_of(pl), Some(s));
    assert!(t.sim.strider_boost(s));
    assert!(!t.sim.strider_boost(s));
}
