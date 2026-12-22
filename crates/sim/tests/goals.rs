//! The shared goals of `net.minecraft.world.entity.ai.goal`, on a pig (whose AI is not copied, so
//! its selectors hold only what a test adds). Expected draws and outcomes are worked out from the
//! game's Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::goal::Goal;
use rdk_sim::mob::goals::{
    AvoidEntityGoal, EatBlockGoal, FollowFlockLeaderGoal, FollowOwnerGoal, MeleeAttackGoal,
    NearestHealableRaiderTargetGoal, RandomStrollGoal, RemoveBlockGoal, SitWhenOrderedToGoal,
};
use rdk_sim::mob::sensing::EntityFilter;
use rdk_sim::{LegacyRandom, MobOptions, PlayerOptions, Rules, Sim};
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
    /// A sim with no random ticks and a stone floor with grass on top from -16 to 16 at y 0.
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

    fn pig(&mut self, at: [f64; 3], opts: MobOptions) -> u64 {
        let pig = self.sim.summon_mob("pig", at, &opts).expect("a pig");
        // A stand-in mob: the pig's own goals are taken away, leaving only the test's.
        let m = self.sim.mob_by_id_mut(pig).unwrap();
        m.goals = Default::default();
        m.targets = Default::default();
        pig
    }

    fn index(&self, uid: u64) -> usize {
        self.sim.entities().iter().position(|e| e.uid == uid).expect("the entity")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities()[self.index(uid)].pos
    }

    fn dist(&self, a: u64, b: u64) -> f64 {
        let (p, q) = (self.pos(a), self.pos(b));
        ((p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
    }
}

/// `EatBlockGoal.canUse`: `nextInt(adjustedTickDelay(1000))` (500 for an adult, as the goal
/// does not tick every tick, so `reducedTickDelay` halves it) must be 0, and then a mob
/// standing on a grass block may eat.
#[test]
fn eat_block_draws_one_in_five_hundred() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let i = t.index(pig);
    let mut r: LegacyRandom = t.sim.entity_random(pig).unwrap();
    let mut goal = EatBlockGoal::new();
    let mut used = 0;
    for _ in 0..3000 {
        let want = r.next_int(500) == 0;
        assert_eq!(goal.can_use(&mut t.sim, i), want);
        used += want as i32;
    }
    assert!(used > 0);
    assert_eq!(t.sim.entity_random(pig).unwrap().next_long(), r.next_long());
}

/// `EatBlockGoal`: a baby (`nextInt(25)`, `adjustedTickDelay(50)`) eats the grass block under
/// it within a few hundred ticks; `adjustedTickDelay(4)` goal ticks before the end of its
/// `adjustedTickDelay(40)` the block turns to dirt.
#[test]
fn a_baby_eats_the_grass_under_it() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions { age: Some(-24000), ..Default::default() });
    t.sim.mob_by_id_mut(pig).unwrap().goals.add(5, EatBlockGoal::new());
    t.sim.run(1000);
    assert_eq!(t.block((0, 0, 0)), "minecraft:dirt");
}

/// `AvoidEntityGoal`: a player within 8 blocks makes the mob path to a spot
/// `DefaultRandomPos.getPosAway(mob, 16, 7, player)` picks, further from the player than it is.
#[test]
fn a_mob_avoids_a_player() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.mob_by_id_mut(pig).unwrap().goals.add(1, AvoidEntityGoal::new(EntityFilter::Player, 8.0, 1.0, 1.2));
    let before = t.dist(pig, player);
    t.sim.run(60);
    assert!(t.dist(pig, player) > before + 1.0, "{} -> {}", before, t.dist(pig, player));
}

/// `SitWhenOrderedToGoal`: a tame mob ordered to sit, on the ground and out of water, stops and
/// sits (`setInSittingPose(true)`); told to stand, it gets up.
#[test]
fn a_tame_mob_sits_when_ordered() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    {
        let m = t.sim.mob_by_id_mut(pig).unwrap();
        m.owner = Some(player);
        m.ordered_to_sit = true;
        m.goals.add(1, SitWhenOrderedToGoal::new());
    }
    t.sim.run(4);
    assert!(t.sim.mob_by_id(pig).unwrap().sitting);
    t.sim.mob_by_id_mut(pig).unwrap().ordered_to_sit = false;
    t.sim.run(4);
    assert!(!t.sim.mob_by_id(pig).unwrap().sitting);
}

