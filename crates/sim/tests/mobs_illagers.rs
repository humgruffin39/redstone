use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::EntityKind;
use rdk_sim::{LegacyRandom, MobOptions, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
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

    fn block(&self, at: (i32, i32, i32)) -> String {
        let s = self.sim.get(Pos::new(at.0, at.1, at.2));
        self.sim.data().block_of(s).id.clone()
    }

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn summon_with(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some_and(|l| l.health > 0.0)
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("the entity").health
    }

    fn living(&self, id: &str) -> Vec<u64> {
        let of = |e: &&rdk_sim::Entity| matches!(&e.kind, EntityKind::Living(l) if l.id == id);
        self.sim.entities().iter().filter(of).map(|e| e.uid).collect()
    }

    fn count(&self, f: impl Fn(&EntityKind) -> bool) -> usize {
        self.sim.entities().iter().filter(|e| f(&e.kind)).count()
    }

    fn arrows(&self) -> usize {
        self.count(|k| matches!(k, EntityKind::Arrow { .. }))
    }

    fn items(&self, item: &str) -> u32 {
        let mut n = 0;
        for e in self.sim.entities() {
            if let EntityKind::Item { stack, .. } = &e.kind
                && stack.item == item
            {
                n += stack.count;
            }
        }
        n
    }

    fn run_until(&mut self, max: u32, mut f: impl FnMut(&T) -> bool) -> Option<u32> {
        for tick in 0..max {
            self.sim.run(1);
            if f(self) {
                return Some(tick);
            }
        }
        None
    }
}

/// `Pillager.finalizeSpawn` draws `nextFloat()` in `Mob.enchantSpawnedEquipment` for the crossbow,
/// then `nextInt(300)` in `Pillager.enchantSpawnedWeapon`, and nothing for the empty armour slots.
/// `PatrollingMonster.finalizeSpawn` then draws the leader roll, and `Mob` draws last.
#[test]
fn summoning_a_pillager_draws_from_the_level() {
    let mut t = T::new();
    t.sim.seed_level_random(7);
    let mut r = LegacyRandom::new(7);
    let p = t.summon("pillager", [0.5, 1.0, 0.5]);
    r.next_float();
    r.next_int(300);
    let leader = r.next_float() < 0.06;
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let l = t.sim.living_by_id(p).unwrap();
    assert_eq!(l.equipment[0].as_ref().map(|s| s.item.as_str()), Some("minecraft:crossbow"));
    assert_eq!(t.sim.raider_by_id(p).unwrap().patrol_leader, leader);
}

/// The leader roll is the third draw. `setDropChance(HEAD, 2.0F)` always drops the banner.
#[test]
fn a_patrol_leader_wears_the_ominous_banner() {
    let mut found = false;
    for seed in 0..200 {
        let mut r = LegacyRandom::new(seed);
        r.next_float();
        r.next_int(300);
        if r.next_float() >= 0.06 {
            continue;
        }
        let mut t = T::new();
        t.sim.seed_level_random(seed);
        let p = t.summon("pillager", [0.5, 1.0, 0.5]);
        assert!(t.sim.raider_by_id(p).unwrap().patrol_leader);
        let head = t.sim.living_by_id(p).unwrap().equipment[5].clone();
        assert_eq!(head.map(|s| s.item), Some("minecraft:white_banner".to_string()));
        assert!(t.sim.damage_entity(p, "generic_kill", 1000.0));
        t.sim.run(1);
        assert_eq!(t.items("minecraft:white_banner"), 1);
        found = true;
        break;
    }
    assert!(found);
}

/// `RangedCrossbowAttackGoal`.
#[test]
fn a_pillager_shoots_a_player() {
    let mut t = T::new();
    t.summon("pillager", [0.5, 1.0, 0.5]);
    t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let shot = t.run_until(400, |t| t.arrows() > 0);
    assert!(shot.is_some(), "the pillager never shot");
}

