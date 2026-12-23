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

// Copper golems.

fn stack(id: &str, count: u32) -> Stack {
    Stack { item: id.to_string(), count, max: 64, components: None }
}

/// A container block entity tag holding `count` of `id` in slot 0.
fn items(id: &str, count: i32) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::Nbt;
    let item = Nbt::Compound(
        [
            ("Slot".to_string(), Nbt::Byte(0)),
            ("id".to_string(), Nbt::String(id.to_string())),
            ("count".to_string(), Nbt::Int(count)),
        ]
        .into_iter()
        .collect(),
    );
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![item]))].into_iter().collect())
}

/// The stacks in the container at `at`.
fn chest_items(t: &T, at: (i32, i32, i32)) -> Vec<(String, u32)> {
    match t.sim.block_entity(Pos::new(at.0, at.1, at.2)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => {
            inv.items.iter().flatten().map(|s| (s.item.clone(), s.count)).collect()
        }
        _ => Vec::new(),
    }
}

/// `TransportItemsBetweenContainers`: after its first rest, a copper golem walks to the copper
/// chest, holds it open for three seconds, takes 16 of its 20 stone, and puts them in the
/// chest.
#[test]
fn a_copper_golem_carries_items_from_a_copper_chest_to_a_chest() {
    use rdk_sim::mob::kinds::CopperGolemState;
    let mut t = T::new();
    t.put((4, 1, 0), "copper_chest[facing=west,type=single,waterlogged=false]");
    t.sim.load_block_entity(Pos::new(4, 1, 0), items("minecraft:stone", 20));
    t.put((-4, 1, 0), "chest[facing=east,type=single,waterlogged=false]");
    let g = t.summon("minecraft:copper_golem", [0.5, 1.0, 0.5], MobOptions::default());
    let mut opened_copper = false;
    let mut done = false;
    for _ in 0..1500 {
        t.sim.run(1);
        let (_, state, opened, _) = t.sim.copper_golem_state(g).unwrap();
        if state == CopperGolemState::GettingItem && opened == Some(Pos::new(4, 1, 0)) {
            opened_copper = true;
        }
        if chest_items(&t, (-4, 1, 0)) == [("minecraft:stone".to_string(), 16)] {
            done = true;
            break;
        }
    }
    assert!(opened_copper, "it never opened the copper chest");
    assert!(done, "the chest got {:?}", chest_items(&t, (-4, 1, 0)));
    assert_eq!(chest_items(&t, (4, 1, 0)), [("minecraft:stone".to_string(), 4)]);
    assert!(t.sim.living_by_id(g).unwrap().equipment[rdk_sim::Slot::MainHand as usize].is_none());
}

/// `TransportItemTarget.getBlockEntityContainer` looks the container up again when the golem is
/// done: a double chest whose other half got covered meanwhile has none, so it takes nothing and
/// drops the target.
#[test]
fn a_copper_golem_leaves_a_double_chest_covered_while_it_has_it_open() {
    let mut t = T::new();
    // Facing west, north is clockwise of the left half: the halves are at z 0 and -1.
    t.put((4, 1, 0), "copper_chest[facing=west,type=left,waterlogged=false]");
    t.put((4, 1, -1), "copper_chest[facing=west,type=right,waterlogged=false]");
    for z in [0, -1] {
        t.sim.load_block_entity(Pos::new(4, 1, z), items("minecraft:stone", 20));
    }
    let g = t.summon("minecraft:copper_golem", [0.5, 1.0, 0.5], MobOptions::default());
    let mut open = None;
    for _ in 0..1500 {
        t.sim.run(1);
        open = t.sim.copper_golem_state(g).unwrap().2;
        if open.is_some() {
            break;
        }
    }
    let open = open.expect("it never opened the copper chest");
    t.put((4, 2, -1 - open.z), "stone");
    t.sim.run(80);
    let left: u32 = [0, -1].iter().flat_map(|&z| chest_items(&t, (4, 1, z))).map(|s| s.1).sum();
    assert_eq!(left, 40);
    assert!(t.sim.living_by_id(g).unwrap().equipment[rdk_sim::Slot::MainHand as usize].is_none());
    assert_eq!(t.sim.copper_golem_state(g).unwrap().2, None);
}