/// `TamableAnimal.tryToTeleportToOwner`: up to 10 tries of `nextIntBetweenInclusive(-3, 3)` for
/// x and z, and, when either is 2 or more off, `nextIntBetweenInclusive(-1, 1)` for y. On flat
/// ground only y 0 is `WALKABLE` (below is the grass block, above is open), so the first such
/// try with y 0 wins, and the mob lands on the block's center.
#[test]
fn a_tame_mob_teleports_beside_its_owner() {
    let mut t = T::new();
    let pig = t.pig([12.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let player = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.mob_by_id_mut(pig).unwrap().owner = Some(player);
    let i = t.index(pig);
    assert!(t.sim.tamable_should_try_teleport_to_owner(i));
    let mut r = t.sim.entity_random(pig).unwrap();
    let mut want = None;
    for _ in 0..10 {
        let x = -3 + r.next_int(7);
        let z = -3 + r.next_int(7);
        if x.abs() >= 2 || z.abs() >= 2 {
            let y = -1 + r.next_int(3);
            if y == 0 {
                want = Some([x as f64 + 0.5, 1.0, z as f64 + 0.5]);
                break;
            }
        }
    }
    t.sim.tamable_try_to_teleport_to_owner(i);
    assert_eq!(t.pos(pig), want.unwrap_or([12.5, 1.0, 0.5]));
    assert_eq!(t.sim.entity_random(pig).unwrap().next_long(), r.next_long());
}

/// `FollowOwnerGoal`: an owner further than the start distance is walked to, or, 12 blocks or
/// more away, teleported to.
#[test]
fn a_tame_mob_follows_its_owner() {
    let mut t = T::new();
    let pig = t.pig([-12.5, 1.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    {
        let m = t.sim.mob_by_id_mut(pig).unwrap();
        m.owner = Some(player);
        m.goals.add(2, FollowOwnerGoal::new(1.0, 10.0, 2.0));
    }
    t.sim.run(100);
    assert!(t.dist(pig, player) < 5.0, "{}", t.dist(pig, player));
}

/// `RemoveBlockGoal`: with mob griefing on, the mob walks onto the nearest block of the type
/// with air above it, bobs there and removes it after 60 ticks of the goal.
#[test]
fn a_mob_removes_a_block() {
    let mut t = T::new();
    // On the block already: walking there, `moveTo(x, y, z, speed)` paths to within 1 block
    // (reach 1), which leaves a pig, whose width keeps it off the block's center, more than
    // `acceptedDistance` 1 from the target, so it would never be done.
    t.put((4, 0, 2), "sand");
    let pig = t.pig([4.5, 1.0, 2.5], MobOptions::default());
    t.sim.mob_by_id_mut(pig).unwrap().goals.add(1, RemoveBlockGoal::new("minecraft:sand", 1.0, 3));
    t.sim.run(200);
    assert_eq!(t.block((4, 0, 2)), "minecraft:air");
}

/// `FollowFlockLeaderGoal`'s constructor draws its first wait:
/// `reducedTickDelay(200 + nextInt(200) % 20)`.
#[test]
fn the_flock_goal_draws_when_made() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let i = t.index(pig);
    let mut r = t.sim.entity_random(pig).unwrap();
    r.next_int(200);
    let _goal = FollowFlockLeaderGoal::new(&mut t.sim, i);
    assert_eq!(t.sim.entity_random(pig).unwrap().next_long(), r.next_long());
}

/// `NearestHealableRaiderTargetGoal.canUse`: with no cooldown, `nextBoolean()` first; a mob
/// without an active raid then gives up, drawing nothing else.
#[test]
fn a_healer_draws_a_boolean_before_asking_for_a_raid() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let i = t.index(pig);
    let mut r = t.sim.entity_random(pig).unwrap();
    let mut goal = NearestHealableRaiderTargetGoal::new(EntityFilter::Living, false, None);
    for _ in 0..20 {
        r.next_bool();
        assert!(!goal.can_use(&mut t.sim, i));
    }
    assert_eq!(t.sim.entity_random(pig).unwrap().next_long(), r.next_long());
}

/// `GolemRandomStrollInVillageGoal.getPosition` draws from the level's generator:
/// `nextFloat() < 0.3F` goes anywhere (`LandRandomPos`, from the mob's own); otherwise another
/// `nextFloat()` picks villagers or points of interest first, and with neither about it goes
/// anywhere too. A triggered stroll skips its interval draw.
#[test]
fn the_golem_stroll_draws_from_the_level() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let i = t.index(pig);
    for _ in 0..10 {
        let mut level = t.sim.level_random();
        if level.next_float() >= 0.3 {
            level.next_float();
        }
        let mut goal = RandomStrollGoal::golem_in_village(1.0);
        goal.trigger();
        goal.can_use(&mut t.sim, i);
        assert_eq!(t.sim.level_random().next_long(), level.next_long());
    }
}

/// `Mob.getTarget` gives no spectator (`asValidTarget`), so a melee attacker stops following one.
/// `MeleeAttackGoal.stop` clears only what `getTarget` gives, so the player is the target again
/// once it plays on.
#[test]
fn a_melee_attacker_stops_following_a_spectator() {
    let mut t = T::new();
    let pig = t.pig([0.5, 1.0, 0.5], MobOptions::default());
    let p = t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    let (i, j) = (t.index(pig), t.index(p));
    t.sim.mob_set_target(i, Some(j));
    let mut goal = MeleeAttackGoal::new(1.0, true);
    assert!(goal.can_continue_to_use(&mut t.sim, i));
    t.sim.player_by_id_mut(p).unwrap().spectator = true;
    assert_eq!(t.sim.mob_target(i), None);
    assert!(!goal.can_continue_to_use(&mut t.sim, i));
    goal.stop(&mut t.sim, i);
    t.sim.player_by_id_mut(p).unwrap().spectator = false;
    assert_eq!(t.sim.mob_target(i), Some(j));
}
