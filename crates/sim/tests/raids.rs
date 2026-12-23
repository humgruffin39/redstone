//! Raids: the bad omen that starts one, its countdown and waves, where they come from, how it
//! ends, and what bells and villagers make of it. Expected draws, counts and timings are worked
//! out from the game's Java (named in each test), not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::brain::Activity;
use rdk_sim::{
    Dimension, EntityKind, LegacyRandom, LivingOptions, MobOptions, PlayerOptions, PoiType, RaidStatus, Rules, Sim, SpawnReason,
};
use std::sync::{Arc, OnceLock};

fn data(difficulty: &str, raids: bool) -> Arc<GameData> {
    static TEXT: OnceLock<String> = OnceLock::new();
    let text = TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    });
    let mut d = GameData::from_json(text).expect("game data");
    d.settings.difficulty = difficulty.into();
    d.settings.game_rules.insert("raids".into(), raids.to_string());
    Arc::new(d)
}

/// Where the village's one claimed bed is, and with it the raid's center.
const BED: Pos = Pos { x: 0, y: 1, z: 0 };

struct T {
    sim: Sim,
    player: u64,
}

impl T {
    /// A stone floor from -16 to 16 at y 0 with a claimed bed in the middle, and a creative
    /// player next to it.
    fn new(difficulty: &str) -> T {
        T::with(data(difficulty, true))
    }

    fn with(data: Arc<GameData>) -> T {
        T::in_dimension(data, Dimension::Overworld)
    }

    fn in_dimension(data: Arc<GameData>, dimension: Dimension) -> T {
        let mut rules = Rules::detect(&data);
        rules.set_dimension(&data, dimension);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim, player: 0 };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put(Pos::new(x, 0, z), "stone");
            }
        }
        t.put(BED, "red_bed[facing=north,part=head,occupied=false]");
        t.put(Pos::new(0, 1, 1), "red_bed[facing=north,part=foot,occupied=false]");
        assert_eq!(t.sim.poi_take(|k| k == PoiType::Home, |_, _, _| true, BED, 4), Some(BED));
        t.player = t.sim.add_player([3.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
        t
    }

    fn put(&mut self, at: Pos, text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(at, s);
    }

    /// Sets a block with its updates.
    fn set(&mut self, at: Pos, text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.set(at, s);
    }

    fn duration(&self, effect: &str) -> Option<i32> {
        self.sim.living_by_id(self.player).unwrap().effect(effect).map(|e| e.duration)
    }

    /// Runs until the raid of a bad omen of `amplifier` is there.
    fn start(&mut self, amplifier: i32) {
        self.sim.add_effect(self.player, "bad_omen", 120000, amplifier);
        self.sim.run(601);
        assert!(self.sim.raid_at(BED).is_some(), "no raid");
    }

    fn raid(&self) -> &rdk_sim::Raid {
        self.sim.raid_at(BED).expect("a raid")
    }

    /// Runs until wave `n` is out.
    fn wave(&mut self, n: i32) {
        for _ in 0..700 {
            if self.raid().groups_spawned == n {
                return;
            }
            self.sim.run(1);
        }
        panic!("wave {n} never came: {:?}", self.raid());
    }

    /// The types of the raiders in the raid, sorted.
    fn types(&self) -> Vec<String> {
        let mut ids: Vec<String> =
            self.raid().raiders().iter().map(|&u| self.sim.living_by_id(u).unwrap().id.clone()).collect();
        ids.sort();
        ids
    }

    fn count(&self, id: &str) -> i32 {
        self.types().iter().filter(|t| *t == id).count() as i32
    }

    /// The player kills every raider.
    fn kill_all(&mut self) {
        for u in self.raid().raiders() {
            self.sim.damage_entity_by(u, "minecraft:player_attack", 1000.0, self.player);
        }
        assert_eq!(self.raid().raiders_alive(), 0);
    }
}

/// The level of `enchantment` in an item's components.
fn level(components: &str, enchantment: &str) -> i32 {
    let rest = components.split_once(enchantment).expect("the enchantment").1;
    let digits: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    digits.parse().expect("a level")
}