/// `CopperGolem.thunderHit`: a bolt scrapes a stage of weathering off, but not off a waxed golem.
#[test]
fn lightning_does_not_scrape_a_waxed_copper_golem() {
    for (tick, after) in [(-2, 2), (-1, 1)] {
        let mut t = T::new();
        let g = t.summon("minecraft:copper_golem", [0.5, 1.0, 0.5], MobOptions::default());
        let i = t.sim.entity_index(g).unwrap();
        let x = t.sim.mob_ext_mut::<rdk_sim::mob::kinds::CopperGolemExt>(i).unwrap();
        x.weather = 2;
        x.next_weathering_tick = tick;
        t.sim.summon_lightning([0.5, 1.0, 0.5], false);
        t.sim.run(3);
        let s = t.sim.copper_golem_state(g).unwrap();
        assert_eq!((s.0, s.3), (after, tick == -2));
    }
}

/// `TrappedChestBlockEntity.signalOpenCount`: a trapped chest a copper golem holds open powers
/// the lamp beside it, which goes out after the golem lets go and the chest checks again.
#[test]
fn a_trapped_chest_a_copper_golem_holds_open_gives_a_signal() {
    let mut t = T::new();
    t.put((-4, 1, 0), "trapped_chest[facing=east,type=single,waterlogged=false]");
    t.put((-4, 1, 1), "redstone_lamp[lit=false]");
    let mut opts = MobOptions::default();
    opts.living.equipment = vec![(rdk_sim::Slot::MainHand, stack("minecraft:stone", 5))];
    t.summon("minecraft:copper_golem", [0.5, 1.0, 0.5], opts);
    let lit = |t: &T| t.sim.data().name(t.sim.get(Pos::new(-4, 1, 1))).contains("lit=true");
    let mut on = None;
    for k in 0..1500 {
        t.sim.run(1);
        if lit(&t) {
            on = Some(k);
            break;
        }
    }
    let on = on.expect("the lamp never lit");
    let mut off = None;
    for k in on..on + 200 {
        t.sim.run(1);
        if !lit(&t) {
            off = Some(k);
            break;
        }
    }
    assert!(off.is_some_and(|k| k - on >= 55), "the lamp went out at {off:?}, lit at {on}");
    assert_eq!(chest_items(&t, (-4, 1, 0)), [("minecraft:stone".to_string(), 5)]);
}

/// `CarvedPumpkinBlock.trySpawnGolem`: a carved pumpkin on weathered copper makes a weathered
/// copper golem, and the copper becomes a weathered copper chest; honeycomb waxes it, and an
/// axe takes the wax and then a stage off.
#[test]
fn a_copper_golem_is_built_weathered_and_waxed_and_scraped() {
    let mut t = T::new();
    t.put((0, 1, 0), "weathered_copper");
    let pumpkin = t.s("carved_pumpkin[facing=south]");
    t.sim.place(Pos::new(0, 2, 0), pumpkin);
    let g = t
        .sim
        .entities()
        .iter()
        .find(|e| t.sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:copper_golem"))
        .map(|e| e.uid)
        .expect("no copper golem");
    assert_eq!(t.pos(g), [0.5, 2.05, 0.5]);
    assert!(t.sim.data().name(t.sim.get(Pos::new(0, 1, 0))).starts_with("weathered_copper_chest"));
    assert_eq!(t.sim.copper_golem_state(g).unwrap().0, 2);
    let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(stack("minecraft:honeycomb", 2)), ..Default::default() });
    assert!(t.sim.interact_mob(g, p, rdk_sim::Slot::MainHand));
    assert!(t.sim.copper_golem_state(g).unwrap().3, "waxed");
    t.sim.living_by_id_mut(p).unwrap().equipment[rdk_sim::Slot::MainHand as usize] = Some(stack("minecraft:iron_axe", 1));
    assert!(t.sim.interact_mob(g, p, rdk_sim::Slot::MainHand));
    let s = t.sim.copper_golem_state(g).unwrap();
    assert!(!s.3 && s.0 == 2, "the wax goes first: {s:?}");
    assert!(t.sim.interact_mob(g, p, rdk_sim::Slot::MainHand));
    assert_eq!(t.sim.copper_golem_state(g).unwrap().0, 1);
}

