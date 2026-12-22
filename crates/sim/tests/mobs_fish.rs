//! Fish and dolphins: `AbstractFish`, `AbstractSchoolingFish`, cod, salmon, pufferfish,
//! tropical fish and `Dolphin`. Expected draws, sizes and timings are worked out from the game's
//! Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::SpawnReason;
use rdk_sim::mob::kinds::{
    DYE_COLORS, FishExt, SalmonVariant, TROPICAL_PATTERNS, common_tropical_variant, pack_tropical_variant,
    tropical_colors, tropical_pattern,
};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim, Slot};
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
    /// A sim on easy with no random ticks, a stone floor with grass on top from -16 to 16 at
    /// y 0, and a walled pool of still water from x and z -4 to 4, y 1 to 4, with a stone ceiling
    /// at y 5 when `roofed`.
    fn new(roofed: bool) -> T {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data(), rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
            }
        }
        for x in -5i32..=5 {
            for z in -5i32..=5 {
                for y in 1..=4 {
                    let wall = x.abs() == 5 || z.abs() == 5;
                    t.put((x, y, z), if wall { "stone" } else { "water[level=0]" });
                }
                if roofed {
                    t.put((x, 5, z), "stone");
                }
            }
        }
        t
    }

    /// A sim with only the grass floor.
    fn dry() -> T {
        let mut rules = Rules::detect(&data());
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data(), rules);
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
        self.entity(uid).pos
    }

    fn entity(&self, uid: u64) -> &rdk_sim::Entity {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity")
    }

    fn size(&self, uid: u64) -> (f32, f32) {
        self.entity(uid).size()
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some_and(|l| l.health > 0.0)
    }

    fn fish(&self, uid: u64) -> FishExt {
        self.sim.fish_ext(uid).expect("a fish").clone()
    }

    fn index(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).unwrap()
    }

    fn stack(item: &str) -> Stack {
        Stack { item: item.into(), count: 1, max: 1, components: None }
    }
}

/// `Cod`'s goals: `AbstractFish.registerGoals` (panic, avoiding players, `FishSwimGoal`), then
/// `AbstractSchoolingFish`'s `FollowFlockLeaderGoal`; a pufferfish has its puff goal in place of
/// the flock goal; a dolphin its own long list, and a target goal.
#[test]
fn fish_and_dolphins_have_their_goals() {
    let mut t = T::new(false);
    let cod = t.summon("cod", [0.5, 2.0, 0.5], MobOptions::default());
    let puffer = t.summon("pufferfish", [1.5, 2.0, 0.5], MobOptions::default());
    let dolphin = t.summon("dolphin", [-1.5, 2.0, 0.5], MobOptions::default());
    let names = |uid| t.sim.mob_by_id(uid).unwrap().goals.goals.iter().map(|g| g.goal.name()).collect::<Vec<_>>();
    assert_eq!(names(cod), ["PanicGoal", "AvoidEntityGoal", "FishSwimGoal", "FollowFlockLeaderGoal"]);
    assert_eq!(names(puffer), ["PanicGoal", "AvoidEntityGoal", "FishSwimGoal", "PufferfishPuffGoal"]);
    assert_eq!(
        names(dolphin),
        [
            "BreathAirGoal",
            "TryFindLiquidGoal",
            "DolphinSwimToTreasureGoal",
            "DolphinSwimWithPlayerGoal",
            "RandomSwimmingGoal",
            "RandomLookAroundGoal",
            "LookAtPlayerGoal",
            "DolphinJumpGoal",
            "MeleeAttackGoal",
            "MoveToItemGoal",
            "PlayWithItemsGoal",
            "FollowPlayerRiddenEntityGoal",
            "FollowPlayerRiddenEntityGoal",
            "AvoidEntityGoal",
        ]
    );
    let targets = t.sim.mob_by_id(dolphin).unwrap().targets.goals.iter().map(|g| g.goal.name()).collect::<Vec<_>>();
    assert_eq!(targets, ["HurtByTargetGoal"]);
}

