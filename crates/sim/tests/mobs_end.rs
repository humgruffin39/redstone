//! The End's mobs and the night's: the ender dragon, shulkers, phantoms, vexes, bats and
//! endermites. Expected values are worked out from the game's Java code paths (named in each
//! test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::mob::kinds::{DragonPhase, progress_aabb};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, Pickup, PlayerOptions, Rules, Sim, Slot, SpawnReason};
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
    /// A sim on the instance's difficulty (easy), with no random ticks, and a stone floor with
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

    fn summon(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_mob(id, at, &MobOptions::default()).expect("a mob")
    }

    fn spawn(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let opts = MobOptions { reason: Some(SpawnReason::Command), ..MobOptions::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn aabb(&self, uid: u64) -> [f64; 6] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").aabb()
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some()
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("living").health
    }

    fn count(&self, id: &str) -> usize {
        self.sim.entities().iter().filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == id)).count()
    }

    /// Runs up to `max` ticks until `f` holds; the ticks it took.
    fn until(&mut self, max: u32, f: impl Fn(&T) -> bool) -> Option<u32> {
        for n in 1..=max {
            self.sim.run(1);
            if f(self) {
                return Some(n);
            }
        }
        None
    }
}

// Endermite.

/// `Endermite.aiStep`: `life` counts the ticks lived, and at `MAX_LIFE` (2400) it is discarded,
/// unless it is persistent.
#[test]
fn endermite_lives_two_minutes_unless_persistent() {
    let mut t = T::new();
    let mite = t.summon("endermite", [0.5, 1.0, 0.5]);
    let opts = MobOptions { persistent: true, ..MobOptions::default() };
    let kept = t.sim.summon_mob("endermite", [4.5, 1.0, 4.5], &opts).unwrap();
    t.sim.run(2399);
    assert!(t.alive(mite));
    t.sim.run(1);
    assert!(!t.alive(mite), "gone on its 2400th tick");
    assert!(t.alive(kept));
}

/// `Endermite.tick`: `yBodyRot = getYRot()` first, and the body control later turns it toward
/// the head; with no AI, nothing turns the head, so the body ends at the yaw.
#[test]
fn endermite_body_follows_yaw() {
    let mut t = T::new();
    let opts = MobOptions { no_ai: true, ..MobOptions::default() };
    let mite = t.sim.summon_mob("endermite", [0.5, 1.0, 0.5], &opts).unwrap();
    t.sim.run(1);
    let l = t.sim.living_by_id(mite).unwrap();
    assert_eq!(l.y_body_rot, l.y_rot);
}

// Bat.

/// `Bat.tick`: a resting bat hangs with its top at the top of its block,
/// `Mth.floor(getY()) + 1.0 - getBbHeight()` (0.9 tall), and stays put under a conducting block.
/// `Bat.customServerAiStep`: a player within 4 (`BAT_RESTING_TARGETING`) wakes it.
#[test]
fn bat_hangs_and_wakes_for_a_player() {
    let mut t = T::new();
    t.put((0, 3, 0), "stone");
    let bat = t.summon("bat", [0.5, 2.3, 0.5]);
    assert!(t.sim.bat_is_resting(bat), "a bat is made resting");
    t.sim.run(20);
    assert!(t.sim.bat_is_resting(bat));
    let p = t.pos(bat);
    assert_eq!(p[1], 2.0 + 1.0 - 0.9f32 as f64);
    assert_eq!([p[0], p[2]], [0.5, 0.5]);
    t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    assert!(!t.sim.bat_is_resting(bat), "woken by the player 2 blocks away");
}

/// With the block above gone, `customServerAiStep` sets it flying at once; flying, it never
/// rests under air (`isRedstoneConductor` of the block above).
#[test]
fn bat_wakes_without_a_ceiling() {
    let mut t = T::new();
    let bat = t.summon("bat", [0.5, 3.0, 0.5]);
    t.sim.run(1);
    assert!(!t.sim.bat_is_resting(bat));
    t.sim.run(100);
    assert!(t.alive(bat));
}

/// `Bat.hurtServer`: a hurt wakes a resting bat.
#[test]
fn bat_wakes_when_hurt() {
    let mut t = T::new();
    t.put((0, 3, 0), "stone");
    let bat = t.summon("bat", [0.5, 2.3, 0.5]);
    t.sim.run(1);
    assert!(t.sim.bat_is_resting(bat));
    assert!(t.sim.damage_entity(bat, "minecraft:generic", 1.0));
    assert!(!t.sim.bat_is_resting(bat));
}

