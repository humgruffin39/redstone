//! Experience orbs, area effect clouds, lightning, end crystals, evoker fangs, ominous item
//! spawners, markers, interactions and displays, checked against numbers worked out from the
//! game's code.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Cloud, Entity, EntityKind, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor at y = 0; seed 1.
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        let mut t = T { sim };
        for x in -6..8 {
            for z in -6..8 {
                t.put((x, 0, z), "stone");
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

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    fn entity(&self, uid: u64) -> Option<&Entity> {
        self.sim.entities().iter().find(|e| e.uid == uid && e.alive)
    }

    fn alive(&self, f: impl Fn(&EntityKind) -> bool) -> Vec<&Entity> {
        self.sim.entities().iter().filter(|e| e.alive && f(&e.kind)).collect()
    }

    /// Runs until `f` holds and gives the number of ticks it took, at most `n`.
    fn ticks_until(&mut self, n: u64, f: impl Fn(&T) -> bool) -> Option<u64> {
        for k in 1..=n {
            self.sim.run(1);
            if f(self) {
                return Some(k);
            }
        }
        None
    }
}

fn stack(item: &str, count: u32) -> Stack {
    Stack { item: item.to_string(), count, max: 64, components: None }
}

fn orbs(t: &T) -> Vec<(i32, i32)> {
    t.alive(|k| matches!(k, EntityKind::ExperienceOrb { .. }))
        .iter()
        .map(|e| match e.kind {
            EntityKind::ExperienceOrb { value, count, .. } => (value, count),
            _ => unreachable!(),
        })
        .collect()
}

/// `ExperienceOrb.tick` for an orb let go in the air: gravity of 0.03, then the move, then a drag
/// of `0.98F` on its speed.
#[test]
fn an_experience_orb_falls_with_its_gravity_and_drag() {
    let mut t = T::new();
    let uid = t.sim.summon_experience_orb([0.5, 3.0, 0.5], 7);
    let (mut y, mut vy) = (3.0f64, 0.0f64);
    for _ in 0..4 {
        t.sim.run(1);
        vy -= 0.03;
        y += vy;
        vy *= 0.98f32 as f64;
        let e = t.entity(uid).expect("the orb");
        assert_eq!(e.pos[1], y);
        assert_eq!(e.vel[1], vy);
    }
}

/// An orb comes to rest on the floor and is gone on its 6000th tick (`LIFETIME`).
#[test]
fn an_experience_orb_lasts_six_thousand_ticks() {
    let mut t = T::new();
    let uid = t.sim.summon_experience_orb([0.5, 1.0, 0.5], 1);
    t.sim.run(5999);
    assert!(t.entity(uid).is_some());
    t.sim.run(1);
    assert!(t.entity(uid).is_none());
}

/// `scanForMerges` on the first tick (`tickCount % 20 == 1`): orbs of the same value whose ids
/// are forty apart join the one that ticks first; one id apart they stay.
#[test]
fn experience_orbs_whose_ids_are_forty_apart_merge() {
    let mut t = T::new();
    let a = t.sim.summon_experience_orb([0.5, 1.0, 0.5], 3);
    let b = t.sim.summon_experience_orb([0.6, 1.0, 0.5], 3);
    for _ in 0..38 {
        t.sim.summon_marker([5.5, 1.0, 5.5]);
    }
    let c = t.sim.summon_experience_orb([0.7, 1.0, 0.5], 3);
    assert_eq!(c - a, 40);
    t.sim.run(1);
    assert!(t.entity(c).is_none());
    assert!(t.entity(b).is_some());
    match t.entity(a).expect("the first orb").kind {
        EntityKind::ExperienceOrb { count, .. } => assert_eq!(count, 2),
        _ => unreachable!(),
    }
}

/// `unstuckIfPossible` with `findFreePosition`: an orb awarded at (0.5, 1.8, 0.5), its box in
/// the stone at (0, 1, 0), may move its middle up to a quarter block; the stone grown by the
/// orb's half size reaches y = 2.25, so the middle goes to (0.5, 2.25, 0.5) and its feet to 2.0.
#[test]
fn an_awarded_orb_in_a_block_is_pushed_to_the_nearest_free_spot() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone");
    t.sim.award_experience([0.5, 1.8, 0.5], 1);
    let orb = t.alive(|k| matches!(k, EntityKind::ExperienceOrb { .. }));
    assert_eq!(orb.len(), 1);
    assert_eq!(orb[0].pos, [0.5, 2.0, 0.5]);
}