fn head(sim: &Sim, uid: u64) -> Option<String> {
    sim.living_by_id(uid)?.equipment[rdk_sim::Slot::Head as usize].as_ref().map(|s| s.item.clone())
}

/// `BadOmenMobEffect` adds the raid omen while `LivingEntity.tickEffects` walks the effect map:
/// removing the bad omen then throws, so it goes only on the next tick, which refreshes the raid
/// omen's 600 ticks. `RaidOmenMobEffect` acts with one tick left.
#[test]
fn a_bad_omen_in_a_village_becomes_a_raid() {
    let mut t = T::new("easy");
    t.sim.add_effect(t.player, "bad_omen", 120000, 0);
    t.sim.run(1);
    assert_eq!((t.duration("minecraft:bad_omen"), t.duration("minecraft:raid_omen")), (Some(120000), Some(600)));
    t.sim.run(1);
    assert_eq!((t.duration("minecraft:bad_omen"), t.duration("minecraft:raid_omen")), (None, Some(599)));
    t.sim.run(598);
    assert_eq!(t.duration("minecraft:raid_omen"), Some(1));
    assert!(t.sim.raid_at(BED).is_none());
    t.sim.run(1);
    assert_eq!(t.duration("minecraft:raid_omen"), None);
    let r = t.raid();
    assert_eq!((r.center, r.raid_omen_level, r.num_groups, r.cooldown, r.started), (BED, 1, 3, 300, false));
}

/// Away from any village, for a spectator, on peaceful or with the game rule off, no raid comes.
#[test]
fn no_raid_without_a_village_or_a_say() {
    let mut t = T::new("easy");
    t.sim.move_player(t.player, [200.5, 1.0, 0.5]);
    t.sim.add_effect(t.player, "bad_omen", 1000, 0);
    t.sim.run(3);
    assert_eq!((t.duration("minecraft:bad_omen"), t.duration("minecraft:raid_omen")), (Some(997), None));

    let mut t = T::new("easy");
    let watcher = t.sim.add_player([3.5, 1.0, 0.5], &PlayerOptions { spectator: true, ..Default::default() });
    t.sim.add_effect(watcher, "bad_omen", 1000, 0);
    t.sim.run(3);
    assert!(t.sim.living_by_id(watcher).unwrap().effect("minecraft:raid_omen").is_none());

    let mut t = T::new("peaceful");
    t.sim.add_effect(t.player, "bad_omen", 1000, 0);
    t.sim.run(3);
    assert_eq!(t.duration("minecraft:raid_omen"), None);

    let mut t = T::with(data("easy", false));
    t.sim.add_effect(t.player, "bad_omen", 1000, 0);
    t.sim.run(620);
    assert!(t.duration("minecraft:raid_omen").is_none() && t.duration("minecraft:bad_omen").is_none());
    assert!(t.sim.raid_at(BED).is_none());
}