// Vex.

/// `Vex.tick`: a limited life counts down and at 0 it starves for 1 and waits 20 more ticks.
#[test]
fn vex_starves_when_its_life_is_up() {
    let mut t = T::new();
    let vex = t.summon("vex", [0.5, 3.0, 0.5]);
    t.sim.vex_set_limited_life(vex, 2);
    t.sim.run(1);
    assert_eq!(t.health(vex), 14.0);
    t.sim.run(1);
    assert_eq!(t.health(vex), 13.0, "starved for 1 when its life ran out");
    t.sim.run(19);
    assert_eq!(t.health(vex), 13.0);
    t.sim.run(1);
    assert_eq!(t.health(vex), 12.0, "and again 20 ticks later");
}

/// `Vex.tick` sets `noGravity` after each tick, so an idle vex with no AI does not fall; it
/// passes through blocks while ticking (`noPhysics`).
#[test]
fn vex_floats_and_passes_through_blocks() {
    let mut t = T::new();
    let opts = MobOptions { no_ai: true, ..MobOptions::default() };
    let vex = t.sim.summon_mob("vex", [0.5, 5.0, 0.5], &opts).unwrap();
    t.sim.run(2);
    let y = t.pos(vex)[1];
    t.sim.run(20);
    assert_eq!(t.pos(vex)[1], y);
}

/// `VexChargeAttackGoal`: with a target more than 2 blocks away, now and then
/// (`nextInt(reducedTickDelay(7)) == 0`) it charges at its eyes, and when its box meets the
/// target's it hits (`doHurtTarget`) and stops charging.
#[test]
fn vex_charges_and_stabs() {
    let mut t = T::new();
    let player = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let vex = t.spawn("vex", [0.5, 2.0, 0.5]);
    let charged = t.until(200, |t| t.sim.vex_charging(vex));
    assert!(charged.is_some(), "it charges");
    let hit = t.until(200, |t| t.health(player) < 20.0);
    assert!(hit.is_some(), "the charge lands");
    assert!(!t.sim.vex_charging(vex), "and the charge ends with the hit");
}

// Phantom.

/// `Phantom.getDefaultDimensions` scales by `1 + 0.15 * size`, and a size change sets the
/// attack damage to `6 + size` (`updatePhantomSizeInfo`).
#[test]
fn phantom_size() {
    let mut t = T::new();
    let ph = t.spawn("phantom", [0.5, 10.0, 0.5]);
    assert_eq!(t.sim.living_by_id(ph).unwrap().attributes.value("minecraft:attack_damage"), 2.0);
    t.sim.phantom_set_size(ph, 4);
    assert_eq!(t.sim.living_by_id(ph).unwrap().attributes.value("minecraft:attack_damage"), 10.0);
    let b = t.aabb(ph);
    let k = 1.0f32 + 0.15 * 4.0;
    assert_eq!(b[4] - b[1], (0.5f32 * k) as f64);
    assert_eq!(t.sim.phantom_size(ph), Some(4));
    // `Mth.clamp(size, 0, 64)`.
    t.sim.phantom_set_size(ph, 99);
    assert_eq!(t.sim.phantom_size(ph), Some(64));
}

/// `Phantom.finalizeSpawn`: the anchor is five above where it spawned. With no target it
/// circles (`PhantomCircleAroundAnchorGoal`): the move target is on a circle round the anchor.
#[test]
fn phantom_circles_its_anchor() {
    let mut t = T::new();
    let ph = t.spawn("phantom", [0.5, 30.0, 0.5]);
    assert_eq!(t.sim.phantom_anchor(ph), Some(Pos::new(0, 35, 0)));
    t.sim.run(5);
    let a = t.sim.phantom_anchor(ph).unwrap();
    let m = t.sim.phantom_move_target(ph).unwrap();
    let r = ((m[0] - a.x as f64).powi(2) + (m[2] - a.z as f64).powi(2)).sqrt();
    assert!((5.0..=16.0).contains(&r), "distance 5 to 15, plus one: {r}");
    assert!(!t.sim.phantom_swooping(ph));
}