/// `/summon` of a cod: the constructor's draws are its own; `finalizeSpawn` is `Mob`'s alone
/// (`AbstractSchoolingFish` only makes the school's group data): `triangle(0, 0.11485)` and
/// `nextFloat() < 0.05F` from the level's generator. The flock goal's constructor drew its
/// first wait, `nextInt(200)`, from the fish's own.
#[test]
fn summoning_a_cod_draws_like_a_plain_mob() {
    let mut t = T::new(false);
    t.sim.seed_level_random(42);
    let mut r = LegacyRandom::new(42);
    let cod = t.summon("cod", [0.5, 2.0, 0.5], MobOptions::default());
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    // `getMaxSpawnClusterSize`: 8, the leader's school size starts at 1.
    assert_eq!(t.sim.mob_by_id(cod).unwrap().school_size, 1);
}

/// `Salmon.finalizeSpawn`: `WeightedList.getRandom(this.random)` over small 30, medium 50,
/// large 15 is `nextInt(95)` on the salmon's own generator, before `Mob.finalizeSpawn`'s draws
/// on the level's. The size scales the 0.7 by 0.4 box and the 0.26 eye height
/// (`getDefaultDimensions(pose).scale(boundingBoxScale)`).
#[test]
fn a_salmon_draws_its_size_from_its_own_generator() {
    let mut t = T::new(false);
    let mut seen = Vec::new();
    for n in 0..12 {
        let opts = MobOptions { reason: None, ..Default::default() };
        let salmon = t.summon("salmon", [0.5 + (n % 3) as f64, 2.0, 0.5], opts);
        let i = t.index(salmon);
        assert_eq!(t.fish(salmon).salmon_variant, SalmonVariant::Medium, "the default size");
        let mut own = t.sim.entity_random(salmon).unwrap();
        let mut level = t.sim.level_random();
        let roll = own.next_int(95);
        let expected = if roll < 30 {
            SalmonVariant::Small
        } else if roll < 80 {
            SalmonVariant::Medium
        } else {
            SalmonVariant::Large
        };
        level.triangle(0.0, 0.11485000000000001);
        level.next_float();
        let kind = t.sim.mob_kind(i);
        kind.finalize_spawn(&mut t.sim, i, SpawnReason::Command);
        assert_eq!(t.fish(salmon).salmon_variant, expected);
        assert_eq!(t.sim.entity_random(salmon).unwrap().next_long(), own.next_long());
        assert_eq!(t.sim.level_random().next_long(), level.next_long());
        let s = expected.scale();
        assert_eq!(t.size(salmon), (0.7f32 * s, 0.4f32 * s));
        seen.push(expected);
    }
    assert!(seen.contains(&SalmonVariant::Small) || seen.contains(&SalmonVariant::Large));
}