/// `ExperienceOrb.award` splits 11 into orbs of 7, 3 and 1 (`getExperienceValue`).
#[test]
fn experience_is_awarded_in_the_games_sizes() {
    let mut t = T::new();
    t.sim.award_experience([0.5, 3.0, 0.5], 11);
    let mut values: Vec<i32> = orbs(&t).into_iter().map(|(v, _)| v).collect();
    values.sort();
    assert_eq!(values, vec![1, 3, 7]);
}

/// `ThrownExperienceBottle.onHit`: 3 + `nextInt(5)` + `nextInt(5)` experience in orbs.
#[test]
fn a_dispensed_bottle_o_enchanting_leaves_three_to_eleven_experience() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=up]");
    let items = items_nbt("minecraft:experience_bottle");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items);
    t.place((1, 1, 0), "lever[face=floor,facing=east]");
    t.sim.use_block(Pos::new(1, 1, 0), rdk_core::Dir::North);
    let landed = t.ticks_until(200, |t| !orbs(t).is_empty());
    assert!(landed.is_some());
    let total: i32 = orbs(&t).iter().map(|(v, c)| v * c).sum();
    assert!((3..=11).contains(&total), "{total}");
}

fn items_nbt(id: &str) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::Nbt;
    let item = Nbt::Compound(
        [
            ("Slot".to_string(), Nbt::Byte(0)),
            ("id".to_string(), Nbt::String(id.to_string())),
            ("count".to_string(), Nbt::Int(1)),
        ]
        .into_iter()
        .collect(),
    );
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![item]))].into_iter().collect())
}

/// The lingering potion's cloud (`ThrownLingeringPotion.onHitAsPotion`): radius 3, waiting 10
/// ticks, then shrinking by `-3.0F / 600` each tick until under 0.5 (`AreaEffectCloud.serverTick`).
#[test]
fn a_lingering_cloud_waits_then_shrinks_away() {
    let mut t = T::new();
    let per_tick = -3.0f32 / 600.0;
    let cloud =
        Cloud { radius_on_use: -0.5, duration: 600, wait_time: 10, radius_per_tick: per_tick, ..Cloud::default() };
    let uid = t.sim.summon_area_effect_cloud([0.5, 1.0, 0.5], cloud);
    // Ticks 1 to 9 wait; from tick 10 the radius shrinks, and the tick it would go under 0.5 it
    // is gone instead.
    let mut radius = 3.0f32;
    let mut gone_at = 0;
    for tick in 10.. {
        let r = radius + per_tick;
        if r < 0.5 {
            gone_at = tick;
            break;
        }
        radius = r;
    }
    t.sim.run(9);
    match &t.entity(uid).expect("the cloud").kind {
        EntityKind::AreaEffectCloud(c) => assert_eq!(c.radius, 3.0),
        _ => unreachable!(),
    }
    t.sim.run(gone_at - 10);
    match &t.entity(uid).expect("the cloud").kind {
        EntityKind::AreaEffectCloud(c) => assert_eq!(c.radius, radius),
        _ => unreachable!(),
    }
    t.sim.run(1);
    assert!(t.entity(uid).is_none());
}