/// `PhantomAttackPlayerTargetGoal` picks the player below, `PhantomAttackStrategyGoal` turns
/// to `SWOOP` after its sweep delay, and `PhantomSweepAttackGoal` dives; when the boxes meet it
/// bites for its 2 attack damage (on easy, `min(2 / 2 + 1, 2)` = 2) and circles again.
#[test]
fn phantom_swoops_and_bites() {
    let mut t = T::new();
    // Night, or it burns in the sun and gives up each swoop when hurt (`wasHurtRecently`).
    t.sim.set_clock(18000);
    let player = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let ph = t.spawn("phantom", [0.5, 20.0, 0.5]);
    assert!(t.until(600, |t| t.sim.phantom_swooping(ph)).is_some(), "it swoops");
    assert!(t.until(600, |t| t.health(player) < 20.0).is_some(), "the swoop lands");
    assert_eq!(t.health(player), 18.0);
    assert!(!t.sim.phantom_swooping(ph), "back to circling after the bite");
}

// Shulker.

/// `Shulker.setPos`: always at the bottom centre of a block (`floor(x) + 0.5, floor(y + 0.5),
/// floor(z) + 0.5`), attached by its bottom (`DEFAULT_ATTACH_FACE`), closed, and still.
#[test]
fn shulker_sits_in_its_block() {
    let mut t = T::new();
    let sh = t.summon("shulker", [2.2, 1.4, -3.7]);
    assert_eq!(t.pos(sh), [2.5, 1.0, -3.5]);
    assert_eq!(t.sim.shulker_attach_face(sh), Some(Dir::Down));
    assert_eq!(t.sim.shulker_peek(sh), Some(0));
    t.sim.run(40);
    assert_eq!(t.pos(sh), [2.5, 1.0, -3.5]);
}

/// `ShulkerPeekGoal`: with no target it now and then opens to 30; `updatePeekAmount` opens it
/// 0.05 a tick, its box grows out of its face (`getProgressAabb`), and it closes again, taking
/// the `covered` armour (+20) when it does.
#[test]
fn shulker_peeks() {
    let mut t = T::new();
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    assert!(t.until(2000, |t| t.sim.shulker_peek(sh) == Some(30)).is_some(), "it peeks");
    // The target is `30 * 0.01F`, which the steps of 0.05 are clamped to.
    assert!(t.until(10, |t| t.sim.shulker_open_amount(sh) == Some(30.0f32 * 0.01)).is_some());
    let open = t.sim.shulker_open_amount(sh).unwrap();
    // `getPhysicalPeek`, with `Math.sin` for `Mth.sin`'s table (close to 1e-4).
    let phys = 0.5 - ((0.5 + open) * std::f32::consts::PI).sin() * 0.5;
    let b = t.aabb(sh);
    let want = progress_aabb(1.0, Dir::Up, phys, t.pos(sh));
    assert!((b[4] - want[4]).abs() < 1.0e-4 && b[4] > 2.0, "{b:?} {want:?}");
    assert!(t.until(200, |t| t.sim.shulker_peek(sh) == Some(0)).is_some(), "it closes");
    assert_eq!(t.sim.living_by_id(sh).unwrap().attributes.value("minecraft:armor"), 20.0);
}

/// `Shulker.tick`: with nothing to hold on to (`canStayAt` fails for every face) it
/// `teleportSomewhere`s, to a block centre within 8 it can hold on to.
#[test]
fn shulker_teleports_when_its_block_goes() {
    let mut t = T::new();
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    t.put((0, 0, 0), "air");
    let moved = t.until(40, |t| t.pos(sh) != [0.5, 1.0, 0.5]);
    assert!(moved.is_some(), "it teleports");
    let p = t.pos(sh);
    assert_eq!([p[0].fract().abs(), p[2].fract().abs()], [0.5, 0.5]);
    assert_eq!(p[1].fract(), 0.0);
    assert!((p[0] - 0.5).abs() <= 8.0 && (p[1] - 1.0).abs() <= 8.0 && (p[2] - 0.5).abs() <= 8.0);
    let face = t.sim.shulker_attach_face(sh).unwrap();
    let at = Pos::new(p[0].floor() as i32, p[1] as i32, p[2].floor() as i32).offset(face);
    assert!(!t.sim.data().block_of(t.sim.get(at)).id.ends_with("air"), "held by {at:?}");
}