/// `AbstractIllager.considersEntityAsAlly` with `#illager_friends`.
#[test]
fn johnny_attacks_anything_but_illagers() {
    let mut t = T::new();
    let v = t.summon("vindicator", [0.5, 1.0, 0.5]);
    let p = t.summon("pillager", [3.5, 1.0, 0.5]);
    t.sim.vindicator_name_johnny(v);
    t.sim.run(100);
    assert_ne!(t.sim.mob_by_id(v).unwrap().target, Some(p));
    let cow = t.summon("cow", [-3.5, 1.0, 0.5]);
    let hit = t.run_until(400, |t| !t.alive(cow) || t.health(cow) < 10.0);
    assert!(hit.is_some(), "Johnny left the cow alone");
}

#[test]
fn a_vindicator_leaves_cows_alone() {
    let mut t = T::new();
    let v = t.summon("vindicator", [0.5, 1.0, 0.5]);
    let cow = t.summon("cow", [3.5, 1.0, 0.5]);
    t.sim.run(200);
    assert_eq!(t.sim.mob_by_id(v).unwrap().target, None);
    assert_eq!(t.health(cow), 10.0);
    let axe = t.sim.living_by_id(v).unwrap().equipment[0].clone();
    assert_eq!(axe.map(|s| s.item), Some("minecraft:iron_axe".to_string()));
}

fn fangs(t: &T) -> usize {
    t.count(|k| matches!(k, EntityKind::EvokerFangs { .. }))
}

/// `EvokerSummonSpellGoal` comes before the fangs, and without vexes `nextInt(8) + 1 > 0` always
/// holds. Each vex appears a block up and within two blocks of the evoker, and lives `20 * (30 +
/// nextInt(90))` ticks.
#[test]
fn an_evoker_summons_vexes_first() {
    let mut t = T::new();
    let e = t.summon("evoker", [0.5, 1.0, 0.5]);
    t.sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    let summoned = t.run_until(200, |t| !t.living("minecraft:vex").is_empty());
    assert!(summoned.is_some(), "no vexes");
    assert_eq!(fangs(&t), 0);
    let vexes = t.living("minecraft:vex");
    assert_eq!(vexes.len(), 3);
    let at = t.pos(e);
    for v in vexes {
        let p = t.pos(v);
        assert!((p[0] - at[0]).abs() < 3.0 && (p[2] - at[2]).abs() < 3.0, "{p:?}");
        let s = t.sim.vex_state(v).unwrap();
        assert_eq!(s.owner, Some(e));
        let origin = s.bound_origin.expect("an origin");
        assert!((origin.x as f64 + 0.5 - p[0]).abs() < 0.5 && (origin.z as f64 + 0.5 - p[2]).abs() < 0.5);
        assert_eq!(origin.y, 2);
        // The vex may have had its first tick.
        let life = s.limited_life_ticks;
        assert!(s.has_limited_life && (599..=2380).contains(&life) && (life % 20 == 0 || life % 20 == 19), "{life}");
        let (i, j) = (t.sim.entity_index(e).unwrap(), t.sim.entity_index(v).unwrap());
        assert!(t.sim.is_allied_to(i, j));
    }
    let stray = t.summon("vex", [8.5, 1.0, 8.5]);
    let (i, j) = (t.sim.entity_index(e).unwrap(), t.sim.entity_index(stray).unwrap());
    assert!(!t.sim.is_allied_to(i, j), "a vex of nobody's is no ally");
}

