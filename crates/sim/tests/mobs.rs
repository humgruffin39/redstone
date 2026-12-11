//! Mobs: the goal selector, the ambient sound timer, despawning, cows and silverfish. Expected
//! draws and timings are worked out from the game's Java (named in each test), not recorded
//! from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::goal::{Flags, Goal};
use rdk_sim::world::Stack;
use rdk_sim::{LegacyRandom, LivingOptions, MobOptions, PlayerOptions, Rules, Sim};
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
        T::with_data(data())
    }

    fn with_data(data: Arc<GameData>) -> T {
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

    fn summon(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some()
    }

    fn block(&self, p: [f64; 3]) -> String {
        let s = self.sim.get(Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32));
        self.sim.data().block_of(s).id.clone()
    }
}

/// A goal for the selector tests: always usable, with the given flags; counts its ticks.
#[derive(Clone, Debug)]
struct Probe {
    name: &'static str,
    flags: Flags,
    usable: bool,
    ticks: u32,
}

impl Goal for Probe {
    fn name(&self) -> &'static str {
        self.name
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn flags(&self) -> Flags {
        self.flags
    }
    fn can_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.usable
    }
    fn tick(&mut self, _sim: &mut Sim, _me: usize) {
        self.ticks += 1;
    }
}

/// `GoalSelector.tick`: of two usable goals wanting `MOVE`, only the one with the lower priority
/// number runs; a goal wanting `LOOK` runs beside it; and when a higher priority goal wanting
/// `MOVE` becomes usable, it stops the one running (`goalCanBeReplacedForAllFlags`).
#[test]
fn the_goal_selector_gives_each_flag_to_one_goal() {
    let mut t = T::new();
    // The pig's own goals are taken away, so its selectors hold only what the test adds.
    let pig = t.summon("pig", [0.5, 1.0, 0.5], MobOptions::default());
    let probe = |name, flags, usable| Probe { name, flags, usable, ticks: 0 };
    {
        let m = t.sim.mob_by_id_mut(pig).unwrap();
        m.goals = Default::default();
        m.targets = Default::default();
        m.goals.add(2, probe("walk", Flags::MOVE, true));
        m.goals.add(3, probe("stroll", Flags::MOVE, true));
        m.goals.add(4, probe("look", Flags::LOOK, true));
        m.goals.add(1, probe("panic", Flags::MOVE, false));
    }
    t.sim.run(4);
    let m = t.sim.mob_by_id(pig).unwrap();
    assert_eq!(m.goals.running(), vec!["walk", "look"]);
    assert_eq!(m.goals.holder(Flags::MOVE), Some("walk"));
    assert_eq!(m.goals.holder(Flags::LOOK), Some("look"));
    t.sim.mob_by_id_mut(pig).unwrap().goals.goals[3].goal.as_any_mut().downcast_mut::<Probe>().unwrap().usable = true;
    t.sim.run(2);
    let m = t.sim.mob_by_id(pig).unwrap();
    assert_eq!(m.goals.running(), vec!["look", "panic"]);
    assert_eq!(m.goals.holder(Flags::MOVE), Some("panic"));
}