/// `ShulkerNearestAttackGoal` targets the player; `ShulkerAttackGoal` opens fully (100) and
/// fires a `ShulkerBullet` from its centre once its `attackTime` of 20 has run down. (The
/// `LookAtPlayerGoal` at priority 1 takes the look flag from it now and then, closing it.)
/// A hurt by a bullet while open (`hitByShulkerBullet`) teleports it, and with no other shulker
/// near (`failureChance` (1 - 1) / 5 = 0) always leaves a new one where it was. Stone every third
/// layer gives `teleportSomewhere` places to go on two layers in three.
#[test]
fn shulker_shoots_and_splits() {
    let mut t = T::new();
    for x in -10..=10 {
        for z in -10..=10 {
            for y in -9..=12 {
                t.put((x, y, z), if y % 3 == 0 { "stone" } else { "air" });
            }
        }
    }
    t.sim.add_player([0.5, 1.0, 6.5], &PlayerOptions::default());
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    let shot = |t: &T| t.sim.entities().iter().any(|e| e.alive && matches!(e.kind, EntityKind::ShulkerBullet(_)));
    assert!(t.until(600, shot).is_some(), "it shoots");
    assert_eq!(t.sim.shulker_peek(sh), Some(100), "open as it shoots");
    let b = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::ShulkerBullet(_))).unwrap().uid;
    assert!(t.sim.damage_entity_by(sh, "minecraft:mob_projectile", 1.0, b));
    assert_ne!(t.pos(sh), [0.5, 1.0, 0.5], "it teleports");
    assert_eq!(t.sim.shulker_peek(sh), Some(0), "closed by the move");
    assert_eq!(t.count("minecraft:shulker"), 2, "a new shulker where it was");
    let new = t
        .sim
        .entities()
        .iter()
        .find(|e| e.uid != sh && matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:shulker"))
        .unwrap();
    assert_eq!(new.pos, [0.5, 1.0, 0.5]);
}

/// `Shulker.tick`: one attached by its bottom steps on the brittle ice below, which cracks once
/// every 24 ticks; one attached to the block beside it does not.
#[test]
fn a_shulker_cracks_the_brittle_ice_below_it() {
    for (face, cracked) in [("0b", true), ("4b", false)] {
        let mut t = T::new();
        t.put((0, 1, 0), "brittle_ice[age=0]");
        t.put((-1, 2, 0), "stone");
        let tag = from_snbt(&format!("{{id:\"minecraft:shulker\",AttachFace:{face}}}")).unwrap();
        t.sim.load_entity(&tag, Some([0.5, 2.0, 0.5])).unwrap();
        t.sim.run(2);
        let ice = t.sim.get(Pos::new(0, 1, 0));
        let age = t.sim.data().id_of(&BlockState::parse(&format!("brittle_ice[age={}]", cracked as i32)).unwrap()).unwrap();
        assert_eq!(ice, age, "{face}");
    }
}

/// `Shulker.hurtServer`: closed, an `AbstractArrow` (here a trident) does nothing.
#[test]
fn closed_shulker_ignores_arrows() {
    let mut t = T::new();
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    let arrow = t.sim.summon_trident([0.5, 5.0, 0.5], [0.0; 3], 0, Pickup::Disallowed);
    assert!(!t.sim.damage_entity_by(sh, "minecraft:trident", 4.0, arrow));
    assert_eq!(t.health(sh), 30.0);
}

// Ender dragon.

/// `EnderDragon`'s constructor makes eight parts, each an entity with its own id after the
/// dragon's, so the next entity's id is nine on.
#[test]
fn dragon_parts_take_ids() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 80.0, 0.5]);
    let parts = t.sim.dragon_parts(d);
    let names: Vec<&str> = parts.iter().map(|p| p.name).collect();
    assert_eq!(names, ["head", "neck", "body", "tail", "tail", "tail", "wing", "wing"]);
    let ids: Vec<u64> = parts.iter().map(|p| p.id).collect();
    assert_eq!(ids, (1..=8).map(|k| d + k).collect::<Vec<_>>());
    let next = t.summon("endermite", [0.5, 1.0, 0.5]);
    assert_eq!(next, d + 9);
}

/// `EnderDragonPhaseManager`'s constructor starts it hovering, which holds where it is
/// (`DragonHoverPhase`); `/data`'s `DragonPhase` 0 is the holding pattern, which flies it round
/// the inner rings of nodes (radius 40 and 20, at least at 73) with no fight, up to 20 above
/// a node.
#[test]
fn dragon_hovers_then_holds_a_pattern() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 80.0, 0.5]);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::Hover));
    t.sim.run(1);
    assert_eq!(t.sim.dragon_fly_target(d), Some([0.5, 80.0, 0.5]));
    t.sim.dragon_set_phase(d, DragonPhase::by_id(0));
    t.sim.run(1);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::HoldingPattern));
    let target = t.sim.dragon_fly_target(d).expect("a node to fly to");
    let r = (target[0] * target[0] + target[2] * target[2]).sqrt();
    assert!((r - 20.0).abs() <= 1.5 || (r - 40.0).abs() <= 1.5, "on an inner ring: {target:?}");
    assert!((73.0..=93.0).contains(&target[1]), "{target:?}");
    // Its parts follow it: the body half a block behind its middle.
    let body = &t.sim.dragon_parts(d)[2];
    let p = t.pos(d);
    assert!(((body.pos[0] - p[0]).powi(2) + (body.pos[2] - p[2]).powi(2)).sqrt() < 0.51);
}