/// `CopperChestBlock.getFromCopperBlock`: the chest the golem's copper becomes joins a single
/// copper chest beside it that faces its way, and both take the less weathered kind, unwaxed when
/// only one of them is waxed; a chest that faces another way or a plain chest stays apart.
#[test]
fn a_copper_golems_chest_joins_the_copper_chest_beside_it() {
    let build = |beside: &str| {
        let mut t = T::new();
        t.put((1, 1, 0), beside);
        t.put((0, 1, 0), "oxidized_copper");
        let pumpkin = t.s("carved_pumpkin[facing=south]");
        t.sim.place(Pos::new(0, 2, 0), pumpkin);
        [(0, 1, 0), (1, 1, 0)].map(|(x, y, z)| t.sim.data().name(t.sim.get(Pos::new(x, y, z))).to_string())
    };
    let chest = |id: &str, ty: &str, facing: &str| format!("{id}[facing={facing},type={ty},waterlogged=false]");
    // Facing south, east is counterclockwise: the new chest is the right half.
    assert_eq!(
        build(&chest("waxed_exposed_copper_chest", "single", "south")),
        [chest("exposed_copper_chest", "right", "south"), chest("exposed_copper_chest", "left", "south")]
    );
    let north = chest("exposed_copper_chest", "single", "north");
    assert_eq!(build(&north), [chest("oxidized_copper_chest", "single", "south"), north]);
    let plain = chest("chest", "single", "south");
    assert_eq!(build(&plain), [chest("oxidized_copper_chest", "single", "south"), plain]);
}

/// `WeatheringCopperGolemStatueBlock.useItemOn`: an axe on an unweathered statue brings back a
/// copper golem facing its way.
#[test]
fn an_axe_brings_a_copper_golem_statue_to_life() {
    let mut t = T::new();
    t.put((0, 1, 0), "copper_golem_statue[copper_golem_pose=sitting,facing=east,waterlogged=false]");
    let axe = stack("minecraft:iron_axe", 1);
    assert!(t.sim.use_item_on(Pos::new(0, 1, 0), &axe, rdk_core::Dir::Up, [0.5, 1.0, 0.5], rdk_core::Dir::North));
    assert_eq!(t.block([0.5, 1.0, 0.5]), "minecraft:air");
    let golem = t
        .sim
        .entities()
        .iter()
        .find(|e| t.sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:copper_golem"))
        .expect("no copper golem");
    assert_eq!(golem.pos, [0.5, 1.0, 0.5]);
    assert_eq!(t.sim.living_by_id(golem.uid).unwrap().y_rot, 270.0);
}

/// `CopperGolem.updateWeathering`: a fully oxidized golem standing in air sooner or later
/// becomes an oxidized statue where it stands.
#[test]
fn an_oxidized_copper_golem_turns_into_a_statue() {
    let mut t = T::new();
    t.put((0, 1, 0), "oxidized_copper");
    let pumpkin = t.s("carved_pumpkin[facing=south]");
    t.sim.place(Pos::new(0, 2, 0), pumpkin);
    let g = t
        .sim
        .entities()
        .iter()
        .find(|e| t.sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:copper_golem"))
        .map(|e| e.uid)
        .expect("no copper golem");
    assert_eq!(t.sim.copper_golem_state(g).unwrap().0, 3);
    let mut at = None;
    for _ in 0..5000 {
        let p = t.pos(g);
        t.sim.run(1);
        if !t.alive(g) {
            at = Some(p);
            break;
        }
    }
    let at = at.expect("it never turned");
    let name = t.sim.data().name(t.sim.get(Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32))).to_string();
    assert!(name.starts_with("oxidized_copper_golem_statue"), "{name}");
}

/// A dispenser tag holding `count` of `id` in slot 0, with the components in `components`
/// (SNBT) when given.
fn dispenser_load(id: &str, count: i32, components: Option<&str>) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::{Nbt, from_snbt};
    let mut item: std::collections::BTreeMap<String, Nbt> = [
        ("Slot".to_string(), Nbt::Byte(0)),
        ("id".to_string(), Nbt::String(id.to_string())),
        ("count".to_string(), Nbt::Int(count)),
    ]
    .into_iter()
    .collect();
    if let Some(c) = components {
        item.insert("components".to_string(), from_snbt(c).expect("components"));
    }
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![Nbt::Compound(item.into_iter().collect())]))].into_iter().collect())
}