/// `TropicalFish.finalizeSpawn`: after `Mob`'s draws, `nextFloat() < 0.9` on the level's
/// generator picks one of the 22 common variants (`nextInt(22)`), else a random pattern
/// (`nextInt(12)`), base color and pattern color (`nextInt(16)` each), and such a fish does not
/// school. The variant packs the pattern's `packedId`, base color << 16, pattern color << 24.
#[test]
fn a_tropical_fish_draws_its_variant_from_the_level() {
    let mut common = false;
    let mut rare = false;
    for seed in 0..200 {
        let mut t = T::new(false);
        t.sim.seed_level_random(seed);
        let mut r = LegacyRandom::new(seed);
        let fish = t.summon("tropical_fish", [0.5, 2.0, 0.5], MobOptions::default());
        r.triangle(0.0, 0.11485000000000001);
        r.next_float();
        let (variant, school) = if (r.next_float() as f64) < 0.9 {
            common = true;
            (common_tropical_variant(r.next_int(22) as usize), true)
        } else {
            rare = true;
            let p = r.next_int(12) as usize;
            let b = r.next_int(16);
            let c = r.next_int(16);
            (pack_tropical_variant(TROPICAL_PATTERNS[p].1, b, c), false)
        };
        let e = t.fish(fish);
        assert_eq!(e.tropical_variant, variant, "seed {seed}");
        assert_eq!(e.is_school, school);
        assert_eq!(t.sim.level_random().next_long(), r.next_long());
        if common && rare {
            break;
        }
    }
    assert!(common && rare);
    // `COMMON_VARIANTS.get(0)`: stripey (large base 1, index 1: 257), orange (1) on gray (7).
    assert_eq!(common_tropical_variant(0), 257 | 1 << 16 | 7 << 24);
    let v = common_tropical_variant(13);
    assert_eq!(TROPICAL_PATTERNS[tropical_pattern(v)].0, "brinely");
    let (b, c) = tropical_colors(v);
    assert_eq!((DYE_COLORS[b], DYE_COLORS[c]), ("lime", "light_blue"));
}

/// `WaterAnimal.handleAirSupply`: out of water a fish loses a breath each tick from where the
/// tick started (`LivingEntity.baseTick` gives none back when the air is full), and from -20
/// it takes 2 drowning damage and starts again from 0: a cod (3 health) is hurt at tick 320
/// and dies at tick 340. On the way it flops (`AbstractFish.aiStep`): a hop of 0.4 up.
#[test]
fn a_fish_on_land_flops_and_suffocates() {
    let mut t = T::dry();
    let cod = t.summon("cod", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(cod).unwrap().air, 299);
    let mut hopped = false;
    for tick in 2..=319 {
        t.sim.run(1);
        hopped |= t.pos(cod)[1] > 1.2;
        assert_eq!(t.sim.living_by_id(cod).unwrap().air, 300 - tick, "tick {tick}");
    }
    assert!(hopped, "the cod never flopped");
    assert_eq!(t.sim.living_by_id(cod).unwrap().health, 3.0);
    t.sim.run(1);
    let l = t.sim.living_by_id(cod).unwrap();
    assert_eq!((l.air, l.health), (0, 1.0));
    t.sim.run(19);
    assert!(t.alive(cod));
    t.sim.run(1);
    assert!(!t.alive(cod));
}