/// `EvokerAttackSpellGoal` makes a line of sixteen fangs, or two rings of 5 and 8 when the target
/// is within 3 blocks. `EvokerFangs.dealDamageTo` bites 8 ticks after the warm-up.
#[test]
fn evoker_fangs_bite_the_target() {
    let mut t = T::new();
    t.summon("evoker", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let cast = t.run_until(400, |t| fangs(t) > 0);
    assert!(cast.is_some(), "no fangs");
    let n = fangs(&t);
    assert!(n == 16 || n == 13, "{n} fangs");
    let bitten = t.run_until(60, |t| t.health(p) < 20.0);
    assert!(bitten.is_some(), "the fangs missed");
}

/// `EvokerFangs` without an owner deal 6 magic damage at warm-up -8, and disappear 22 ticks after
/// the warm-up.
#[test]
fn unowned_fangs_bite_with_magic() {
    let mut t = T::new();
    let cow = t.summon("cow", [0.5, 1.0, 0.5]);
    let f = t.sim.summon_evoker_fangs([0.5, 1.0, 0.5], 0);
    t.sim.run(7);
    assert_eq!(t.health(cow), 10.0);
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
    t.sim.run(14);
    assert!(t.sim.entities().iter().any(|e| e.uid == f));
    t.sim.run(1);
    assert!(!t.sim.entities().iter().any(|e| e.uid == f));
}

/// `IllusionerMirrorSpellGoal` comes first. The blindness spell needs a local difficulty above
/// normal, which easy never has.
#[test]
fn an_illusioner_turns_invisible_and_shoots() {
    let mut t = T::new();
    let ill = t.summon("illusioner", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions::default());
    let hidden = t.run_until(200, |t| t.sim.living_by_id(ill).unwrap().effect("minecraft:invisibility").is_some());
    assert!(hidden.is_some(), "no mirror spell");
    let shot = t.run_until(400, |t| t.arrows() > 0);
    assert!(shot.is_some(), "no arrow");
    assert!(t.sim.living_by_id(p).unwrap().effect("minecraft:blindness").is_none());
}

/// `Ravager.aiStep` breaks leaves within 0.2 of it on a `horizontalCollision`.
/// `setPathfindingMalus(LEAVES, 0)` lets it walk into the hedge on its way to the player, whom it
/// sees over the top.
#[test]
fn a_ravager_tramples_leaves() {
    let mut t = T::new();
    for z in -16..=16 {
        for y in 1..=2 {
            t.put((3, y, z), "oak_leaves[distance=1,persistent=true,waterlogged=false]");
        }
    }
    for y in 1..=3 {
        t.put((7, y, 0), "stone");
    }
    t.summon("ravager", [0.5, 1.0, 0.5]);
    t.sim.add_player([7.5, 4.0, 0.5], &PlayerOptions::default());
    let broke = t.run_until(400, |t| (-16..=16).any(|z| t.block((3, 1, z)) != "minecraft:oak_leaves"));
    assert!(broke.is_some(), "the leaves stand");
    assert_eq!(t.items("minecraft:oak_leaves"), 0, "leaves drop nothing without shears");
}

/// `CropBlock.entityInside`.
#[test]
fn a_ravager_tramples_crops() {
    let mut t = T::new();
    t.put((0, 0, 0), "farmland[moisture=7]");
    t.put((0, 1, 0), "wheat[age=7]");
    t.put((4, 0, 0), "farmland[moisture=7]");
    t.put((4, 1, 0), "wheat[age=7]");
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    t.summon_with("ravager", [0.5, 1.0, 0.5], opts.clone());
    t.summon_with("zombie", [4.5, 1.0, 0.5], opts);
    t.sim.run(2);
    assert_eq!(t.block((0, 1, 0)), "minecraft:air");
    assert!(t.items("minecraft:wheat") >= 1);
    assert_eq!(t.block((4, 1, 0)), "minecraft:wheat");
}

/// `Ravager.doHurtTarget` sets `attackTick` to 10, and `Ravager.aiStep` takes one off in the same
/// tick. Easy scales the 12 attack damage to `12 / 2 + 1 = 7`.
#[test]
fn a_ravager_bites_and_stands_still() {
    let mut t = T::new();
    let r = t.summon("ravager", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    let bit = t.run_until(400, |t| t.health(p) < 20.0);
    assert!(bit.is_some(), "no bite");
    assert_eq!(t.health(p), 13.0);
    assert_eq!(t.sim.ravager_ticks(r).unwrap().0, 9);
}

/// `blockedByItem` stuns for 40 ticks if `nextDouble() < 0.5`. `roarTick` then starts at 20, and at
/// 10 the roar deals 6 damage to the living within 4 blocks, except illagers.
#[test]
fn a_stunned_ravager_roars() {
    let mut seed = None;
    for s in 0..64u64 {
        let mut t = T::new();
        t.sim.seed(s);
        let r = t.summon_with("ravager", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
        let p = t.summon_with("pillager", [2.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
        t.sim.ravager_blocked_by_item(r, p);
        if t.sim.ravager_ticks(r).unwrap().1 == 40 {
            seed = Some(s);
            break;
        }
    }
    let seed = seed.expect("no seed stuns");
    let mut t = T::new();
    t.sim.seed(seed);
    let r = t.summon_with("ravager", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let p = t.summon_with("pillager", [2.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.ravager_blocked_by_item(r, p);
    assert_eq!(t.sim.ravager_ticks(r).unwrap().1, 40);
    let cow = t.summon_with("cow", [-2.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.run(40);
    assert_eq!(t.sim.ravager_ticks(r).unwrap(), (0, 0, 20));
    t.sim.run(9);
    assert_eq!(t.health(cow), 10.0);
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
    assert_eq!(t.health(p), 24.0);
}

/// `Witch.performRangedAttack`: poison needs a target with at least 8 health, and slowness comes
/// first only from 8 blocks away.
#[test]
fn a_witch_throws_poison_at_a_healthy_player() {
    let mut t = T::new();
    let w = t.summon("witch", [0.5, 1.0, 0.5]);
    t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let potion = |t: &T| {
        t.sim.entities().iter().find_map(|e| match &e.kind {
            EntityKind::Thrown { stack, .. } if stack.item == "minecraft:splash_potion" => stack.components.clone(),
            _ => None,
        })
    };
    let thrown = t.run_until(400, |t| potion(t).is_some());
    assert!(thrown.is_some(), "no potion");
    assert!(potion(&t).unwrap().contains("minecraft:poison"), "{:?}", potion(&t));
    // `new ThrownSplashPotion(level, witch, stack)`.
    let thrown = |e: &&rdk_sim::Entity| matches!(&e.kind, EntityKind::Thrown { .. });
    let uid = t.sim.entities().iter().find(thrown).unwrap().uid;
    assert_eq!(t.sim.owner_of(uid), Some(w));
}

/// `Witch.getDamageAfterMagicAbsorb` takes 15% of `#witch_resistant_to`, which includes magic.
#[test]
fn witches_resist_magic() {
    let mut t = T::new();
    let w = t.summon_with("witch", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    assert!(t.sim.damage_entity(w, "magic", 10.0));
    assert!((t.health(w) - (26.0 - 10.0 * 0.15)).abs() < 1.0e-4, "{}", t.health(w));
}

/// `Witch.aiStep` starts to drink if `nextFloat() < 0.05F`. After 32 ticks `instant_health` heals
/// 4.
#[test]
fn a_hurt_witch_drinks_healing() {
    let mut t = T::new();
    let w = t.summon("witch", [0.5, 1.0, 0.5]);
    assert!(t.sim.damage_entity(w, "generic", 10.0));
    let start = t.run_until(2000, |t| t.sim.witch_drinking(w).unwrap().0);
    assert!(start.is_some(), "no drink");
    let (_, held) = t.sim.witch_drinking(w).unwrap();
    assert!(held.unwrap().components.unwrap().contains("minecraft:healing"));
    let before = t.health(w);
    let done = t.run_until(40, |t| !t.sim.witch_drinking(w).unwrap().0).expect("still drinking");
    // `usingTime-- <= 0` holds on the 33rd tick after the one that started the drink.
    assert_eq!(done, 32);
    t.sim.run(1);
    assert!(t.health(w) >= before + 4.0 - 1.0e-4, "{} after {before}", t.health(w));
    assert_eq!(t.sim.witch_drinking(w).unwrap().1, None);
}

/// `Witch.aiStep` uses `setItemSlot`. A potion is not equippable, so `LivingEntity.onEquipItem`
/// sends an `unequip` event (frequency 4) at the start and at the end of the drink.
#[test]
fn a_sensor_hears_a_witch_take_and_put_away_its_potion() {
    let mut t = T::new();
    // The sensor faces north, so its input is on the south side.
    t.put((3, 1, 0), "calibrated_sculk_sensor[facing=north]");
    t.put((3, 1, 1), "target[power=4]");
    let active = |t: &T| {
        let s = t.sim.get(Pos::new(3, 1, 0));
        t.sim.data().get(s, "sculk_sensor_phase") == Some("active")
    };
    let w = t.summon("witch", [0.5, 1.0, 0.5]);
    t.sim.run(2);
    assert!(t.sim.damage_entity(w, "generic", 10.0));
    let start = t.run_until(2000, |t| t.sim.witch_drinking(w).unwrap().0);
    assert!(start.is_some(), "no drink");
    assert!(!active(&t));
    assert!(t.run_until(20, active).is_some(), "the start is not heard");
    // `ACTIVE_TICKS` is 10 and the cooldown another 10, which end before the 33rd tick.
    assert!(t.run_until(32, |t| !t.sim.witch_drinking(w).unwrap().0).is_some(), "still drinking");
    assert!(!active(&t));
    assert!(t.run_until(20, active).is_some(), "the end is not heard");
}

/// `UseItemGoal` depends on `isDarkOutside`. The potion takes 32 ticks and gives 3600 ticks of
/// invisibility, and milk has `ClearAllStatusEffectsConsumeEffect`.
#[test]
fn a_wandering_trader_drinks_invisibility_at_night_and_milk_by_day() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    let drank = t.run_until(100, |t| t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").is_some());
    assert!(drank.is_some(), "no invisibility");
    assert_eq!(t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").unwrap().duration, 3600);
    // The goal takes the empty bottle away.
    t.sim.run(2);
    assert_eq!(t.sim.living_by_id(w).unwrap().equipment[0], None);
    t.sim.set_clock(1000);
    let milk = t.run_until(100, |t| t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").is_none());
    assert!(milk.is_some(), "no milk");
}

/// A drink that ends in a tick in which the goals run in full, by the entity's id, is followed by
/// another, as the trader is not yet invisible. Otherwise its hand keeps the bottle for a tick.
#[test]
fn a_wandering_trader_keeps_the_bottle_or_drinks_again() {
    let mut held = Vec::new();
    for uids in 0..2 {
        let mut t = T::new();
        t.sim.set_clock(18000);
        for k in 0..uids {
            t.sim.summon_item([12.5, 1.0, 12.5], [0.0; 3], "minecraft:dirt", 1, 900_000 + k);
        }
        let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
        let mut runs: Vec<(Option<String>, i32)> = Vec::new();
        for _ in 0..80 {
            t.sim.run(1);
            let now = t.sim.living_by_id(w).unwrap().equipment[0].clone().map(|s| s.item);
            match runs.last_mut() {
                Some((item, n)) if *item == now => *n += 1,
                _ => runs.push((now, 1)),
            }
        }
        held.push(runs);
    }
    held.sort_by_key(Vec::len);
    let some = |item: &str, n: i32| (Some(format!("minecraft:{item}")), n);
    assert_eq!(held, [vec![some("potion", 64), (None, 16)], vec![some("potion", 32), some("glass_bottle", 1), (None, 47)]]);
}

/// `WanderingTrader.maybeDespawn` does not count down while it trades.
#[test]
fn a_wandering_trader_leaves_when_its_time_is_up() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.trader_set_despawn_delay(w, 10);
    assert!(t.sim.trader_interact(w, p));
    // `updateTrades` adds 2 offers that the trader buys for emeralds, then 2 uncommon and 5 common
    // ones.
    let offers = t.sim.trader_offers(w);
    assert_eq!(offers.len(), 9);
    assert!(offers[..2].iter().all(|o| o.result.item == "minecraft:emerald"), "{offers:?}");
    t.sim.run(20);
    assert_eq!(t.sim.trader_by_id(w).unwrap().despawn_delay, 10);
    assert!(t.sim.mob_by_id(w).unwrap().goals.is_running("TradeWithPlayerGoal"));
    t.sim.trader_stop_trading(w);
    t.sim.run(9);
    assert!(t.alive(w));
    t.sim.run(1);
    assert!(t.sim.living_by_id(w).is_none());
}

/// `AvoidEntityGoal(Pillager, 15)`.
#[test]
fn a_wandering_trader_flees_pillagers() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    t.summon_with("pillager", [-3.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.run(100);
    assert!(t.pos(w)[0] > 3.0, "{:?}", t.pos(w));
}

/// `CarvedPumpkinBlock.trySpawnGolem`.
#[test]
fn a_pumpkin_on_iron_blocks_makes_an_iron_golem() {
    let mut t = T::new();
    for at in [(0, 1, 0), (0, 2, 0), (-1, 2, 0), (1, 2, 0)] {
        t.put(at, "iron_block");
    }
    let s = t.s("carved_pumpkin[facing=south]");
    t.sim.place(Pos::new(0, 3, 0), s).expect("placeable");
    let golems = t.living("minecraft:iron_golem");
    assert_eq!(golems.len(), 1);
    assert_eq!(t.pos(golems[0]), [0.5, 1.05, 0.5]);
    assert!(t.sim.golem_by_id(golems[0]).unwrap().player_created);
    for y in 1..=3 {
        assert_eq!(t.block((0, y, 0)), "minecraft:air");
    }
}

/// `IronGolem.mobInteract` heals 25.
#[test]
fn an_iron_ingot_repairs_an_iron_golem() {
    let mut t = T::new();
    let g = t.summon_with("iron_golem", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    assert!(!t.sim.iron_golem_repair(g));
    assert!(t.sim.damage_entity(g, "generic", 60.0));
    assert_eq!(t.health(g), 40.0);
    // `getCrackiness`: 40 of 100 is under 0.5, so it is medium (2).
    assert_eq!(t.sim.iron_golem_crackiness(g), Some(2));
    assert!(t.sim.iron_golem_repair(g));
    assert_eq!(t.health(g), 65.0);
}

/// `NearestAttackableTargetGoal` of the golem takes enemies, but no creeper.
#[test]
fn an_iron_golem_attacks_a_zombie_but_not_a_creeper() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let g = t.summon("iron_golem", [0.5, 1.0, 0.5]);
    let c = t.summon_with("creeper", [-3.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let z = t.summon_with("zombie", [3.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let hit = t.run_until(400, |t| !t.alive(z) || t.health(z) < 20.0);
    assert!(hit.is_some(), "the golem left the zombie alone");
    assert_ne!(t.sim.mob_by_id(g).unwrap().target, Some(c));
    assert_eq!(t.health(c), 20.0);
}

/// `SnowGolem.aiStep` and `shear`.
#[test]
fn a_snow_golem_leaves_snow_and_can_be_sheared() {
    let mut t = T::new();
    let g = t.summon("snow_golem", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    assert_eq!(t.block((0, 1, 0)), "minecraft:snow");
    assert!(t.sim.shear_mob(g, None, None));
    assert!(!t.sim.golem_by_id(g).unwrap().pumpkin);
    assert_eq!(t.items("minecraft:carved_pumpkin"), 1);
    assert!(!t.sim.shear_mob(g, None, None));
}

/// `SnowGolem.performRangedAttack`.
#[test]
fn a_snow_golem_throws_snowballs() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    t.summon("snow_golem", [0.5, 1.0, 0.5]);
    t.summon_with("zombie", [6.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let snowball = |k: &EntityKind| matches!(k, EntityKind::Thrown { stack, .. } if stack.item == "minecraft:snowball");
    let thrown = t.run_until(200, |t| t.count(snowball) > 0);
    assert!(thrown.is_some(), "no snowball");
}

/// `SwellGoal` and `Creeper.tick`: `maxSwell` is 30 ticks.
#[test]
fn a_creeper_explodes_next_to_a_player() {
    let mut t = T::new();
    let c = t.summon("creeper", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    let swelling = t.run_until(100, |t| t.sim.creeper_by_id(c).is_some_and(|k| k.swell > 0));
    assert!(swelling.is_some(), "it never swelled");
    let gone = t.run_until(40, |t| t.sim.living_by_id(c).is_none());
    // The first tick of swelling was seen above, so 29 more ticks reach 30, counted here from 0.
    assert_eq!(gone, Some(28));
    assert!(t.health(p) < 20.0);
}

/// `Creeper.thunderHit`.
#[test]
fn lightning_charges_a_creeper() {
    let mut t = T::new();
    let c = t.summon_with("creeper", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    assert!(!t.sim.creeper_by_id(c).unwrap().powered);
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(2);
    assert!(t.sim.creeper_by_id(c).unwrap().powered);
}

/// `Creeper.mobInteract` calls `ignite`, and the creeper then swells for 30 ticks without a target.
#[test]
fn an_ignited_creeper_explodes() {
    let mut t = T::new();
    let c = t.summon("creeper", [0.5, 1.0, 0.5]);
    assert!(t.sim.creeper_ignite(c));
    let gone = t.run_until(40, |t| t.sim.living_by_id(c).is_none());
    assert_eq!(gone, Some(29));
}

/// `EndermanTakeBlockGoal` takes a `#enderman_holdable` block within 2 blocks across, from its feet
/// up.
#[test]
fn an_enderman_picks_up_dirt() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    for x in -1..=1 {
        for z in -1..=1 {
            if (x, z) != (0, 0) {
                t.put((x, 1, z), "dirt");
                t.put((x, 2, z), "dirt");
            }
        }
    }
    let e = t.summon("enderman", [0.5, 1.0, 0.5]);
    let took = t.run_until(400, |t| t.sim.enderman_by_id(e).unwrap().carried.is_some());
    assert!(took.is_some(), "it took nothing");
    let carried = t.sim.enderman_by_id(e).unwrap().carried.unwrap();
    assert_eq!(t.sim.data().block_of(carried).id, "minecraft:dirt");
    let mut dirt = 0;
    for x in -1..=1 {
        for y in 1..=2 {
            for z in -1..=1 {
                if t.block((x, y, z)) == "minecraft:dirt" {
                    dirt += 1;
                }
            }
        }
    }
    assert_eq!(dirt, 15);
}

/// `Enderman.hurtServer`.
#[test]
fn an_enderman_dodges_projectiles() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let e = t.summon_with("enderman", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    assert!(!t.sim.damage_entity(e, "arrow", 5.0));
    assert_eq!(t.health(e), 40.0);
    assert_ne!(t.pos(e), [0.5, 1.0, 0.5]);
}

/// `Enderman.isSensitiveToWater`: the `drown` damage is 1.
#[test]
fn water_hurts_an_enderman() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    t.put((0, 1, 0), "water[level=0]");
    let e = t.summon_with("enderman", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.run(1);
    assert_eq!(t.health(e), 39.0);
}

/// `EndermanLookForPlayerGoal` uses `isBeingStaredBy`, and waits for `adjustedTickDelay(5)`.
#[test]
fn an_enderman_turns_on_a_player_who_stares() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let e = t.summon("enderman", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([0.5, 1.0, -4.5], &PlayerOptions::default());
    // Along +z (yaw 0) and up at the enderman's eyes, at 2.55 against the player's 1.62.
    let dy = 2.55f64 - 1.62;
    let x_rot = -(dy / 5.0).atan().to_degrees() as f32;
    let l = t.sim.living_by_id_mut(p).unwrap();
    l.y_rot = 0.0;
    l.x_rot = x_rot;
    let angry = t.run_until(40, |t| t.sim.mob_by_id(e).unwrap().target == Some(p));
    assert!(angry.is_some(), "it never turned on the player");
    assert!(t.sim.enderman_by_id(e).unwrap().creepy);
}

/// `WitherSkullBlock.checkSpawn` calls `makeInvulnerable`: 220 ticks from a third of 300 health.
/// The wither heals 10 every 10 ticks, and then explodes with a power of 7.
#[test]
fn a_built_wither_charges_and_bursts() {
    let mut t = T::new();
    for at in [(0, 1, 0), (0, 2, 0), (-1, 2, 0), (1, 2, 0)] {
        t.put(at, "soul_sand");
    }
    t.put((-1, 3, 0), "wither_skeleton_skull[rotation=0]");
    t.put((0, 3, 0), "wither_skeleton_skull[rotation=0]");
    let s = t.s("wither_skeleton_skull[rotation=0]");
    t.sim.place(Pos::new(1, 3, 0), s).expect("placeable");
    let withers = t.living("minecraft:wither");
    assert_eq!(withers.len(), 1);
    let w = withers[0];
    assert_eq!(t.sim.wither_by_id(w).unwrap().invulnerable_ticks, 220);
    assert_eq!(t.health(w), 100.0);
    assert!(!t.sim.damage_entity(w, "generic", 5.0));
    t.sim.run(100);
    assert!(t.health(w) > 100.0);
    let burst = t.run_until(200, |t| t.sim.wither_by_id(w).unwrap().invulnerable_ticks == 0);
    assert!(burst.is_some());
    assert_eq!(t.block((0, 0, 0)), "minecraft:air");
    assert!(t.sim.damage_entity(w, "generic", 5.0));
}