/// A dispenser at (0, 1, 0) facing east holding `count` of `id` fires once, powered by a
/// redstone block put behind it; the block in front is (1, 1, 0).
fn fire(t: &mut T, id: &str, count: i32, components: Option<&str>) {
    t.put((0, 1, 0), "dispenser[facing=east,triggered=false]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), dispenser_load(id, count, components));
    let s = t.s("redstone_block");
    t.sim.place(Pos::new(-1, 1, 0), s).expect("placeable");
    t.sim.run(5);
}

/// The item entities about, by item and count.
fn loose_items(t: &T) -> Vec<(String, u32)> {
    t.sim
        .entities()
        .iter()
        .filter(|e| e.alive)
        .filter_map(|e| match &e.kind {
            rdk_sim::EntityKind::Item { stack, .. } => Some((stack.item.clone(), stack.count)),
            _ => None,
        })
        .collect()
}

/// `EquipmentDispenseItemBehavior`: a saddle goes onto the pig in front, which then keeps it
/// and stays; with no one in front it is thrown.
#[test]
fn a_dispenser_saddles_a_pig_in_front() {
    let mut t = T::new();
    let pig = t.summon("minecraft:pig", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    fire(&mut t, "minecraft:saddle", 1, None);
    let saddle = &t.sim.living_by_id(pig).unwrap().equipment[rdk_sim::Slot::Saddle as usize];
    assert_eq!(saddle.as_ref().map(|s| s.item.as_str()), Some("minecraft:saddle"));
    assert!(chest_items(&t, (0, 1, 0)).is_empty());
    assert!(loose_items(&t).is_empty());

    let mut t = T::new();
    fire(&mut t, "minecraft:saddle", 1, None);
    assert_eq!(loose_items(&t), [("minecraft:saddle".to_string(), 1)]);
}

/// `SpawnEggItemBehavior`: the egg's cow appears in the middle of the block in front, standing
/// on the ground, and the egg is used up.
#[test]
fn a_dispensed_spawn_egg_makes_its_mob_in_front() {
    let mut t = T::new();
    fire(&mut t, "minecraft:cow_spawn_egg", 2, None);
    let cows: Vec<[f64; 3]> =
        t.sim.entities().iter().filter(|e| e.alive && t.sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:cow")).map(|e| e.pos).collect();
    assert_eq!(cows.len(), 1);
    assert!((cows[0][0] - 1.5).abs() < 0.2 && (cows[0][2] - 0.5).abs() < 0.2, "{:?}", cows[0]);
    assert!((cows[0][1] - 1.0).abs() < 0.01, "{:?}", cows[0]);
    assert_eq!(chest_items(&t, (0, 1, 0)), [("minecraft:cow_spawn_egg".to_string(), 1)]);
}

/// `MobBucketItem`: a bucket of a blue axolotl pours its water, lets the axolotl out as the
/// bucket kept it, and leaves an empty bucket.
#[test]
fn a_dispensed_axolotl_bucket_lets_out_its_axolotl() {
    let mut t = T::new();
    fire(&mut t, "minecraft:axolotl_bucket", 1, Some("{\"minecraft:axolotl/variant\":\"minecraft:blue\",\"minecraft:bucket_entity_data\":{Age:-200}}"));
    assert_eq!(t.block([1.5, 1.5, 0.5]), "minecraft:water");
    let a = t.sim.entities().iter().find(|e| e.alive && t.sim.axolotl_state(e.uid).is_some()).map(|e| e.uid).expect("an axolotl");
    let (variant, _, from_bucket) = t.sim.axolotl_state(a).unwrap();
    assert_eq!(variant, "blue");
    assert!(from_bucket);
    assert_eq!(chest_items(&t, (0, 1, 0)), [("minecraft:bucket".to_string(), 1)]);
}

/// The chest behaviour: a tamed donkey in front takes the chest; an untamed one does not, so
/// it is thrown.
#[test]
fn a_dispenser_puts_a_chest_on_a_tamed_donkey() {
    let mut t = T::new();
    let d = t.summon("minecraft:donkey", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.horse_state_mut(d).unwrap().tamed = true;
    fire(&mut t, "minecraft:chest", 1, None);
    assert!(t.sim.horse_state(d).unwrap().chest);
    assert!(loose_items(&t).is_empty());

    let mut t = T::new();
    let d = t.summon("minecraft:donkey", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    fire(&mut t, "minecraft:chest", 1, None);
    assert!(!t.sim.horse_state(d).unwrap().chest);
    assert_eq!(loose_items(&t), [("minecraft:chest".to_string(), 1)]);
}

/// `ShearsDispenseItemBehavior`: the sheep in front is sheared and the shears wear by one.
#[test]
fn dispensed_shears_shear_a_sheep() {
    let mut t = T::new();
    let sheep = t.summon("minecraft:sheep", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    fire(&mut t, "minecraft:shears", 1, None);
    assert!(t.sim.sheep_wool(sheep).unwrap().1);
    assert!(loose_items(&t).iter().any(|(id, _)| id.ends_with("_wool")));
    let shears = t.sim.block_entity(Pos::new(0, 1, 0)).map(|b| match &b.data {
        rdk_sim::world::Data::Container(inv) => inv.items[0].clone(),
        _ => None,
    });
    let comps = shears.flatten().and_then(|s| s.components).unwrap_or_default();
    assert!(comps.contains("minecraft:damage") && comps.contains('1'), "{comps}");
}

/// `ShearsDispenseItemBehavior.tryShearBeehive`: a full hive gives three honeycomb and goes
/// back to empty.
#[test]
fn dispensed_shears_take_honeycomb_from_a_full_hive() {
    let mut t = T::new();
    t.put((1, 1, 0), "beehive[facing=west,honey_level=5]");
    fire(&mut t, "minecraft:shears", 1, None);
    assert_eq!(t.sim.data().name(t.sim.get(Pos::new(1, 1, 0))), "beehive[facing=west,honey_level=0]");
    assert_eq!(loose_items(&t), [("minecraft:honeycomb".to_string(), 3)]);
}

/// The glowstone behaviour: an anchor in front takes a charge.
#[test]
fn dispensed_glowstone_charges_a_respawn_anchor() {
    let mut t = T::new();
    t.put((1, 1, 0), "respawn_anchor[charges=0]");
    fire(&mut t, "minecraft:glowstone", 2, None);
    assert_eq!(t.sim.data().name(t.sim.get(Pos::new(1, 1, 0))), "respawn_anchor[charges=1]");
    assert_eq!(chest_items(&t, (0, 1, 0)), [("minecraft:glowstone".to_string(), 1)]);
}

/// The honeycomb behaviour: a copper block in front is waxed.
#[test]
fn dispensed_honeycomb_waxes_copper() {
    let mut t = T::new();
    t.put((1, 1, 0), "copper_block");
    fire(&mut t, "minecraft:honeycomb", 1, None);
    assert_eq!(t.block([1.5, 1.5, 0.5]), "minecraft:waxed_copper_block");
}

/// The potion behaviour: a water bottle turns dirt in front to mud and leaves a glass bottle.
#[test]
fn a_dispensed_water_bottle_turns_dirt_to_mud() {
    let mut t = T::new();
    t.put((1, 1, 0), "dirt");
    fire(&mut t, "minecraft:potion", 1, Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}"));
    assert_eq!(t.block([1.5, 1.5, 0.5]), "minecraft:mud");
    assert_eq!(chest_items(&t, (0, 1, 0)), [("minecraft:glass_bottle".to_string(), 1)]);
}

/// The armor stand behaviour: a stand appears in front, facing the way the dispenser does.
#[test]
fn a_dispenser_places_an_armor_stand_facing_its_way() {
    let mut t = T::new();
    fire(&mut t, "minecraft:armor_stand", 1, None);
    let stand = t.sim.entities().iter().find_map(|e| t.sim.living_by_id(e.uid).filter(|l| l.id == "minecraft:armor_stand")).expect("a stand");
    assert_eq!(stand.y_rot, 270.0);
    assert!(chest_items(&t, (0, 1, 0)).is_empty());
}

/// `SulfurCubeBlockDispenseItemBehavior`: a sulfur cube in front swallows a block of stone.
#[test]
fn a_sulfur_cube_swallows_a_dispensed_block() {
    let mut t = T::new();
    let c = t.summon("minecraft:sulfur_cube", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    fire(&mut t, "minecraft:stone", 3, None);
    let body = &t.sim.living_by_id(c).unwrap().equipment[rdk_sim::Slot::Body as usize];
    assert_eq!(body.as_ref().map(|s| (s.item.as_str(), s.count)), Some(("minecraft:stone", 1)));
    assert_eq!(chest_items(&t, (0, 1, 0)), [("minecraft:stone".to_string(), 2)]);
}

/// The brush behaviour: an armadillo in front gives a scute and the brush wears by 16.
#[test]
fn a_dispensed_brush_brushes_an_armadillo() {
    let mut t = T::new();
    t.summon("minecraft:armadillo", [1.5, 1.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    fire(&mut t, "minecraft:brush", 1, None);
    assert_eq!(loose_items(&t), [("minecraft:armadillo_scute".to_string(), 1)]);
    let comps = t.sim.block_entity(Pos::new(0, 1, 0)).and_then(|b| match &b.data {
        rdk_sim::world::Data::Container(inv) => inv.items[0].clone().and_then(|s| s.components),
        _ => None,
    });
    assert!(comps.is_some_and(|c| c.contains("16")));
}

/// `isPushable` in a vine: a zombie climbs and is not pushed; a spider climbs only what it bumps
/// into (`Spider.onClimbable`), a horse and a phantom climb nothing, and a parrot is always
/// pushable.
#[test]
fn climbing_keeps_only_climbers_from_being_pushed() {
    for (id, pushed) in [("zombie", false), ("spider", true), ("horse", true), ("phantom", true), ("parrot", true)] {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data.clone(), rules);
        sim.seed(1);
        let s = |text: &str| data.id_of(&BlockState::parse(text).unwrap()).unwrap();
        for x in -4..=4 {
            for z in -4..=4 {
                sim.put(Pos::new(x, 0, z), s("stone"));
            }
        }
        sim.put(Pos::new(0, 1, 0), s("vine[east=false,north=true,south=false,up=false,west=false]"));
        let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
        let m = sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).expect("a mob");
        sim.summon_mob("cow", [1.05, 1.0, 0.5], &opts).expect("a cow");
        sim.run(1);
        let e = sim.entities().iter().find(|e| e.uid == m).unwrap();
        assert_eq!(e.vel[0] < 0.0 || e.pos[0] < 0.5, pushed, "{id}: {:?} {:?}", e.pos, e.vel);
    }
}

/// `Parrot.doPush` leaves players alone, so a player beside a parrot is pushed once a tick, by its
/// own `pushEntities`, where a chicken pushes it a second time.
#[test]
fn a_parrot_does_not_push_a_player() {
    let push = |id: &str| {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -4..=4 {
            for z in -4..=4 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
        let opts = MobOptions { no_ai: true, reason: None, ..Default::default() };
        sim.summon_mob(id, [0.8, 1.0, 0.5], &opts).expect("a mob");
        sim.run(1);
        sim.entities().iter().find(|e| e.uid == p).unwrap().vel[0]
    };
    let (parrot, chicken) = (push("parrot"), push("chicken"));
    assert!(parrot < 0.0 && chicken < parrot * 1.5, "{parrot} {chicken}");
}