/// `DragonLandingPhase`: at the podium (the floor's top at the fight origin, here 0 0 0) it
/// sits to scan (`SITTING_SCANNING`); `DragonSittingScanningPhase` with nobody about takes off
/// after 100 ticks (`TAKEOFF`). A phase changed in `doServerTick` ticks again at once
/// (`aiStep`), so the landing tick is the first of the 100.
#[test]
fn dragon_lands_scans_and_takes_off() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 1.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::Landing);
    t.sim.run(1);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingScanning));
    t.sim.run(98);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingScanning));
    t.sim.run(1);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::Takeoff));
}

/// `DragonSittingScanningPhase`: a player within 20 and level with it makes it roar after 25
/// ticks (`SITTING_ATTACKING`), and 41 ticks of that (`attackingTicks++ >= 40`) bring the flame
/// (`SITTING_FLAMING`), whose cloud comes on its tenth tick. Each new phase also ticks on the
/// tick it starts (`aiStep` runs a changed phase's `doServerTick` again).
#[test]
fn dragon_sits_roars_and_flames() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 1.0, 0.5]);
    t.sim.add_player([0.5, 1.0, 12.5], &PlayerOptions::default());
    t.sim.dragon_set_phase(d, DragonPhase::SittingScanning);
    t.sim.run(25);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingScanning));
    t.sim.run(1);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingAttacking));
    t.sim.run(39);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingAttacking));
    t.sim.run(1);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::SittingFlaming));
    let clouds =
        |t: &T| t.sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::AreaEffectCloud(_))).count();
    t.sim.run(8);
    assert_eq!(clouds(&t), 0);
    t.sim.run(1);
    assert_eq!(clouds(&t), 1, "the flame on the tenth tick");
}

/// `EnderDragon.checkCrystals`: now and then (`nextInt(10) == 0`) the nearest crystal within 32
/// becomes its crystal, which then heals it a point every tick that is a multiple of 10.
#[test]
fn dragon_heals_from_its_crystal() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 80.0, 0.5]);
    let c = t.sim.summon_end_crystal([6.5, 80.0, 6.5]);
    t.sim.living_by_id_mut(d).unwrap().health = 100.0;
    assert!(t.until(200, |t| t.sim.dragon_nearest_crystal(d) == Some(c)).is_some());
    let h = t.health(d);
    t.sim.run(100);
    assert_eq!(t.health(d), h + 10.0);
}

/// `EnderDragon.hurt`: the body takes `damage / 4 + min(damage, 1)`; only a player's damage
/// (or `always_hurts_ender_dragons`) hurts it. Not sitting, a killing blow leaves it at 1 to die
/// (`handleKillingBlow`: `DYING`).
#[test]
fn dragon_hurt_and_killing_blow() {
    let mut t = T::new();
    let player = t.sim.add_player([30.5, 1.0, 0.5], &PlayerOptions::default());
    let d = t.summon("ender_dragon", [0.5, 80.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::HoldingPattern);
    assert!(t.sim.damage_entity(d, "minecraft:generic", 40.0));
    assert_eq!(t.health(d), 200.0, "no player, no harm");
    assert!(t.sim.damage_entity_by(d, "minecraft:player_attack", 40.0, player));
    assert_eq!(t.health(d), 200.0 - (40.0 / 4.0 + 1.0));
    t.sim.run(20);
    assert!(t.sim.damage_entity_by(d, "minecraft:player_attack", 2000.0, player));
    assert_eq!(t.health(d), 1.0);
    assert_eq!(t.sim.dragon_phase(d), Some(DragonPhase::Dying));
    assert!(t.alive(d));
}

/// `DragonDeathPhase` at the podium sets its health to 0; `EnderDragon.tickDeath` then raises
/// it 0.1 a tick and gives 40 experience every fifth tick after 150 and 100 at 200, when it is
/// gone: 500 in all.
#[test]
fn dragon_dies_at_the_podium() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 3.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::Dying);
    t.sim.run(1);
    assert_eq!(t.health(d), 0.0);
    t.sim.run(199);
    assert!(t.alive(d));
    assert_eq!(t.sim.dragon_death_time(d), Some(199));
    t.sim.run(1);
    assert!(!t.alive(d));
    let xp: i32 = t
        .sim
        .entities()
        .iter()
        .filter(|e| e.alive)
        .map(|e| match e.kind {
            EntityKind::ExperienceOrb { value, count, .. } => value * count,
            _ => 0,
        })
        .sum();
    assert_eq!(xp, 500);
}