/// `Mth.cos` and `Mth.sin`: a table of 65536.
fn cos(x: f64) -> f32 {
    let i = ((x.abs() * 10430.378350470453 + 16384.0 + 0.5) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}
fn sin(x: f64) -> f32 {
    let i = ((x * 10430.378350470453 + 0.5) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}

/// `Raid.findRandomSpawnPos(level, 8)` on this floor: a try off the floor meets y -64, which is
/// 65 below the center (in range) but has no ground, and the bed is no place either.
fn find(r: &mut LegacyRandom, cooldown: i32) -> Option<Pos> {
    let seconds = cooldown / 20;
    let far = 0.22f32 * seconds as f32 - 0.24f32;
    let start = r.next_float() * (std::f64::consts::PI * 2.0) as f32;
    for i in 0..8 {
        let a = (start + std::f32::consts::PI * i as f32 / 8.0) as f64;
        let x = (cos(a) * 32.0 * far).floor() as i32 + r.next_int(3) * far.floor() as i32;
        let z = (sin(a) * 32.0 * far).floor() as i32 + r.next_int(3) * far.floor() as i32;
        let bed = x == 0 && (z == 0 || z == 1);
        if x.abs() <= 16 && z.abs() <= 16 && !bed && seconds <= 7 {
            return Some(Pos::new(x, 1, z));
        }
    }
    None
}

/// The countdown looks for a place every fifth tick until it finds one, and the first wave comes
/// there with the 300th tick: on easy 4 pillagers, with up to one more pillager and vindicator,
/// each drawn as `nextInt(nextInt(2) + 1)`.
#[test]
fn the_first_wave_comes_where_and_as_large_as_drawn() {
    let mut t = T::new("easy");
    t.start(0);
    let mut random = t.raid().random();
    let mut place = None;
    for cooldown in (1..=300).rev() {
        assert_eq!((t.raid().cooldown, t.raid().groups_spawned), (cooldown, 0));
        if place.is_none() && cooldown % 5 == 0 {
            place = find(&mut random, cooldown);
        }
        t.sim.run(1);
        if cooldown > 1 {
            assert_eq!(t.raid().wave_spawn_pos, place, "at {cooldown}");
        }
    }
    let mut extra = || {
        let most = random.next_int(2);
        if most > 0 { random.next_int(most + 1) } else { 0 }
    };
    let (vindicators, pillagers) = (extra(), 4 + extra());
    assert_eq!(t.raid().groups_spawned, 1);
    assert_eq!((t.count("minecraft:vindicator"), t.count("minecraft:pillager")), (vindicators, pillagers));
    // The horn's seed is the last draw.
    random.next_long();
    assert_eq!(t.raid().random().next_long(), random.next_long());
    let place = place.expect("a place");
    for u in t.raid().raiders() {
        let e = t.sim.entities().iter().find(|e| e.uid == u).unwrap();
        // They fell a tick or so from a block above the place, pushing each other.
        assert!((e.pos[0] - place.x as f64 - 0.5).abs() < 2.0 && (e.pos[2] - place.z as f64 - 0.5).abs() < 2.0);
        let r = t.sim.raider_by_id(u).unwrap();
        assert!(r.can_join_raid && r.wave == 1 && r.raid.is_some());
    }
    // `setLeader`: one raider wears the banner.
    let leader = t.raid().leader(1).expect("a leader");
    let banners: Vec<u64> = t.raid().raiders().into_iter().filter(|&u| head(&t.sim, u).is_some()).collect();
    assert_eq!(banners, [leader]);
    assert_eq!(head(&t.sim, leader).as_deref(), Some("minecraft:white_banner"));
    assert!(t.sim.raider_by_id(leader).unwrap().patrol_leader);
    // `applyRaidBuffs` gives a vindicator its axe; every pillager has a crossbow.
    for u in t.raid().raiders() {
        let hand = t.sim.living_by_id(u).unwrap().equipment[0].as_ref().map(|s| s.item.as_str());
        assert!(matches!(hand, Some("minecraft:iron_axe" | "minecraft:crossbow")), "{hand:?}");
    }
}

/// A raid on easy has three waves; the player who kills them is a hero 40 ticks after the last:
/// `postRaidTicks` already counts the tick that spawns it, which looked for raiders before.
#[test]
fn killing_every_wave_wins_the_raid() {
    let mut t = T::new("easy");
    t.start(0);
    t.wave(1);
    t.kill_all();
    // One tick sets the cooldown to 300, and 300 more run it down.
    t.sim.run(1);
    assert_eq!((t.raid().cooldown, t.raid().is_between_waves()), (300, true));
    t.sim.run(299);
    assert_eq!(t.raid().groups_spawned, 1);
    t.sim.run(1);
    assert_eq!(t.raid().groups_spawned, 2);
    // `spawnsPerWaveBeforeBonus[2]`: 2 vindicators and 3 pillagers.
    assert!((2..=3).contains(&t.count("minecraft:vindicator")) && (3..=4).contains(&t.count("minecraft:pillager")));
    t.kill_all();
    t.wave(3);
    assert_eq!(t.count("minecraft:ravager"), 1);
    assert_eq!(t.count("minecraft:witch") + t.count("minecraft:evoker"), 0);
    t.kill_all();
    t.sim.run(39);
    assert_eq!(t.raid().status, RaidStatus::Ongoing);
    assert_eq!(t.duration("minecraft:hero_of_the_village"), None);
    t.sim.run(1);
    assert_eq!(t.raid().status, RaidStatus::Victory);
    let e = t.sim.living_by_id(t.player).unwrap().effect("minecraft:hero_of_the_village").cloned().unwrap();
    assert_eq!((e.amplifier, e.ambient, e.visible, e.show_icon), (0, false, false, true));
    // Given in the level's tick, it has had the player's one.
    assert_eq!(e.duration, 47999);
    // 600 ticks of celebration, then it stops and the next tick drops it.
    t.sim.run(599);
    assert!(t.sim.raid_at(BED).is_some());
    t.sim.run(1);
    assert!(t.sim.raid_at(BED).is_none());
}

/// With an omen level over 1 a bonus wave follows, of the last wave's size (`numGroups`' column)
/// on normal with up to 1 ravager more; waves 5 and up put pillagers on ravagers' backs.
#[test]
fn a_higher_omen_brings_a_bonus_wave_and_riders() {
    let mut t = T::new("normal");
    t.start(4);
    assert_eq!((t.raid().raid_omen_level, t.raid().num_groups, t.raid().enchant_odds()), (5, 5, 0.75));
    for n in 1..=5 {
        t.wave(n);
        if n == 4 {
            assert_eq!(t.count("minecraft:witch"), 3);
        }
        if n == 5 {
            // Column 5: 4 vindicators, an evoker, 4 pillagers, no witch (one may come extra) and
            // a ravager, ridden by one more pillager.
            assert!((4..=5).contains(&t.count("minecraft:vindicator")));
            assert_eq!((t.count("minecraft:evoker"), t.count("minecraft:ravager")), (1, 1));
            assert!((5..=6).contains(&t.count("minecraft:pillager")));
            assert!(t.count("minecraft:witch") <= 1);
            let ravager = t.raid().raiders().into_iter().find(|&u| t.sim.living_by_id(u).unwrap().id == "minecraft:ravager");
            let riders = t.sim.passengers_of(ravager.unwrap());
            assert_eq!(riders.len(), 1);
            assert_eq!(t.sim.living_by_id(riders[0]).unwrap().id, "minecraft:pillager");
        }
        t.kill_all();
    }
    t.wave(6);
    // Column 5 again, with one more ravager at most; no wave 6 has riders.
    assert!((4..=5).contains(&t.count("minecraft:vindicator")) && (4..=5).contains(&t.count("minecraft:pillager")));
    assert_eq!(t.count("minecraft:evoker"), 1);
    assert!((1..=2).contains(&t.count("minecraft:ravager")) && t.count("minecraft:witch") <= 1);
    assert!(t.raid().raiders().iter().all(|&u| t.sim.passengers_of(u).is_empty()));
    // Past wave 5 the enchanted axes have sharpness 2 and the crossbows quick charge 2.
    let (mut enchanted, mut quick) = (0, 0);
    for u in t.raid().raiders() {
        let l = t.sim.living_by_id(u).unwrap();
        if l.id == "minecraft:vindicator" {
            let axe = l.equipment[0].clone().expect("an axe");
            if let Some(c) = axe.components.filter(|c| c.contains("sharpness")) {
                assert_eq!(level(&c, "sharpness"), 2, "{c}");
                enchanted += 1;
            }
        }
        if l.id == "minecraft:pillager" {
            let bow = l.equipment[0].clone().expect("a crossbow");
            if let Some(c) = bow.components.filter(|c| c.contains("quick_charge")) {
                assert_eq!(level(&c, "quick_charge"), 2, "{c}");
                quick += 1;
            }
        }
    }
    assert!(enchanted > 0, "at odds of 3 in 4 none of four or more axes is enchanted");
    assert!(quick > 0, "at odds of 3 in 4 none of four or more crossbows is enchanted");
    t.kill_all();
    t.sim.run(41);
    assert_eq!(t.raid().status, RaidStatus::Victory);
    let e = t.sim.living_by_id(t.player).unwrap().effect("minecraft:hero_of_the_village").cloned().unwrap();
    assert_eq!(e.amplifier, 4);
}

/// With the village gone a raid that has not begun stops; one that has is lost, and its raiders
/// celebrate.
#[test]
fn losing_the_village_ends_the_raid() {
    let mut t = T::new("easy");
    t.start(0);
    t.sim.run(1);
    t.put(BED, "air");
    t.sim.run(1);
    assert!(t.sim.raid_at(BED).is_none());

    let mut t = T::new("easy");
    t.start(0);
    t.wave(1);
    let raiders = t.raid().raiders();
    t.put(BED, "air");
    t.sim.run(1);
    assert_eq!(t.raid().status, RaidStatus::Loss);
    // Those on their way to a bed finish that first.
    let cheer = |t: &T| raiders.iter().any(|&u| t.sim.raider_by_id(u).is_some_and(|r| r.celebrating));
    for _ in 0..400 {
        if cheer(&t) {
            break;
        }
        t.sim.run(1);
    }
    assert!(cheer(&t));
    // Only from here do they jump, one tick in 25 of the goal's.
    let mut jumped = false;
    for _ in 0..100 {
        t.sim.run(1);
        jumped |= raiders.iter().any(|&u| t.sim.entities().iter().any(|e| e.uid == u && e.vel[1] > 0.3));
    }
    assert!(jumped, "nobody jumped");
}

/// `Raider.aiStep`: a pillager about joins the raid on a multiple of 20 of the game time, in the
/// wave last spawned, and a raider with a raid is never far enough away to go.
#[test]
fn a_raider_nearby_joins() {
    let mut t = T::new("easy");
    t.start(0);
    let opts = MobOptions { reason: Some(SpawnReason::Command), no_ai: true, ..Default::default() };
    let p = t.sim.summon_mob("pillager", [10.5, 1.0, 10.5], &opts).unwrap();
    while !t.sim.game_time().is_multiple_of(20) {
        assert!(t.sim.raider_by_id(p).unwrap().raid.is_none());
        t.sim.run(1);
    }
    let r = t.sim.raider_by_id(p).unwrap();
    assert!(r.raid.is_some() && r.wave == 0);
    assert_eq!(t.raid().raiders(), [p]);
    // With a raider alive the countdown stands still.
    let cooldown = t.raid().cooldown;
    t.sim.run(10);
    assert_eq!(t.raid().cooldown, cooldown);
    t.sim.damage_entity(p, "minecraft:generic_kill", 1000.0);
    assert_eq!(t.raid().raiders_alive(), 0);
}

/// `ObtainRaidLeaderBannerGoal`: with the leader dead, another raider fetches the banner it
/// dropped and leads.
#[test]
fn a_raider_takes_up_the_fallen_banner() {
    let mut t = T::new("easy");
    t.start(0);
    t.wave(1);
    // Let them land and spread out.
    t.sim.run(5);
    let leader = t.raid().leader(1).unwrap();
    t.sim.damage_entity(leader, "minecraft:generic_kill", 1000.0);
    assert_eq!(t.raid().leader(1), None);
    for _ in 0..400 {
        t.sim.run(1);
        if t.raid().leader(1).is_some() {
            break;
        }
    }
    let next = t.raid().leader(1).expect("a new leader");
    assert_ne!(next, leader);
    assert_eq!(head(&t.sim, next).as_deref(), Some("minecraft:white_banner"));
    assert!(t.sim.raider_by_id(next).unwrap().patrol_leader);
    let left = t.sim.entities().iter().any(|e| {
        e.alive && matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:white_banner")
    });
    assert!(!left, "the banner still lies about");
}

/// The pillager's loot table gives an ominous bottle for a captain (`RaiderPredicate` with
/// `has_raid` false), so not for one in a raid.
#[test]
fn a_captain_drops_an_ominous_bottle_outside_a_raid() {
    let bottles = |sim: &Sim| {
        let ominous = |e: &&rdk_sim::Entity| {
            matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:ominous_bottle")
        };
        sim.entities().iter().filter(ominous).count()
    };
    let mut t = T::new("easy");
    // Every spawn draws 0.06 for the lead: some of 200 have it.
    let mut captains = 0;
    for _ in 0..200 {
        let p = t.sim.summon_mob("pillager", [10.5, 1.0, 10.5], &MobOptions::default()).unwrap();
        let captain = t.sim.raider_by_id(p).unwrap().patrol_leader;
        let before = bottles(&t.sim);
        t.sim.damage_entity(p, "minecraft:generic_kill", 1000.0);
        assert_eq!(bottles(&t.sim) - before, captain as usize);
        captains += captain as i32;
    }
    assert!(captains > 0);
    let mut t = T::new("easy");
    t.start(0);
    t.wave(1);
    let leader = t.raid().leader(1).unwrap();
    let id = t.sim.living_by_id(leader).unwrap().id.clone();
    t.sim.damage_entity(leader, "minecraft:generic_kill", 1000.0);
    assert_eq!(bottles(&t.sim), 0, "{id}");
}

/// `BellBlockEntity`: rung, it resonates from its fifth tick with a raider within 32, and makes
/// raiders glow when 40 more ticks are counted, on the 45th.
#[test]
fn a_bell_makes_raiders_glow() {
    let mut t = T::new("easy");
    let bell = Pos::new(-4, 1, 0);
    t.put(bell, "bell[attachment=floor,facing=north,powered=false]");
    let still = MobOptions { no_ai: true, ..Default::default() };
    let p = t.sim.summon_mob("pillager", [10.5, 1.0, 10.5], &still).unwrap();
    let cow = t.sim.summon_mob("cow", [8.5, 1.0, 10.5], &still).unwrap();
    // A signal rings it.
    t.set(Pos::new(-5, 1, 0), "redstone_block");
    let glows = |t: &T, u| t.sim.living_by_id(u).unwrap().has_effect("minecraft:glowing");
    let mut at = None;
    for n in 1..=60 {
        t.sim.run(1);
        if glows(&t, p) {
            at = Some(n);
            break;
        }
    }
    assert_eq!(at, Some(45));
    assert!(!glows(&t, cow));
}

/// `SetRaidStatus` puts a villager in `PRE_RAID` until a wave is out and in `RAID` while one is;
/// `ResetRaidStatus` lets it go back once the raid is gone. A bell sends it to hide only with no
/// raid about (`ReactToBell`).
#[test]
fn villagers_follow_the_raid() {
    let mut t = T::new("easy");
    let v = t.sim.summon_mob("villager", [-10.5, 1.0, -10.5], &MobOptions::default()).unwrap();
    let default = |t: &T| {
        let i = t.sim.entity_index(v).expect("the villager");
        t.sim.brain(i).default_activity()
    };
    t.start(0);
    assert_eq!(default(&t), Activity::Idle);
    // One tick in 20 looks: 200 ticks without a look are 1 in 28000.
    t.sim.run(200);
    assert_eq!(default(&t), Activity::PreRaid);
    t.put(Pos::new(-4, 1, 0), "bell[attachment=floor,facing=north,powered=false]");
    t.set(Pos::new(-5, 1, 0), "redstone_block");
    t.sim.run(2);
    let i = t.sim.entity_index(v).unwrap();
    assert!(!t.sim.brain(i).is_active(Activity::Hide));
    // Kept away from the raiders so none of them kills it.
    for x in -13..=-8 {
        for z in -13..=-8 {
            for y in 1..=3 {
                if x == -13 || x == -8 || z == -13 || z == -8 || y == 3 {
                    t.put(Pos::new(x, y, z), "stone");
                }
            }
        }
    }
    t.wave(1);
    t.sim.run(200);
    assert_eq!(default(&t), Activity::Raid);

    // The raid stops with the village gone, and the villager idles again.
    let mut t = T::new("easy");
    let v = t.sim.summon_mob("villager", [-10.5, 1.0, -10.5], &MobOptions::default()).unwrap();
    t.start(0);
    t.sim.run(200);
    let i = t.sim.entity_index(v).unwrap();
    assert_eq!(t.sim.brain(i).default_activity(), Activity::PreRaid);
    t.put(BED, "air");
    t.sim.run(200);
    assert!(t.sim.raid_at(BED).is_none());
    let i = t.sim.entity_index(v).unwrap();
    assert_eq!(t.sim.brain(i).default_activity(), Activity::Idle);

    let mut t = T::new("easy");
    let v = t.sim.summon_mob("villager", [-10.5, 1.0, -10.5], &MobOptions::default()).unwrap();
    t.put(Pos::new(-4, 1, 0), "bell[attachment=floor,facing=north,powered=false]");
    t.set(Pos::new(-5, 1, 0), "redstone_block");
    t.sim.run(2);
    let i = t.sim.entity_index(v).unwrap();
    assert!(t.sim.brain(i).is_active(Activity::Hide));
}

/// `CelebrateVillagersSurvivedRaid`: under the open sky a villager lets off rockets of its own
/// after a won raid, one tick in 200 for up to 600.
#[test]
fn villagers_celebrate_a_won_raid() {
    let mut t = T::new("easy");
    let v = t.sim.summon_mob("villager", [-10.5, 1.0, -10.5], &MobOptions::default()).unwrap();
    t.start(0);
    for n in 1..=3 {
        t.wave(n);
        t.kill_all();
    }
    t.sim.run(40);
    assert_eq!(t.raid().status, RaidStatus::Victory);
    let mut rockets = std::collections::BTreeSet::new();
    for _ in 0..599 {
        t.sim.run(1);
        for e in t.sim.entities() {
            if let EntityKind::Firework { stack, at_angle, .. } = &e.kind {
                assert!(!at_angle && stack.components.as_ref().is_some_and(|c| c.contains("burst")));
                rockets.insert(e.uid);
            }
        }
    }
    assert!(!rockets.is_empty() && rockets.len() < 15, "{} rockets", rockets.len());
    assert!(t.sim.living_by_id(v).is_some());
}

/// `Villager.playCelebrateSound` is `makeSound`, which asks `getVoicePitch` before `playSound`
/// minds the silence: a silent villager draws as much as any.
#[test]
fn a_silent_villager_draws_its_cheers_too() {
    let randoms = |silent: bool| {
        let mut t = T::new("easy");
        let living = LivingOptions { silent, ..Default::default() };
        let v = t.sim.summon_mob("villager", [-10.5, 1.0, -10.5], &MobOptions { living, ..Default::default() }).unwrap();
        t.start(0);
        for n in 1..=3 {
            t.wave(n);
            t.kill_all();
        }
        t.sim.run(40);
        assert_eq!(t.raid().status, RaidStatus::Victory);
        let before = t.sim.entity_random(v).unwrap().next_long();
        t.sim.run(500);
        (before, t.sim.entity_random(v).unwrap().next_long())
    };
    assert_eq!(randoms(false), randoms(true));
}

/// `Raid.moveRaidCenterToNearbyVillageSection`: with its bed gone but another two sections west,
/// the raid goes on from the middle of the nearest section beside that one.
#[test]
fn a_raid_moves_to_what_is_left_of_the_village() {
    let mut t = T::new("easy");
    t.start(0);
    let bed = Pos::new(-20, 1, 0);
    t.put(bed, "red_bed[facing=north,part=head,occupied=false]");
    assert_eq!(t.sim.poi_take(|k| k == PoiType::Home, |_, _, _| true, bed, 4), Some(bed));
    t.sim.run(1);
    assert_eq!(t.raid().center, BED);
    t.put(BED, "air");
    t.sim.run(1);
    // Of the sections beside the bed's, x -1, y 0 and z 0 or -1 are the nearest, z -1 first.
    assert_eq!((t.raid().center, t.raid().status), (Pos::new(-8, 8, -8), RaidStatus::Ongoing));
}

/// `Raids.createOrExtendRaid` asks `CAN_START_RAID`, which `DimensionTypes` turns off in the
/// Nether: the raid omen runs out and nothing comes. In the End a raid does.
#[test]
fn no_raid_starts_in_the_nether() {
    for (dimension, raided) in [(Dimension::TheNether, false), (Dimension::TheEnd, true)] {
        let mut t = T::in_dimension(data("easy", true), dimension);
        t.sim.add_effect(t.player, "bad_omen", 120000, 0);
        t.sim.run(600);
        assert_eq!(t.duration("minecraft:raid_omen"), Some(1));
        t.sim.run(1);
        assert_eq!(t.sim.raid_at(BED).is_some(), raided, "{dimension:?}");
    }
}