/// A dispensed lingering potion of poison leaves a cloud where it breaks; one of water does not
/// (`PotionContents.hasEffects`).
#[test]
fn a_lingering_potion_with_effects_leaves_a_cloud() {
    for (potion, cloud) in [("minecraft:poison", true), ("minecraft:water", false)] {
        let mut t = T::new();
        t.place((0, 1, 0), "dispenser[facing=up]");
        use rdk_core::nbt::Nbt;
        let item = Nbt::Compound(
            [
                ("Slot".to_string(), Nbt::Byte(0)),
                ("id".to_string(), Nbt::String("minecraft:lingering_potion".to_string())),
                ("count".to_string(), Nbt::Int(1)),
                (
                    "components".to_string(),
                    Nbt::Compound(
                        [(
                            "minecraft:potion_contents".to_string(),
                            Nbt::Compound(
                                [("potion".to_string(), Nbt::String(potion.to_string()))].into_iter().collect(),
                            ),
                        )]
                        .into_iter()
                        .collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
        );
        let items = Nbt::Compound([("Items".to_string(), Nbt::List(vec![item]))].into_iter().collect());
        t.sim.load_block_entity(Pos::new(0, 1, 0), items);
        t.place((1, 1, 0), "lever[face=floor,facing=east]");
        t.sim.use_block(Pos::new(1, 1, 0), rdk_core::Dir::North);
        let thrown = |t: &T| !t.alive(|k| matches!(k, EntityKind::Thrown { .. })).is_empty();
        assert!(t.ticks_until(5, thrown).is_some());
        assert!(t.ticks_until(200, |t| !thrown(t)).is_some());
        let clouds = t.alive(|k| matches!(k, EntityKind::AreaEffectCloud(_)));
        assert_eq!(clouds.len(), cloud as usize, "{potion}");
        if let Some(EntityKind::AreaEffectCloud(c)) = clouds.first().map(|e| &e.kind) {
            assert_eq!(c.radius, 3.0);
            assert_eq!(c.potion_duration_scale, 0.25);
        }
    }
}

/// `LightningBolt.powerLightningRod`: a strike on a rod powers it, and it turns off 8 ticks later
/// (`LightningRodBlock.onLightningStrike`).
#[test]
fn lightning_powers_the_rod_it_strikes_for_eight_ticks() {
    let mut t = T::new();
    t.place((0, 1, 0), "lightning_rod[facing=up]");
    t.sim.summon_lightning([0.5, 2.0, 0.5], false);
    t.sim.run(1);
    assert_eq!(t.prop((0, 1, 0), "powered"), "true");
    let off = t.ticks_until(20, |t| t.prop((0, 1, 0), "powered") == "false");
    assert_eq!(off, Some(8));
}

/// `clearCopperOnLightningStrike`: oxidized copper struck goes back to `copper_block`
/// (`WeatheringCopper.getFirst`); waxed copper stays.
#[test]
fn lightning_takes_struck_copper_back_to_unweathered() {
    for (block, after) in [("oxidized_cut_copper", "cut_copper"), ("waxed_oxidized_copper", "waxed_oxidized_copper")] {
        let mut t = T::new();
        t.put((0, 1, 0), block);
        t.sim.summon_lightning([0.5, 2.0, 0.5], false);
        t.sim.run(1);
        assert_eq!(t.name((0, 1, 0)), after);
    }
}

/// `LightningBolt.spawnFire`: on normal and hard, fire where it strikes, on the stone.
#[test]
fn lightning_sets_fire_where_it_strikes_on_normal_and_hard() {
    let mut t = T::new();
    let burns = matches!(t.sim.data().settings.difficulty.as_str(), "normal" | "hard");
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)).starts_with("fire"), burns);
    // A bolt only for show sets nothing alight.
    let mut t = T::new();
    t.sim.summon_lightning([0.5, 1.0, 0.5], true);
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "air");
}

/// `Entity.thunderHit`: five damage takes an orb's five health.
#[test]
fn lightning_destroys_an_experience_orb_beside_it() {
    let mut t = T::new();
    let orb = t.sim.summon_experience_orb([1.5, 1.0, 0.5], 1);
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert!(t.entity(orb).is_none());
}