/// `DragonSittingFlamingPhase`: the breath of a sitting dragon is a cloud of instant damage. It
/// waits 20 ticks (`AreaEffectCloud.DEFAULT_WAIT_TIME`), then hurts by `(int)(0.5 * 6 + 0.5)`
/// every 20 (`reapplicationDelay`), and goes with the phase.
#[test]
fn a_sitting_dragon_s_breath_hurts() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 1.0, 0.5]);
    t.sim.run(1);
    t.sim.dragon_set_phase(d, DragonPhase::SittingFlaming);
    let cloud = |t: &T| {
        let c = t.sim.entities().iter().find(|e| e.alive && matches!(e.kind, EntityKind::AreaEffectCloud(_)));
        c.map(|e| e.pos)
    };
    t.until(12, |t| cloud(t).is_some()).expect("a cloud");
    let at = cloud(&t).unwrap();
    // Away from the head, on the side it breathes to.
    let len = ((at[0] - 0.5).powi(2) + (at[2] - 0.5).powi(2)).sqrt();
    let to = [at[0] + (at[0] - 0.5) / len * 2.0, at[1], at[2] + (at[2] - 0.5) / len * 2.0];
    let still = MobOptions { no_ai: true, ..MobOptions::default() };
    let pig = t.sim.summon_mob("pig", to, &still).unwrap();
    let mut hits = Vec::new();
    let mut last = t.health(pig);
    for n in 1..=65 {
        t.sim.run(1);
        let now = t.health(pig);
        if now != last {
            hits.push((n, last - now));
            last = now;
        }
    }
    assert_eq!(hits.iter().map(|h| h.1).collect::<Vec<_>>(), [3.0, 3.0, 3.0], "{hits:?}");
    assert!((19..=21).contains(&hits[0].0) && hits[1].0 - hits[0].0 == 20 && hits[2].0 - hits[1].0 == 20, "{hits:?}");
    // The phase ends 200 ticks after it began, and `end` takes the cloud away.
    t.until(140, |t| t.sim.dragon_phase(d) != Some(DragonPhase::SittingFlaming)).expect("the next phase");
    t.sim.run(1);
    assert!(cloud(&t).is_none());
}

// The dragon's parts, which are struck in its place.

fn part(t: &T, dragon: u64, k: usize) -> ([f64; 6], u64) {
    let p = &t.sim.dragon_parts(dragon)[k];
    (p.aabb(), p.id)
}

/// `Player.attack` on an `EnderDragonPart`: a fist's 1 hurts in full at the head and as
/// `1 / 4 + min(1, 1)` at a wing.
#[test]
fn a_player_hits_the_part_it_aims_at() {
    for (k, harm) in [(0, 1.0), (6, 1.25)] {
        let mut t = T::new();
        let d = t.summon("ender_dragon", [0.5, 1.0, 0.5]);
        t.sim.dragon_set_phase(d, DragonPhase::SittingScanning);
        t.sim.run(2);
        let (b, id) = part(&t, d, k);
        let p = t.sim.add_player([b[0], b[4], b[2]], &PlayerOptions::default());
        t.sim.run(1);
        let before = t.health(d);
        t.sim.living_by_id_mut(p).unwrap().player.as_mut().unwrap().attack_strength_ticker = 100;
        assert!(t.sim.player_attack(p, id));
        assert_eq!(before - t.health(d), harm, "part {k}");
    }
}