/// In water a fish's air stays full, and it is not pushed by the water
/// (`WaterAnimal.isPushedByFluid`); it swims about (`FishSwimGoal`).
#[test]
fn a_fish_in_water_breathes_and_swims() {
    let mut t = T::new(true);
    let cod = t.summon("cod", [0.5, 2.0, 0.5], MobOptions::default());
    let start = t.pos(cod);
    let mut moved = 0.0f64;
    for _ in 0..600 {
        t.sim.run(1);
        assert_eq!(t.sim.living_by_id(cod).unwrap().air, 300);
        let p = t.pos(cod);
        moved = moved.max(((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt());
    }
    assert!(moved > 1.0, "the cod did not swim: {moved}");
    assert!(t.alive(cod));
}

/// `FollowFlockLeaderGoal` with `AbstractSchoolingFish`: cod in a pool form a school; the
/// leader counts its followers, and those that follow do not swim at random
/// (`canRandomSwim`).
#[test]
fn cod_form_a_school() {
    let mut t = T::new(true);
    let cods: Vec<u64> = (0..5).map(|n| t.summon("cod", [-2.5 + n as f64, 2.0, 0.5], MobOptions::default())).collect();
    let mut schooled = false;
    for _ in 0..400 {
        t.sim.run(1);
        let followers = cods.iter().filter(|&&c| t.sim.mob_by_id(c).unwrap().school_leader.is_some()).count();
        if followers > 0 {
            let leader = cods.iter().find(|&&c| t.sim.mob_by_id(c).unwrap().school_size > 1);
            assert!(leader.is_some(), "followers but no leader");
            let size = t.sim.mob_by_id(*leader.unwrap()).unwrap().school_size;
            assert_eq!(size as usize, followers + 1);
            schooled = true;
            break;
        }
    }
    assert!(schooled, "no school formed");
}

/// `Pufferfish.PufferfishPuffGoal` and `tick`: a player within 2 blocks starts the puffing;
/// the first stage comes at once, the second once `inflateCounter` passes 40, and the box
/// grows from 0.35 to 0.49 to 0.7 (`getScale`: 0.5, 0.7, 1.0 of 0.7). With the player gone,
/// `deflateTimer` counts: a stage down past 60, the last past 100.
#[test]
fn a_pufferfish_puffs_up_near_a_player() {
    let mut t = T::new(true);
    let fish = t.summon("pufferfish", [0.5, 2.0, 0.5], MobOptions { no_ai: false, ..Default::default() });
    assert_eq!(t.size(fish), (0.35, 0.35));
    t.sim.run(2);
    assert_eq!(t.fish(fish).puff_state, 0, "nothing scary yet");
    let player = t.sim.add_player([1.5, 2.0, 0.5], &PlayerOptions::default());
    let mut puffed_at = None;
    for tick in 0..10 {
        t.sim.run(1);
        if t.fish(fish).puff_state == 1 {
            puffed_at = Some(tick);
            break;
        }
    }
    assert!(puffed_at.is_some(), "the pufferfish did not puff");
    assert_eq!(t.size(fish), (0.7f32 * 0.7f32, 0.7f32 * 0.7f32));
    // `inflateCounter` is 2 after the first stage; it must pass 40.
    for _ in 0..38 {
        t.sim.run(1);
        if t.sim.living_by_id(player).is_some() {
            // Keep the player beside the fish, which may swim off.
            let p = t.pos(fish);
            t.sim.move_player(player, [p[0] + 1.0, p[1], p[2]]);
        }
    }
    assert_eq!(t.fish(fish).puff_state, 1);
    for _ in 0..3 {
        t.sim.run(1);
        let p = t.pos(fish);
        t.sim.move_player(player, [p[0] + 1.0, p[1], p[2]]);
    }
    assert_eq!(t.fish(fish).puff_state, 2);
    assert_eq!(t.size(fish), (0.7, 0.7));
    // Gone: the goal stops at its next update, then the timer runs.
    t.sim.move_player(player, [40.5, 1.0, 40.5]);
    let mut stages = Vec::new();
    for tick in 0..200 {
        t.sim.run(1);
        let s = t.fish(fish).puff_state;
        if stages.last().is_none_or(|&(_, last)| last != s) {
            stages.push((tick, s));
        }
    }
    assert_eq!(stages.iter().map(|s| s.1).collect::<Vec<_>>(), [2, 1, 0]);
    // A stage down 62 ticks after the timer starts (past 60, counting from 0), and the next
    // when it has passed 100.
    let (one, zero) = (stages[1].0, stages[2].0);
    assert_eq!(zero - one, 40);
}

/// `Pufferfish.aiStep` and `touch`: a puffed-up fish hurts the scary mobs it touches for 1 more
/// than its puff state and poisons them for 60 ticks a state; a cod, in
/// `#not_scary_for_pufferfish`, is left alone.
#[test]
fn a_puffed_up_pufferfish_stings_mobs() {
    let mut t = T::new(true);
    let fish = t.summon("pufferfish", [0.5, 2.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let cow = t.summon("cow", [0.5, 2.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let cod = t.summon("cod", [0.5, 2.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    t.sim.fish_ext_mut(fish).unwrap().puff_state = 2;
    t.sim.run(1);
    let l = t.sim.living_by_id(cow).unwrap();
    assert_eq!(l.health, 7.0);
    let poison = l.effects.iter().find(|e| e.id == "minecraft:poison").expect("poisoned");
    assert!((119..=120).contains(&poison.duration), "{}", poison.duration);
    let c = t.sim.living_by_id(cod).unwrap();
    assert_eq!(c.health, 3.0);
    assert!(c.effects.is_empty());
}

/// `Pufferfish.playerTouch`: a player touching a fish at puff state 1 takes 2 (easy leaves
/// 2 as it is: `min(2 / 2 + 1, 2)`) and is poisoned for 60 ticks; a deflated fish does nothing.
#[test]
fn a_pufferfish_stings_a_player_who_touches_it() {
    let mut t = T::new(true);
    let fish = t.summon("pufferfish", [0.5, 2.0, 0.5], MobOptions { no_ai: true, ..Default::default() });
    let player = t.sim.add_player([0.5, 2.0, 0.5], &PlayerOptions::default());
    assert!(!t.sim.pufferfish_touch_player(fish, player));
    t.sim.fish_ext_mut(fish).unwrap().puff_state = 1;
    assert!(t.sim.pufferfish_touch_player(fish, player));
    let l = t.sim.living_by_id(player).unwrap();
    assert_eq!(l.health, 18.0);
    assert_eq!(l.effects.iter().find(|e| e.id == "minecraft:poison").unwrap().duration, 60);
}

/// `Bucketable.bucketMobPickup`: only a water bucket scoops a fish up; the bucket carries its
/// health (`saveDefaultDataToBucketTag`) and a salmon's size, and the fish is gone.
#[test]
fn a_water_bucket_scoops_up_a_fish() {
    let mut t = T::new(false);
    let salmon = t.summon("salmon", [0.5, 2.0, 0.5], MobOptions::default());
    assert_eq!(t.sim.bucket_fish(salmon, &T::stack("minecraft:bucket")), None);
    let size = t.fish(salmon).salmon_variant.name();
    let bucket = t.sim.bucket_fish(salmon, &T::stack("minecraft:water_bucket")).expect("scooped");
    assert_eq!(bucket.item, "minecraft:salmon_bucket");
    let comps = bucket.components.unwrap();
    assert!(comps.contains("minecraft:bucket_entity_data"), "{comps}");
    assert!(comps.contains("Health"), "{comps}");
    assert!(comps.contains("minecraft:salmon/size") && comps.contains(size), "{comps}");
    assert!(t.sim.living_by_id(salmon).is_none());
}

/// `Mob.checkDespawn` with `AbstractFish.removeWhenFarAway` and `requiresCustomPersistence`: a
/// fish more than 64 blocks from the nearest player is gone (`WATER_AMBIENT`), unless it came
/// from a bucket.
#[test]
fn fish_from_buckets_do_not_despawn() {
    let mut t = T::new(false);
    let wild = t.summon("cod", [0.5, 2.0, 0.5], MobOptions::default());
    let kept = t.summon("cod", [1.5, 2.0, 0.5], MobOptions::default());
    t.sim.fish_set_from_bucket(kept, true);
    t.sim.add_player([80.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    assert!(t.sim.living_by_id(wild).is_none());
    assert!(t.sim.living_by_id(kept).is_some());
}

/// `Dolphin`: `TOTAL_AIR_SUPPLY` 4800, and its baby is 0.65 the size with an eye height of
/// 0.09375 (`BABY_DIMENSIONS`).
#[test]
fn a_dolphin_holds_its_breath_long() {
    let mut t = T::new(true);
    let dolphin = t.summon("dolphin", [0.5, 2.0, 0.5], MobOptions::default());
    assert_eq!(t.sim.living_by_id(dolphin).unwrap().air, 4800);
    // Under the roof it never surfaces: a breath a tick (`decreaseAirSupply`, no respiration).
    t.sim.run(50);
    assert_eq!(t.sim.living_by_id(dolphin).unwrap().air, 4750);
    let baby = t.summon("dolphin", [1.5, 2.0, 0.5], MobOptions { age: Some(-24000), ..Default::default() });
    assert_eq!(t.size(baby), (0.9f32 * 0.65f32, 0.6f32 * 0.65f32));
}

/// `Dolphin.tick` out of water: a moistness a tick off 2400, and on the ground a flop: x and z
/// pushes `(nextFloat() * 2 - 1) * 0.2F` and a yaw `nextFloat() * 360` from its own generator,
/// with 0.5 up. Out of water a breath refills it (`increaseAirSupply` gives the full 4800).
#[test]
fn a_dolphin_on_land_dries_out_and_flops() {
    let mut t = T::dry();
    let dolphin = t.summon("dolphin", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(10);
    let e = t.sim.dolphin_ext(dolphin).unwrap();
    assert_eq!(e.moistness, 2390);
    assert_eq!(t.sim.living_by_id(dolphin).unwrap().air, 4800);
    let mut hopped = false;
    for _ in 0..40 {
        t.sim.run(1);
        hopped |= t.pos(dolphin)[1] > 1.3;
    }
    assert!(hopped, "the dolphin never flopped");
    // Dry, it is hurt a point a tick (`dryOut`), past its damage cooldown.
    t.sim.dolphin_ext_mut(dolphin).unwrap().moistness = 1;
    let before = t.sim.living_by_id(dolphin).unwrap().health;
    t.sim.run(1);
    assert_eq!(t.sim.living_by_id(dolphin).unwrap().health, before - 1.0);
}

/// `Dolphin.DolphinSwimWithPlayerGoal`: a swimming player within 10 gets Dolphin's Grace for
/// 100 ticks when the dolphin starts swimming with it; a player who is not swimming gets none.
#[test]
fn a_dolphin_gives_a_swimming_player_its_grace() {
    let mut t = T::new(true);
    t.summon("dolphin", [0.5, 2.0, 0.5], MobOptions::default());
    let player = t.sim.add_player([3.5, 2.0, 0.5], &PlayerOptions::default());
    t.sim.run(20);
    assert!(t.sim.living_by_id(player).unwrap().effects.is_empty());
    t.sim.set_player_swimming(player, true);
    let mut graced = false;
    for _ in 0..10 {
        t.sim.run(1);
        graced |= t.sim.living_by_id(player).unwrap().effects.iter().any(|e| e.id == "minecraft:dolphins_grace");
    }
    assert!(graced, "no dolphin's grace");
}

/// `Dolphin.mobInteract` with a fish: an adult gets `GOT_FISH`, and
/// `DolphinSwimToTreasureGoal` starts, finds no structure (the simulator has none, and says
/// so), is stuck and forgets the fish. A baby fed a fish grows a tenth of the way up
/// (`getSpeedUpSecondsWhenFeeding`).
#[test]
fn a_fed_dolphin_looks_for_treasure() {
    let mut t = T::new(true);
    let dolphin = t.summon("dolphin", [0.5, 2.0, 0.5], MobOptions::default());
    assert!(!t.sim.dolphin_feed(dolphin, &T::stack("minecraft:wheat")));
    assert!(t.sim.dolphin_feed(dolphin, &T::stack("minecraft:cod")));
    assert!(t.sim.dolphin_ext(dolphin).unwrap().got_fish);
    t.sim.run(4);
    assert!(!t.sim.dolphin_ext(dolphin).unwrap().got_fish);
    assert!(t.sim.notes().iter().any(|n| n.what.contains("treasure")));
    let baby = t.summon("dolphin", [1.5, 2.0, 0.5], MobOptions { age: Some(-24000), ..Default::default() });
    assert!(t.sim.dolphin_feed(baby, &T::stack("minecraft:salmon")));
    // `(int)(24000 / 20 * 0.1F)` = 120 seconds, 2400 ticks.
    assert_eq!(t.sim.mob_by_id(baby).unwrap().age, -24000 + 2400);
    assert_eq!(t.sim.mob_by_id(baby).unwrap().forced_age_timer, 40);
}

/// `Mob.aiStep`'s looting with `Dolphin.pickUpItem`, then `MoveToItemGoal` and
/// `PlayWithItemsGoal`: a dolphin takes an item it touches in the water into its mouth (with a
/// guaranteed drop) and later tosses it away, the item unpickable for 40 ticks.
#[test]
fn a_dolphin_plays_with_items() {
    let mut t = T::new(true);
    let dolphin = t.summon("dolphin", [0.5, 2.0, 0.5], MobOptions::default());
    t.sim.summon_item([0.5, 2.1, 0.5], [0.0; 3], "minecraft:kelp", 1, 999_999);
    let mut held = false;
    let mut tossed = false;
    for _ in 0..400 {
        t.sim.run(1);
        let l = t.sim.living_by_id(dolphin).unwrap();
        if l.equipment[Slot::MainHand as usize].as_ref().is_some_and(|s| s.item == "minecraft:kelp") {
            held = true;
            let i = t.index(dolphin);
            assert_eq!(t.sim.mob(i).drop_chances[Slot::MainHand as usize], 2.0);
        } else if held {
            tossed = true;
            break;
        }
    }
    assert!(held, "the dolphin never took the kelp");
    assert!(tossed, "the dolphin kept the kelp");
    let items = t.sim.entities().iter().filter(|e| matches!(e.kind, rdk_sim::EntityKind::Item { .. })).count();
    assert_eq!(items, 1);
}

/// `MobBucketItem.checkExtraContent` and `AbstractFish.loadFromBucketTag`: a fish poured out of
/// a bucket is from a bucket, and so stays where a wild one more than 64 blocks from the nearest
/// player goes at once.
#[test]
fn a_fish_out_of_a_bucket_stays() {
    for id in ["cod", "salmon", "pufferfish", "tropical_fish"] {
        let mut t = T::new(false);
        t.sim.add_player([80.5, 1.0, 0.5], &PlayerOptions::default());
        t.put((0, 5, 0), "dispenser[facing=down]");
        let nbt = format!("{{Items:[{{Slot:0b,id:\"minecraft:{id}_bucket\",count:1}}]}}");
        t.sim.load_block_entity(Pos::new(0, 5, 0), rdk_core::nbt::from_snbt(&nbt).unwrap());
        let power = t.s("redstone_block");
        t.sim.set(Pos::new(0, 6, 0), power);
        t.sim.run(8);
        let wild = t.summon(id, [2.5, 2.0, 0.5], MobOptions::default());
        t.sim.run(20);
        assert!(t.sim.living_by_id(wild).is_none(), "{id}");
        let left: Vec<u64> =
            t.sim.entities().iter().filter(|e| e.alive && t.sim.living_by_id(e.uid).is_some_and(|l| l.id.ends_with(id))).map(|e| e.uid).collect();
        assert_eq!(left.len(), 1, "{id}");
        assert!(t.fish(left[0]).from_bucket, "{id}");
    }
}

/// `Dolphin.PlayWithItemsGoal.drop`: `setThrower(Dolphin.this)` on what it tosses.
#[test]
fn a_dolphin_is_the_thrower_of_what_it_tosses() {
    let mut t = T::new(true);
    let d = t.summon("dolphin", [0.5, 2.0, 0.5], MobOptions::default());
    let stick = t.sim.held("stick");
    t.sim.living_by_id_mut(d).unwrap().equipment[Slot::MainHand as usize] = Some(stick);
    for _ in 0..100 {
        t.sim.run(1);
        let item = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. }));
        if let Some(uid) = item.map(|e| e.uid) {
            assert_eq!(t.sim.owner_of(uid), Some(d));
            return;
        }
    }
    panic!("it kept the stick");
}
