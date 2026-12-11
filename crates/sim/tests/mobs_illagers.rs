//! Illagers, the witch, the ravager, the wandering trader, golems, creepers, endermen and the
//! wither. Expected draws and timings are worked out from the game's Java (named in each test),
//! not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::EntityKind;
use rdk_sim::world::Stack;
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
    /// A sim on easy, the instance's difficulty, with no random ticks, and a stone floor with
    /// grass on top from -16 to 16 at y 0.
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

    /// The living entities of type `id`.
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

    /// The item entities holding `item`, counted by stack size.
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

    fn noted(&self, part: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(part))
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

fn stack(item: &str) -> Stack {
    Stack { item: item.into(), count: 1, max: 64, components: None }
}

/// `Pillager.finalizeSpawn` draws from the level's generator: `Mob.enchantSpawnedEquipment` for
/// the crossbow (`nextFloat() < 0.25 * specialMultiplier`), `Pillager.enchantSpawnedWeapon`'s
/// `nextInt(300)`, nothing for the four empty armor slots, then
/// `PatrollingMonster.finalizeSpawn`'s leader roll (`nextFloat() < 0.06F`, a command spawn is no
/// patrol), then `Mob.finalizeSpawn`'s `triangle(0, 0.11485)` and `nextFloat() < 0.05F`.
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

/// A seed whose leader roll comes under 0.06 makes a patrol leader with the ominous banner on its
/// head, which `setDropChance(HEAD, 2.0F)` always drops.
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

/// `RangedCrossbowAttackGoal`: a pillager targets a player, charges its crossbow and shoots;
/// an arrow flies and the crossbow is empty again.
#[test]
fn a_pillager_shoots_a_player() {
    let mut t = T::new();
    t.summon("pillager", [0.5, 1.0, 0.5]);
    t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let shot = t.run_until(400, |t| t.arrows() > 0);
    assert!(shot.is_some(), "the pillager never shot");
}

/// Illagers are allies (`AbstractIllager.considersEntityAsAlly`, `#illager_friends`), so a
/// vindicator named Johnny, which goes for any living thing, still leaves a pillager alone, but
/// goes for a cow.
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

/// A plain vindicator ignores the cow: only Johnny attacks any living thing.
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

/// `EvokerSummonSpellGoal` (priority 4) comes before the fangs: with a target and no vexes about,
/// `nextInt(8) + 1 > 0` always holds, so the first spell summons three vexes, a block up and
/// within two blocks of the evoker. The vex's own AI is not copied yet, which is noted.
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
    }
    assert!(t.noted("vex"));
}

/// `EvokerAttackSpellGoal`: further than 3 off, sixteen fangs in a line toward the target (or
/// two rings, 5 and 8, closer by); the fangs under the player bite it 8 ticks after their
/// warm-up with indirect magic (`EvokerFangs.dealDamageTo`).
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

/// `EvokerFangs` without an owner (as `/summon` makes them) bite anything on them with 6 magic
/// damage at warm-up -8, and are gone 22 ticks after the warm-up.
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

/// `IllusionerMirrorSpellGoal` (priority 4) goes first once it has a target: 1200 ticks of
/// invisibility. The blindness spell needs a local difficulty over normal, which easy never is.
/// Then it shoots arrows with its bow (`RangedBowAttackGoal`).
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

/// `Ravager.aiStep`: bumping into leaves with mob griefing on (`horizontalCollision`), it
/// breaks every leaves block within 0.2 of it (`destroyBlock(pos, true, this)`). Leaves cost it
/// nothing to path through (`setPathfindingMalus(LEAVES, 0)`), so it walks into a hedge on its
/// way to a player it sees over the top.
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

/// `Ravager.doHurtTarget` sets `attackTick` to 10, which keeps it still (`isImmobile`) for ten
/// ticks; `Ravager.aiStep` takes one off in the tick of the bite, after `serverAiStep`. It bites
/// for 12 attack damage, which easy scales to `12 / 2 + 1 = 7`.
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

/// `blockedByItem`: half the time (`nextDouble() < 0.5`) a stun of 40 ticks, after which
/// `roarTick` is 20 and at 10 it roars: 6 attack damage to the living within 4 but illagers, and
/// a shove for all but players.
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

/// `Witch.performRangedAttack`: a player 6 off (under 8, so no slowness) with 20 health (at least
/// 8) gets a splash potion of poison.
#[test]
fn a_witch_throws_poison_at_a_healthy_player() {
    let mut t = T::new();
    t.summon("witch", [0.5, 1.0, 0.5]);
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
}

/// `Witch.getDamageAfterMagicAbsorb`: `#witch_resistant_to` (magic among them) hurts it for 15%.
#[test]
fn witches_resist_magic() {
    let mut t = T::new();
    let w = t.summon_with("witch", [0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    assert!(t.sim.damage_entity(w, "magic", 10.0));
    assert!((t.health(w) - (26.0 - 10.0 * 0.15)).abs() < 1.0e-4, "{}", t.health(w));
}

/// `Witch.aiStep`: hurt, it sooner or later (`nextFloat() < 0.05F`) drinks a potion of healing:
/// 32 ticks with the potion in hand and 0.25 less speed, then 4 health back (`instant_health`).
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
    // `usingTime-- <= 0` holds on the 33rd tick after the one that started it.
    assert_eq!(done, 32);
    t.sim.run(1);
    assert!(t.health(w) >= before + 4.0 - 1.0e-4, "{} after {before}", t.health(w));
    assert_eq!(t.sim.witch_drinking(w).unwrap().1, None);
}

/// `UseItemGoal` with a potion of invisibility when it is dark outside (`isDarkOutside`): 32
/// ticks of drinking, then `PotionContents.onConsume` gives 3600 ticks of invisibility; by day
/// the milk bucket clears it again (`ClearAllStatusEffectsConsumeEffect`).
#[test]
fn a_wandering_trader_drinks_invisibility_at_night_and_milk_by_day() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    let drank = t.run_until(100, |t| t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").is_some());
    assert!(drank.is_some(), "no invisibility");
    assert_eq!(t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").unwrap().duration, 3600);
    assert_eq!(t.sim.living_by_id(w).unwrap().equipment[0], None);
    t.sim.set_clock(1000);
    let milk = t.run_until(100, |t| t.sim.living_by_id(w).unwrap().effect("minecraft:invisibility").is_none());
    assert!(milk.is_some(), "no milk");
}

/// `WanderingTrader.maybeDespawn`: the delay counts down each tick and the trader is gone when it
/// reaches 0, but not while it trades.
#[test]
fn a_wandering_trader_leaves_when_its_time_is_up() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.trader_set_despawn_delay(w, 10);
    assert!(t.sim.trader_interact(w, p));
    t.sim.run(20);
    assert_eq!(t.sim.trader_by_id(w).unwrap().despawn_delay, 10);
    assert!(t.sim.mob_by_id(w).unwrap().goals.is_running("TradeWithPlayerGoal"));
    t.sim.trader_stop_trading(w);
    t.sim.run(9);
    assert!(t.alive(w));
    t.sim.run(1);
    assert!(t.sim.living_by_id(w).is_none());
}

/// `AvoidEntityGoal(Pillager, 15)`: a trader keeps away from a pillager.
#[test]
fn a_wandering_trader_flees_pillagers() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    let w = t.summon("wandering_trader", [0.5, 1.0, 0.5]);
    t.summon_with("pillager", [-3.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.run(100);
    assert!(t.pos(w)[0] > 3.0, "{:?}", t.pos(w));
}