/// `EndCrystal.hurtServer`: lightning breaks it and it blows up with a power of 6, which takes
/// the stone under it.
#[test]
fn lightning_blows_up_an_end_crystal() {
    let mut t = T::new();
    let crystal = t.sim.summon_end_crystal([0.5, 1.0, 0.5]);
    t.sim.run(5);
    assert!(t.entity(crystal).is_some());
    t.sim.summon_lightning([0.5, 1.0, 0.5], false);
    t.sim.run(1);
    assert!(t.entity(crystal).is_none());
    assert_eq!(t.name((0, 0, 0)), "air");
}

/// `EvokerFangs.tick`: after the warm-up, 22 more ticks of life and gone the next.
#[test]
fn evoker_fangs_go_after_their_warm_up_and_life() {
    let mut t = T::new();
    let uid = t.sim.summon_evoker_fangs([0.5, 1.0, 0.5], 5);
    let gone = t.ticks_until(100, |t| t.entity(uid).is_none());
    assert_eq!(gone, Some(5 + 23));
}

/// `OminousItemSpawner`: between 60 and 120 ticks (`nextIntBetweenInclusive(60, 120)`) it drops
/// its item where it is, or shoots a projectile straight down, and is gone.
#[test]
fn an_ominous_item_spawner_lets_its_item_go_in_time() {
    let mut t = T::new();
    let uid = t.sim.summon_ominous_item_spawner([0.5, 3.0, 0.5], stack("minecraft:diamond", 1));
    let gone = t.ticks_until(200, |t| t.entity(uid).is_none()).expect("gone");
    assert!((60..=120).contains(&gone), "{gone}");
    assert_eq!(t.alive(|k| matches!(k, EntityKind::Item { .. })).len(), 1);

    let mut t = T::new();
    let uid = t.sim.summon_ominous_item_spawner([0.5, 5.0, 0.5], stack("minecraft:arrow", 1));
    t.ticks_until(200, |t| t.entity(uid).is_none()).expect("gone");
    let arrows = t.alive(|k| matches!(k, EntityKind::Arrow { .. }));
    assert_eq!(arrows.len(), 1);
    assert!(arrows[0].vel[1] < -1.0, "{:?}", arrows[0].vel);
}

/// Markers, interactions and displays are `isIgnoringBlockTriggers`: a wooden plate, which
/// counts every other entity, does not feel them; an orb then shows that it works.
#[test]
fn markers_interactions_and_displays_press_no_plate() {
    let mut t = T::new();
    t.place((0, 1, 0), "oak_pressure_plate");
    t.sim.summon_marker([0.5, 1.0, 0.5]);
    t.sim.summon_interaction([0.5, 1.0, 0.5], 1.0, 1.0, false);
    let block = t.s("stone");
    t.sim.summon_block_display([0.5, 1.0, 0.5], block);
    t.sim.summon_text_display([0.5, 1.0, 0.5], "hi");
    t.sim.summon_item_display([0.5, 1.0, 0.5], Some(stack("minecraft:stick", 1)));
    t.sim.run(30);
    assert_eq!(t.prop((0, 1, 0), "powered"), "false");
    t.sim.summon_experience_orb([0.5, 1.0, 0.5], 1);
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 0), "powered"), "true");
}

/// `ExperienceOrb.setUnderLavaMovement` draws from `syncronizedRandom`, seeded by its UUID and the
/// game time: the same orb jumps out of lava the same way in any world.
#[test]
fn an_orb_s_jump_from_lava_follows_its_uuid() {
    let jump = |seed: i64, last: i32| {
        let mut t = T::new();
        t.sim.seed(seed as _);
        t.put((0, 1, 0), "lava");
        let orb = rdk_core::nbt::from_snbt(&format!(
            r#"{{id:"minecraft:experience_orb",Value:3s,UUID:[I;1,2,3,{last}]}}"#
        ));
        let orb = t.sim.load_entity(&orb.unwrap(), Some([0.5, 1.2, 0.5])).expect("an orb");
        t.sim.run(1);
        t.entity(orb).unwrap().vel
    };
    assert_eq!(jump(1, 4), jump(2, 4));
    assert_ne!(jump(1, 4), jump(1, 5));
}