/// `ProjectileUtil.getEntityHitResult` finds the parts, which are not living: an arrow hurts the
/// dragon and does not stick in it.
#[test]
fn an_arrow_hits_a_part_of_the_dragon() {
    let mut t = T::new();
    let p = t.sim.add_player([30.5, 1.0, 0.5], &PlayerOptions::default());
    let d = t.summon("ender_dragon", [0.5, 60.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::HoldingPattern);
    t.sim.run(5);
    let (b, _) = part(&t, d, 2);
    let above = [(b[0] + b[3]) / 2.0, b[4] + 1.5, (b[2] + b[5]) / 2.0];
    let arrow = Stack { item: "minecraft:arrow".into(), count: 1, max: 64, components: None };
    let arrow = t.sim.summon_projectile(arrow, above, [0.0, -3.0, 0.0], Some(p)).unwrap();
    t.sim.run(1);
    assert!(!t.sim.entities().iter().any(|e| e.uid == arrow && e.alive));
    // `ceil(3 * 2) = 6` to the body.
    assert_eq!(t.health(d), 200.0 - (6.0 / 4.0 + 1.0));
    assert_eq!(t.sim.living_by_id(d).unwrap().arrows, 0);
}

/// `ServerExplosion.hurtEntities` reaches a part though the dragon itself stands too far off.
#[test]
fn an_explosion_hurts_the_dragon_by_a_part() {
    let mut t = T::new();
    let d = t.summon("ender_dragon", [0.5, 60.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::SittingScanning);
    t.sim.run(2);
    let (b, _) = part(&t, d, 0);
    let head = [(b[0] + b[3]) / 2.0, b[1], (b[2] + b[5]) / 2.0];
    let at = t.pos(d);
    let out = [head[0] - at[0], head[2] - at[2]];
    let len = (out[0] * out[0] + out[1] * out[1]).sqrt();
    let far = [at[0] + out[0] / len * 9.5, head[1], at[2] + out[1] / len * 9.5];
    t.sim.summon_tnt(far, [0.0; 3], 1, 5000);
    t.sim.run(1);
    assert!(t.health(d) < 200.0);
}

/// `EntitySectionStorage.forEachAccessibleNonEmptySection`: a search looks in the sections up to
/// 2 blocks across from its box, so one beside a huge slime misses it when it stands in a
/// section further off.
#[test]
fn a_search_misses_a_huge_slime_in_a_far_section() {
    for (x, hit) in [(1.0, false), (9.0, true)] {
        let mut t = T::new();
        let tag = from_snbt("{id:\"minecraft:slime\",Size:19,NoAI:1b}").unwrap();
        let slime = t.sim.load_entity(&tag, Some([x, 1.0, 0.5])).unwrap();
        assert!((t.aabb(slime)[0] - (x - 5.2)).abs() < 0.01);
        let arrow = Stack { item: "minecraft:arrow".into(), count: 1, max: 64, components: None };
        let before = t.health(slime);
        t.sim.summon_projectile(arrow, [x - 5.5, 4.0, 0.5], [0.8, 0.0, 0.0], None).unwrap();
        t.sim.run(1);
        assert_eq!(t.health(slime) < before, hit, "standing at {x}");
    }
}

/// Puts a player holding `item` `off` blocks out from the middle of part `k`, on the side away
/// from the dragon, looking at it.
fn facing_part(t: &mut T, dragon: u64, k: usize, off: f64, item: &str) -> u64 {
    let (b, _) = part(t, dragon, k);
    let mid = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
    let at = t.pos(dragon);
    let out = [mid[0] - at[0], mid[2] - at[2]];
    let len = out[0].hypot(out[1]);
    let out = out.map(|c| c / len);
    let main_hand = Some(t.sim.held(item));
    let feet = [mid[0] + out[0] * off, mid[1] - 1.62, mid[2] + out[1] * off];
    let p = t.sim.add_player(feet, &PlayerOptions { main_hand, creative: true, ..Default::default() });
    // It looks along `-out`: `(-sin(yaw), cos(yaw))`.
    t.sim.set_player_rotation(p, out[0].atan2(-out[1]).to_degrees() as f32, 0.0);
    p
}

fn sitting_dragon(t: &mut T) -> u64 {
    let d = t.summon("ender_dragon", [0.5, 20.0, 0.5]);
    t.sim.dragon_set_phase(d, DragonPhase::SittingScanning);
    t.sim.run(2);
    d
}

/// `ProjectileUtil.getHitEntitiesAlong` finds the parts: a thrust of 1 and iron's 2 at the head,
/// which takes it in full, though the dragon itself cannot be hit.
#[test]
fn a_spear_thrusts_at_the_dragon_s_head() {
    let mut t = T::new();
    let d = sitting_dragon(&mut t);
    let p = facing_part(&mut t, d, 0, 3.0, "iron_spear");
    t.sim.run(1);
    t.sim.living_by_id_mut(p).unwrap().player.as_mut().unwrap().attack_strength_ticker = 100;
    let before = t.health(d);
    assert!(t.sim.player_stab(p));
    assert_eq!(before - t.health(d), 3.0);
}

/// `FishingHook.setHookedEntity` takes a part, which it follows at `getY(0.8)` and holds even
/// when the dragon is gone, as an `EnderDragonPart` is never removed.
#[test]
fn a_bobber_hooks_a_part_of_the_dragon() {
    let mut t = T::new();
    let d = sitting_dragon(&mut t);
    let p = facing_part(&mut t, d, 0, 4.0, "fishing_rod");
    t.sim.player_use_item(p, Slot::MainHand);
    t.sim.run(12);
    let (bobber, hook) = t.sim.fishing_hook(p).expect("a bobber");
    let hooked = hook.hooked().expect("a part");
    let on = |t: &T| {
        let part = t.sim.dragon_parts(d).into_iter().find(|q| q.id == hooked).expect("one of its parts");
        [part.pos[0], part.pos[1] + part.height as f64 * 0.8, part.pos[2]]
    };
    assert_eq!(t.pos(bobber), on(&t));
    t.sim.living_by_id_mut(d).unwrap().health = 0.0;
    let mut last = on(&t);
    for _ in 0..300 {
        t.sim.run(1);
        if !t.alive(d) {
            break;
        }
        last = on(&t);
    }
    assert!(!t.alive(d));
    t.sim.run(5);
    assert_eq!(t.sim.fishing_hook(p).expect("the bobber").1.hooked(), Some(hooked));
    let at = t.pos(bobber);
    assert!((0..3).all(|k| (at[k] - last[k]).abs() < 0.2), "{at:?} {last:?}");
}

/// `FishingHook.retrieve`: 5 damage to the rod for a part, as for any entity but an item.
#[test]
fn reeling_in_a_part_wears_the_rod() {
    let mut t = T::new();
    let d = sitting_dragon(&mut t);
    let p = facing_part(&mut t, d, 0, 4.0, "fishing_rod");
    t.sim.living_by_id_mut(p).unwrap().player.as_mut().unwrap().creative = false;
    t.sim.player_use_item(p, Slot::MainHand);
    t.sim.run(12);
    assert!(t.sim.fishing_hook(p).expect("a bobber").1.hooked().is_some());
    t.sim.player_use_item(p, Slot::MainHand);
    let rod = t.sim.living_by_id(p).unwrap().item(Slot::MainHand).cloned().unwrap();
    assert_eq!(damage_value(&rod), 5);
}

/// `onPeekAmountChange` moves what the lid meets by each type's own `move`: a minecart feels the
/// blocks it comes into at once (`AbstractMinecart.move`), before its next tick, and an item frame
/// breaks (`BlockAttachedEntity.move`).
#[test]
fn an_opening_shulker_pushes_things_their_own_way() {
    let mut t = T::new();
    t.put((-1, 1, 0), "stone");
    // Before the shulker, so each tick ends with the push.
    let cart = t.sim.summon_minecart("minecart", [1.495, 1.0, 0.5], [0.0; 3]).unwrap();
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    t.sim.shulker_set_attach_face(sh, Dir::West);
    t.put((2, 1, 0), "tripwire");
    let met = t.until(2000, |t| t.aabb(cart)[3] > 2.0 + 1.0e-6);
    assert!(met.is_some(), "it peeks and pushes the minecart");
    let wire = t.sim.data().get(t.sim.get(Pos::new(2, 1, 0)), "powered").unwrap().to_string();
    assert_eq!(wire, "true", "{:?}", t.aabb(cart));

    let mut t = T::new();
    t.put((-1, 1, 0), "stone");
    t.put((1, 1, -1), "stone");
    let frame = r#"{id:"minecraft:item_frame",block_pos:[I;1,1,0],Facing:3b}"#;
    let frame = t.sim.load_attached(&rdk_core::nbt::from_snbt(frame).unwrap()).unwrap();
    let sh = t.summon("shulker", [0.5, 1.0, 0.5]);
    t.sim.shulker_set_attach_face(sh, Dir::West);
    let there = |t: &T| t.sim.entities().iter().any(|e| e.uid == frame && e.alive);
    assert!(there(&t));
    assert!(t.until(2000, |t| t.sim.shulker_open_amount(sh) == Some(30.0f32 * 0.01)).is_some(), "it peeks");
    assert!(!there(&t));
}