/// `Mob.serverAiStep` runs the full selector update only on ticks where `tickCount + getId()` is
/// even (or the first two), and ticks running goals that do not need every tick only then.
#[test]
fn goals_tick_every_other_tick() {
    let mut t = T::new();
    let pig = t.summon("pig", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.mob_by_id_mut(pig).unwrap().goals = Default::default();
    t.sim.mob_by_id_mut(pig).unwrap().goals.add(1, Probe { name: "p", flags: Flags::NONE, usable: true, ticks: 0 });
    t.sim.run(20);
    let ticks = t.sim.mob_by_id(pig).unwrap().goals.find::<Probe>().unwrap().ticks;
    assert!((10..=11).contains(&ticks), "{ticks}");
}

/// `Mob.baseTick`: `random.nextInt(1000) < ambientSoundTime++` each tick; on a hit the time
/// goes back to `-getAmbientSoundInterval()` (120 for an `Animal`) and `makeSound` draws the
/// voice pitch (two `nextFloat`s). A cow with `NoAI` draws nothing else standing on grass.
#[test]
fn the_ambient_sound_timer_draws_every_tick() {
    let mut t = T::new();
    let opts = MobOptions { no_ai: true, ..Default::default() };
    let cow = t.summon("cow", [0.5, 1.0, 0.5], opts);
    t.sim.run(1);
    let mut r: LegacyRandom = t.sim.entity_random(cow).unwrap();
    let mut time = t.sim.mob_by_id(cow).unwrap().ambient_sound_time;
    let mut sounds = 0;
    for _ in 0..600 {
        let at = time;
        time += 1;
        if r.next_int(1000) < at {
            time = -120;
            r.next_float();
            r.next_float();
            sounds += 1;
        }
    }
    t.sim.run(600);
    assert!(sounds > 0);
    assert_eq!(t.sim.mob_by_id(cow).unwrap().ambient_sound_time, time);
    assert_eq!(t.sim.entity_random(cow).unwrap().next_long(), r.next_long());
}

/// `Mob.checkDespawn`: with no player in the level nothing despawns; a monster with a player
/// more than 128 blocks away is gone at once (`MobCategory.MONSTER.getDespawnDistance`), while
/// an `Animal` never is (`Animal.removeWhenFarAway`), nor a persistent mob.
#[test]
fn mobs_despawn_only_far_from_a_player() {
    let mut t = T::new();
    let zombie = t.summon("zombie", [0.5, 1.0, 0.5], MobOptions::default());
    let kept = t.summon("zombie", [2.5, 1.0, 0.5], MobOptions { persistent: true, ..Default::default() });
    let cow = t.summon("cow", [4.5, 1.0, 4.5], MobOptions::default());
    t.sim.run(100);
    assert!(t.alive(zombie) && t.alive(kept) && t.alive(cow));
    t.sim.add_player([200.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    assert!(!t.alive(zombie));
    assert!(t.alive(kept) && t.alive(cow));
}

/// `checkDespawn` on peaceful discards a type marked `notInPeaceful` (`EntityTypes`), such as
/// the silverfish, at its first tick, and keeps a cow.
#[test]
fn peaceful_removes_monsters() {
    let mut data = GameData::from_json(json()).unwrap();
    data.settings.difficulty = "peaceful".into();
    let mut t = T::with_data(Arc::new(data));
    let fish = t.summon("silverfish", [0.5, 1.0, 0.5], MobOptions::default());
    let cow = t.summon("cow", [3.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(1);
    assert!(!t.alive(fish));
    assert!(t.alive(cow));
}

/// `/summon` makes the cow (the constructor's yaw from its own generator), then
/// `Cow.finalizeSpawn` draws from the level's: `nextInt(1)` for the variant, `nextInt(2)` for the
/// sound variant, then `Mob.finalizeSpawn`'s `triangle(0, 0.11485)` (two `nextDouble`s) for the
/// follow range and `nextFloat() < 0.05F` for the left hand.
#[test]
fn summoning_a_cow_draws_from_the_level() {
    let mut t = T::new();
    t.sim.seed_level_random(42);
    let mut r = LegacyRandom::new(42);
    t.summon("cow", [0.5, 1.0, 0.5], MobOptions::default());
    r.next_int(1);
    r.next_int(2);
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
}

/// A cow left alone strolls about (`WaterAvoidingRandomStrollGoal` and `RandomLookAroundGoal`),
/// and does not walk into the pond beside it: `LandRandomPos` only picks dry, stable blocks.
#[test]
fn a_cow_wanders_and_keeps_out_of_water() {
    let mut t = T::new();
    for x in 4..=10 {
        for z in -6..=6 {
            t.put((x, 0, z), "water[level=0]");
        }
    }
    let cow = t.summon("cow", [-2.5, 1.0, 0.5], MobOptions::default());
    let start = t.pos(cow);
    let mut moved = 0.0f64;
    for _ in 0..2400 {
        t.sim.run(1);
        let p = t.pos(cow);
        moved = moved.max(((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt());
        assert_ne!(t.block([p[0], p[1] - 0.5, p[2]]), "minecraft:water", "the cow walked into water at {p:?}");
    }
    assert!(moved > 2.0, "the cow stood still: {moved}");
}

/// `PanicGoal`: hurt by a type in `#panic_causes` (here `magic`), a cow runs off at twice its
/// speed to a place `DefaultRandomPos.getPos(mob, 5, 4)` picks, and is `isPanicking` meanwhile.
#[test]
fn a_hurt_cow_panics() {
    let mut t = T::new();
    let cow = t.summon("cow", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(5);
    let start = t.pos(cow);
    assert!(t.sim.damage_entity(cow, "magic", 1.0));
    let mut panicked = false;
    for _ in 0..4 {
        t.sim.run(1);
        let m = t.sim.mob_by_id(cow).unwrap();
        panicked |= m.goals.is_running("PanicGoal");
    }
    assert!(panicked);
    t.sim.run(30);
    let p = t.pos(cow);
    let d = ((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt();
    assert!(d > 1.5, "the cow did not run: {d}");
}

/// A cow follows a player holding wheat (`TemptGoal`, `#cow_food`) and stops within 2.5 blocks.
#[test]
fn a_cow_follows_wheat() {
    let mut t = T::new();
    let cow = t.summon("cow", [0.5, 1.0, 0.5], MobOptions::default());
    let wheat = Stack { item: "minecraft:wheat".into(), count: 1, max: 64, components: None };
    t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(wheat), ..Default::default() });
    t.sim.run(200);
    let p = t.pos(cow);
    let d = ((p[0] - 8.5).powi(2) + (p[2] - 0.5).powi(2)).sqrt();
    assert!(d < 4.0, "the cow is {d} from the player");
}

/// Silverfish target the nearest player they can see (`NearestAttackableTargetGoal`), path to it
/// and bite it (`MeleeAttackGoal`, `doHurtTarget`: 1 attack damage, which easy leaves at 1).
#[test]
fn a_silverfish_hunts_a_player() {
    let mut t = T::new();
    // Grass is no host block, so the silverfish does not hide on the way.
    let fish = t.summon("silverfish", [0.5, 1.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let mut hurt_at = None;
    for tick in 0..400 {
        t.sim.run(1);
        if t.sim.living_by_id(player).unwrap().health < 20.0 {
            hurt_at = Some(tick);
            break;
        }
    }
    assert!(hurt_at.is_some(), "the silverfish never bit");
    assert_eq!(t.sim.mob_by_id(fish).unwrap().target, Some(player));
    assert_eq!(t.sim.living_by_id(player).unwrap().health, 19.0);
}

/// A creative player is no target (`LivingEntity.canBeSeenAsEnemy`).
#[test]
fn silverfish_leave_creative_players_alone() {
    let mut t = T::new();
    let fish = t.summon("silverfish", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.add_player([4.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    t.sim.run(200);
    assert_eq!(t.sim.mob_by_id(fish).unwrap().target, None);
}

/// `SilverfishMergeWithStoneGoal`: with nothing to chase, a silverfish standing among stone
/// crawls into a stone block beside it, which becomes infested stone.
#[test]
fn an_idle_silverfish_hides_in_stone() {
    let mut t = T::new();
    for x in -3..=3 {
        for z in -3..=3 {
            for y in 0..=3 {
                if (x, z) != (0, 0) || y == 0 {
                    t.put((x, y, z), "stone");
                }
            }
        }
    }
    let fish = t.summon("silverfish", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(600);
    assert!(!t.alive(fish), "the silverfish did not hide");
    let infested = [(1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1), (0, 0, 0), (0, 2, 0)]
        .iter()
        .any(|&(x, y, z)| t.block([x as f64, y as f64, z as f64]) == "minecraft:infested_stone");
    assert!(infested);
}

/// `LivingOptions` still apply to mobs, and a mob summoned with `NoAI` neither moves nor turns
/// its body (`Mob.isEffectiveAi`).
#[test]
fn a_mob_without_ai_stays_put() {
    let mut t = T::new();
    let opts = MobOptions {
        no_ai: true,
        living: LivingOptions { y_rot: Some(90.0), ..Default::default() },
        ..Default::default()
    };
    let cow = t.summon("cow", [0.5, 1.0, 0.5], opts);
    t.sim.run(200);
    assert_eq!(t.pos(cow), [0.5, 1.0, 0.5]);
}
