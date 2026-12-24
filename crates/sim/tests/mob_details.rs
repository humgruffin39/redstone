use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::mob::brain::behaviors::poi::interact_with_door;
use rdk_sim::mob::brain::{Memory, MemoryValue, OneShot};
use rdk_sim::mob::goal::Goal;
use rdk_sim::mob::goals::{HurtByTargetGoal, PanicGoal};
use rdk_sim::mob::kinds::villager::SocializeAtBell;
use rdk_sim::mob::kinds::{Spell, SpellcasterUseSpellGoal, bee_ext};
use rdk_sim::world::Stack;
use rdk_sim::{Climate, Dimension, EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot, TemperatureModifier};
use std::sync::{Arc, OnceLock};

fn load() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(load())).clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        T::within(data(), Dimension::Overworld)
    }

    fn within(data: Arc<GameData>, dimension: Dimension) -> T {
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        rules.set_dimension(&data, dimension);
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        t.fill((-12, 0, -12), (12, 0, 12), "stone");
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn fill(&mut self, from: (i32, i32, i32), to: (i32, i32, i32), text: &str) {
        for x in from.0..=to.0 {
            for y in from.1..=to.1 {
                for z in from.2..=to.2 {
                    self.put((x, y, z), text);
                }
            }
        }
    }

    /// Like `EntityType.create`, without `finalizeSpawn`.
    fn create(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let opts = MobOptions { reason: None, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    /// Like `create`, with `NoAI`.
    fn still(&mut self, id: &str, at: [f64; 3]) -> u64 {
        let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities()[self.idx(uid)].pos
    }

    fn items(&self) -> Vec<String> {
        let item = |e: &rdk_sim::Entity| match &e.kind {
            EntityKind::Item { stack, .. } if e.alive => Some(stack.item.clone()),
            _ => None,
        };
        self.sim.entities().iter().filter_map(item).collect()
    }
}

fn stack(item: &str) -> Stack {
    Stack { item: item.into(), count: 1, max: 1, components: None }
}

/// `CamelHusk.isMobControlled` is `getFirstPassenger() instanceof Mob`, so it includes a slime,
/// which steers nothing (`#non_controlling_rider`).
#[test]
fn any_mob_on_a_camel_husk_keeps_a_lead_off() {
    for rider in [None, Some("slime"), Some("zombie")] {
        let mut t = T::new();
        let camel = t.still("camel_husk", [0.5, 1.0, 0.5]);
        if let Some(id) = rider {
            let r = t.still(id, [0.5, 1.0, 0.5]);
            assert!(t.sim.start_riding(r, camel));
        }
        let held = Some(Stack { item: "minecraft:lead".into(), count: 1, max: 64, components: None });
        let p = t.sim.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: held, ..Default::default() });
        t.sim.interact_mob(camel, p, Slot::MainHand);
        assert_eq!(t.sim.leash_holder_of(camel) == Some(p), rider.is_none(), "{rider:?}");
    }
}

/// `Strider.getControllingPassenger` calls `isSaddled`, which needs
/// `hasValidEquippableItemForSlot(SADDLE)`.
#[test]
fn a_strider_is_steered_only_with_a_saddle() {
    for (item, steers) in [("minecraft:stone", false), ("minecraft:saddle", true)] {
        let mut t = T::new();
        let s = t.create("strider", [0.5, 1.0, 0.5]);
        let i = t.idx(s);
        t.sim.mob_set_item_slot(i, Slot::Saddle, Some(stack(item)));
        let held = Some(stack("minecraft:warped_fungus_on_a_stick"));
        let p = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: held, ..Default::default() });
        assert!(t.sim.start_riding(p, s));
        let (i, j) = (t.idx(s), t.idx(p));
        assert_eq!(t.sim.mob_kind(i).controlling_player(&t.sim, i), steers.then_some(j), "{item}");
    }
}

/// `AbstractSkeleton.rideTick` and `Drowned.rideTick`.
#[test]
fn a_riding_skeletons_body_turns_with_its_mount() {
    for rider in ["skeleton", "drowned"] {
        let mut t = T::new();
        t.sim.set_clock(18000);
        let spider = t.create("spider", [0.5, 1.0, 0.5]);
        let r = t.create(rider, [0.5, 1.0, 0.5]);
        assert!(t.sim.start_riding(r, spider));
        t.sim.living_by_id_mut(spider).unwrap().y_body_rot = 120.0;
        for _ in 0..40 {
            t.sim.run(1);
            let body = |uid| t.sim.living_by_id(uid).unwrap().y_body_rot;
            assert_eq!(body(r), body(spider), "{rider}");
        }
    }
}

/// `Shulker.startRiding` sets the face to `DOWN`, and `Shulker.stopRiding` sets `yBodyRot` to 0.
#[test]
fn a_shulker_that_rides_holds_on_downward() {
    let mut t = T::new();
    let pig = t.still("pig", [0.5, 1.0, 0.5]);
    let sh = t.still("shulker", [2.5, 1.0, 0.5]);
    t.sim.shulker_set_attach_face(sh, Dir::Up);
    assert!(t.sim.start_riding(sh, pig));
    assert_eq!(t.sim.shulker_attach_face(sh), Some(Dir::Down));
    t.sim.living_by_id_mut(sh).unwrap().y_body_rot = 77.0;
    t.sim.stop_riding(sh);
    assert_eq!(t.sim.living_by_id(sh).unwrap().y_body_rot, 0.0);
}

/// `Shulker.teleportSomewhere` calls `Entity.unRide`, which ejects the rider.
#[test]
fn a_teleporting_shulker_drops_its_rider() {
    let mut t = T::new();
    let sh = t.create("shulker", [0.5, 1.0, 0.5]);
    let rider = t.still("rabbit", [0.5, 2.0, 0.5]);
    assert!(t.sim.start_riding(rider, sh));
    t.sim.run(1);
    t.put((0, 0, 0), "air");
    let moved = (0..40).any(|_| {
        t.sim.run(1);
        t.pos(sh) != [0.5, 1.0, 0.5]
    });
    assert!(moved, "it teleports");
    assert_eq!(t.sim.vehicle_of(rider), None);
}

/// `HappyGhastBodyRotationControl.clientTick`.
#[test]
fn a_ridden_happy_ghast_looks_where_it_faces() {
    let mut t = T::new();
    let g = t.create("happy_ghast", [0.5, 8.0, 0.5]);
    let pig = t.still("pig", [0.5, 8.0, 0.5]);
    assert!(t.sim.start_riding(pig, g));
    let l = t.sim.living_by_id_mut(g).unwrap();
    (l.y_rot, l.y_head_rot, l.y_body_rot) = (90.0, 60.0, 40.0);
    let i = t.idx(g);
    t.sim.mob_kind(i).body_tick(&mut t.sim, i);
    let l = t.sim.living_by_id(g).unwrap();
    assert_eq!((l.y_head_rot, l.y_body_rot), (90.0, 90.0));
}

/// `RandomFloatAroundGoal.chooseRandomPositionWithRestriction` calls `Mob.isWithinHome(Vec3)`,
/// which measures from the centre of the home's block.
#[test]
fn a_ghast_floats_within_its_home_by_its_blocks_middle() {
    for seed in 0..150 {
        let mut t = T::new();
        t.sim.seed(seed);
        let g = t.create("ghast", [0.5, 40.0, 0.5]);
        let i = t.idx(g);
        t.sim.mob_mut(i).restrict_to(Pos::new(0, 40, 0), 12);
        t.sim.run(2);
        let mc = &t.sim.mob(t.idx(g)).move_control;
        let d = [mc.wanted[0] - 0.5, mc.wanted[1] - 40.5, mc.wanted[2] - 0.5];
        let d = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        assert!(d < 144.0, "seed {seed}: {:?}", mc.wanted);
    }
}

/// `GhastMoveControl.canReach` visits only the blocks that the box sweeps through
/// (`BlockGetter.forEachBlockIntersectedBetween`). The first bush is off the diagonal way, but in
/// the box around it.
#[test]
fn a_happy_ghast_flies_past_what_is_off_its_way() {
    for (bush, flies) in [((12, 21, -1), true), ((6, 21, 6), false)] {
        let mut t = T::new();
        let g = t.create("happy_ghast", [0.5, 20.0, 0.5]);
        t.put(bush, "sweet_berry_bush[age=3]");
        let i = t.idx(g);
        t.sim.mob_mut(i).move_control.set_wanted_position(16.5, 20.0, 16.5, 1.0);
        t.sim.mob_kind(i).custom_move_tick(&mut t.sim, i);
        assert_eq!(t.sim.entities()[i].vel[0] > 0.0, flies, "{bush:?}");
    }
}

/// `HappyGhast.adultGhastSetup` makes a new `GhastMoveControl`.
#[test]
fn a_grown_happy_ghast_forgets_where_it_was_going() {
    let mut t = T::new();
    let opts = MobOptions { reason: None, no_ai: true, age: Some(-24000), ..Default::default() };
    let g = t.sim.summon_mob("happy_ghast", [0.5, 8.0, 0.5], &opts).unwrap();
    let i = t.idx(g);
    t.sim.mob_mut(i).move_control.set_wanted_position(9.5, 8.0, 0.5, 1.0);
    t.sim.mob_set_age(i, 0);
    assert!(!t.sim.mob(i).move_control.has_wanted());
}

/// `Entity.isInClouds` needs a visible `CLOUD_COLOR`, which only the overworld sets. A happy ghast
/// heals every 20 ticks in clouds, and every 600 elsewhere.
#[test]
fn only_the_overworlds_clouds_heal_a_happy_ghast() {
    for (dimension, health) in [(Dimension::Overworld, 12.0), (Dimension::TheEnd, 10.0)] {
        let mut t = T::within(data(), dimension);
        let g = t.still("happy_ghast", [0.5, 192.0, 0.5]);
        t.sim.living_by_id_mut(g).unwrap().health = 10.0;
        t.sim.run(41);
        assert_eq!(t.sim.living_by_id(g).unwrap().health, health, "{dimension:?}");
    }
}

/// `Evoker.EvokerAttackSpellGoal.performSpellCasting` uses the tables of `Mth.atan2`, `Mth.cos` and
/// `Mth.sin`, which differ from `Math`. The places come from the game's own code, for a target 6
/// east and 2.75 south.
#[test]
fn an_evokers_fangs_stand_where_the_games_tables_put_them() {
    let mut t = T::new();
    t.fill((-1, 0, -1), (20, 0, 12), "stone");
    let e = t.still("evoker", [0.5, 1.0, 0.5]);
    let p = t.sim.add_player([6.5, 1.0, 3.25], &PlayerOptions::default());
    let (i, j) = (t.idx(e), t.idx(p));
    t.sim.mob_set_target(i, Some(j));
    let mut goal = SpellcasterUseSpellGoal::new(Spell::Fangs);
    goal.start(&mut t.sim, i);
    let fangs = |t: &T| -> Vec<[f64; 3]> {
        t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::EvokerFangs { .. })).map(|e| e.pos).collect()
    };
    for _ in 0..40 {
        goal.tick(&mut t.sim, i);
    }
    let at = fangs(&t);
    assert_eq!(at.len(), 16);
    assert_eq!(at[0], [1.6363102495670319, 1.0, 1.0208637937903404]);
    assert_eq!(at[7], [9.590481996536255, 1.0, 4.666910350322723]);
    assert_eq!(at[15], [18.68096399307251, 1.0, 8.833820700645447]);
    // The angle is given in radians, and `EvokerFangs` turns it to degrees.
    let uid = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::EvokerFangs { .. })).unwrap().uid;
    let Some(rdk_core::nbt::Nbt::Compound(saved)) = t.sim.entity_data(uid) else { panic!() };
    let rdk_core::nbt::Nbt::List(rot) = &saved["Rotation"] else { panic!() };
    let rdk_core::nbt::Nbt::Float(yaw) = rot[0] else { panic!() };
    assert!((yaw - 2.75f32.atan2(6.0).to_degrees()).abs() < 1.0e-3, "{yaw}");
}

/// `Turtle.TurtleMoveControl.tick` uses `Mth.atan2`, which gives -11.30986 here, where `Math.atan2`
/// gives -11.309937.
#[test]
fn a_turtle_turns_by_the_games_atan2() {
    let mut t = T::new();
    let u = t.create("turtle", [0.5, 1.0, 0.5]);
    t.sim.run(2);
    let i = t.idx(u);
    assert!(t.sim.mob_move_to(i, [6.5, 1.0, 0.5], 1.0));
    let p = t.pos(u);
    t.sim.entities_mut_for_tests()[i].pos = [0.5, p[1], 0.5];
    t.sim.living_by_id_mut(u).unwrap().y_rot = 0.0;
    t.sim.mob_mut(i).move_control.set_wanted_position(0.75, p[1], 1.75, 1.0);
    t.sim.mob_kind(i).custom_move_tick(&mut t.sim, i);
    // `MoveControl.rotlerp` keeps the yaw from 0 to 360.
    assert_eq!(t.sim.living_by_id(u).unwrap().y_rot, -11.30986 + 360.0);
}

/// `WitherBoss.customServerAiStep` breaks in the order of `BlockPos.betweenClosed`: along x, then
/// y, then z.
#[test]
fn a_wither_breaks_blocks_from_north_to_south() {
    let mut t = T::new();
    // Bedrock is `#wither_immune`, so it keeps the wither in its block.
    t.fill((-1, 5, -1), (1, 5, 1), "bedrock");
    for (x, z) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        t.fill((x, 1, z), (x, 4, z), "bedrock");
    }
    t.fill((0, 0, 0), (0, 0, 0), "bedrock");
    let w = t.create("wither", [0.5, 1.0, 0.5]);
    t.put((1, 2, -1), "dirt");
    t.put((-1, 2, 1), "oak_planks");
    let cow = t.still("cow", [8.5, 1.0, 8.5]);
    assert!(t.sim.damage_entity_by(w, "minecraft:mob_attack", 5.0, cow));
    t.sim.run(25);
    assert_eq!(t.items(), ["minecraft:dirt", "minecraft:oak_planks"]);
}

/// `Ravager.aiStep` breaks in the order of `BlockPos.betweenClosed`.
#[test]
fn a_ravager_breaks_leaves_from_north_to_south() {
    let mut drops = 0;
    for seed in 0..60 {
        let mut t = T::new();
        t.sim.seed(seed);
        t.fill((2, 1, -2), (2, 3, 2), "obsidian");
        t.fill((-1, 1, -1), (1, 3, -1), "oak_leaves[distance=1,persistent=true,waterlogged=false]");
        t.fill((-1, 1, 1), (1, 3, 1), "birch_leaves[distance=1,persistent=true,waterlogged=false]");
        let r = t.create("ravager", [0.5, 1.0, 0.5]);
        t.sim.run(1);
        let i = t.idx(r);
        t.sim.entities_mut_for_tests()[i].vel = [2.0, 0.0, 0.0];
        t.sim.run(1);
        let saplings: Vec<String> = t.items().into_iter().filter(|i| i.ends_with("sapling")).collect();
        drops += saplings.len();
        assert!(saplings.is_sorted_by_key(|s| s == "minecraft:birch_sapling"), "seed {seed}: {saplings:?}");
    }
    assert!(drops > 20, "{drops}");
}

/// `Bee.BeeLocateHiveGoal.findNearbyHivesWithSpace` sorts what `PoiManager.getInRange` streams,
/// chunk by chunk along x and then z.
#[test]
fn a_bee_takes_the_first_of_two_hives_as_near() {
    let mut t = T::new();
    t.sim.set_clock(18000);
    t.put((-10, 5, 0), "beehive[facing=north,honey_level=0]");
    t.put((0, 5, -10), "beehive[facing=north,honey_level=0]");
    let b = t.create("bee", [0.5, 5.0, 0.5]);
    let found = (0..5).find_map(|_| {
        t.sim.run(1);
        bee_ext(&t.sim, b).unwrap().hive_pos
    });
    assert_eq!(found, Some(Pos::new(0, 5, -10)));
}

/// `DrownedGoToBeachGoal.isValidTarget` calls `BlockState.entityCanStandOn`: soul sand is sturdy,
/// but its collision shape does not fill the face. The goal also needs `getY() >= getSeaLevel() -
/// 3`, and the sea level of the Nether is 32.
#[test]
fn a_drowned_goes_to_a_beach_it_can_stand_on() {
    let cases = [
        (Dimension::TheNether, "stone", true),
        (Dimension::TheNether, "soul_sand", false),
        (Dimension::Overworld, "stone", false),
    ];
    for (dimension, beach, goes) in cases {
        let mut t = T::within(data(), dimension);
        t.sim.set_clock(18000);
        t.fill((-9, 28, -9), (9, 30, 9), beach);
        t.fill((-1, 29, -1), (1, 30, 1), "water[level=0]");
        let d = t.create("drowned", [0.5, 30.0, 0.5]);
        let went = (0..450).any(|_| {
            t.sim.run(1);
            t.sim.mob(t.idx(d)).goals.is_running("DrownedGoToBeachGoal")
        });
        assert_eq!(went, goes, "{dimension:?} {beach}");
    }
}

/// `PowderSnowBlock.getCollisionShape` is full for an entity above it in leather boots.
#[test]
fn powder_snow_is_a_beach_to_a_drowned_in_leather_boots() {
    for boots in ["minecraft:leather_boots", "minecraft:iron_boots"] {
        let mut t = T::within(data(), Dimension::TheNether);
        t.sim.set_clock(18000);
        t.fill((-9, 28, -9), (9, 28, 9), "powder_snow");
        t.fill((-1, 28, -1), (1, 28, 1), "stone");
        t.fill((-1, 29, -1), (1, 30, 1), "water[level=0]");
        let d = t.create("drowned", [0.5, 30.0, 0.5]);
        let i = t.idx(d);
        t.sim.mob_set_item_slot(i, Slot::Feet, Some(stack(boots)));
        let went = (0..60).any(|_| {
            t.sim.run(1);
            t.sim.mob(t.idx(d)).goals.is_running("DrownedGoToBeachGoal")
        });
        assert_eq!(went, boots == "minecraft:leather_boots", "{boots}");
    }
}

/// `Entity.distanceTo` rounds each difference to a float before squaring, which gives slightly less
/// than 1.75 here. Rounding at the end gives 1.75.
#[test]
fn distances_are_worked_out_in_floats() {
    let mut t = T::new();
    let a = t.still("frog", [0.0, 1.0, 0.0]);
    let b = t.still("slime", [1.1815478100296053, 1.0, 1.2909084535444322]);
    let (i, j) = (t.idx(a), t.idx(b));
    let exact = t.sim.dist_sqr_between(i, j).sqrt() as f32;
    assert_eq!((t.sim.distance_to(i, j) < 1.75, exact < 1.75), (true, false));
}

/// `EndermanLookForPlayerGoal.isAngerInducing` excludes a player for which `hasIndirectPassenger`
/// is true.
#[test]
fn an_enderman_minds_no_stare_from_its_riders() {
    use rdk_sim::mob::kinds::EndermanLookForPlayerGoal;
    for riding in [false, true] {
        let mut t = T::new();
        t.sim.set_clock(18000);
        let e = t.still("enderman", [0.5, 1.0, 0.5]);
        let pig = t.still("pig", [0.5, 5.0, 0.5]);
        let p = t.sim.add_player([0.5, 6.0, 0.5], &PlayerOptions::default());
        assert!(t.sim.start_riding(p, pig));
        if riding {
            assert!(t.sim.start_riding(pig, e));
        }
        // Straight down at the enderman's eyes.
        t.sim.set_player_rotation(p, 0.0, 90.0);
        let i = t.idx(e);
        assert_eq!(t.sim.has_indirect_passenger(i, t.idx(p)), riding);
        assert_eq!(EndermanLookForPlayerGoal::new().can_use(&mut t.sim, i), !riding);
    }
}

/// `Wolf.applyTamingSideEffects` lowers the maximum to 8 on load, but the health follows only with
/// `refreshDirtyAttributes` at the end of the tick.
#[test]
fn a_loaded_wild_wolf_keeps_its_health_until_it_ticks() {
    let mut t = T::new();
    let tag = r#"{id:"minecraft:wolf",NoAI:1b,Health:30f,attributes:[{id:"minecraft:max_health",base:40.0d}]}"#;
    let tag = rdk_core::nbt::from_snbt(tag).unwrap();
    let w = t.sim.load_entity(&tag, Some([0.5, 1.0, 0.5])).unwrap();
    let health = |t: &T| t.sim.living_by_id(w).unwrap().health;
    assert_eq!((health(&t), t.sim.living_by_id(w).unwrap().max_health()), (30.0, 8.0));
    t.sim.run(1);
    assert_eq!(health(&t), 8.0);
}

/// `Goat.dropHorn` uses `Mth.randomBetween`, `nextFloat() * (max - min) + min` in floats, where
/// `0.7F - 0.3F` is not `0.4F`.
#[test]
fn a_dropped_horn_flies_at_the_games_speed() {
    let mut seen = 0;
    for seed in 0..40 {
        let mut t = T::new();
        t.sim.seed(seed);
        let g = t.sim.summon_mob("goat", [0.5, 1.0, 0.5], &MobOptions::default()).unwrap();
        let (_, left, right) = t.sim.goat_state(g).unwrap();
        let mut r = t.sim.entity_random(g).unwrap();
        if !t.sim.goat_drop_horn(g) {
            continue;
        }
        let vel = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap().vel;
        // `nextBoolean()` if both horns are there, then the three speeds.
        if left && right {
            r.next_bool();
        }
        r.next_float();
        assert_eq!(vel[1], (r.next_float() * (0.7f32 - 0.3f32) + 0.3f32) as f64, "seed {seed}");
        seen += 1;
    }
    assert!(seen > 10, "{seen}");
}

/// `Sniffer.onDiggingComplete` remembers `getOnPos()`, which is `getOnPos(1.0E-5F)`, not the block
/// 0.2 below its feet.
#[test]
fn a_sniffer_remembers_the_block_it_stands_on() {
    let mut t = T::new();
    t.fill((-2, 1, -2), (2, 1, 2), "white_carpet");
    let s = t.create("sniffer", [0.5, 1.0625, 0.5]);
    t.sim.run(2);
    let i = t.idx(s);
    let b = t.sim.brain_mut(i);
    b.erase(Memory::WalkTarget);
    b.set(Memory::SnifferDigging, MemoryValue::Bool(true));
    b.set(Memory::SniffCooldown, MemoryValue::Unit);
    let explored = (0..400).find_map(|_| {
        t.sim.run(1);
        t.sim.sniffer_state(t.idx(s)).unwrap().1.first().copied()
    });
    assert_eq!(explored.map(|p| p.y), Some(1), "{explored:?}");
}

/// `TeleportRandomlyConsumeEffect.apply` clamps to `getMinY() + getLogicalHeight() - 1`, which is
/// 127 in the Nether.
#[test]
fn chorus_fruit_goes_no_higher_than_the_nethers_logical_height() {
    for (dimension, always_down) in [(Dimension::TheNether, true), (Dimension::Overworld, false)] {
        let mut landed = Vec::new();
        for seed in 0..20 {
            let mut t = T::within(data(), dimension);
            t.sim.seed(seed);
            t.fill((-9, 129, -9), (9, 129, 9), "stone");
            t.fill((-9, 124, -9), (9, 124, 9), "stone");
            let p = t.still("pig", [0.5, 130.0, 0.5]);
            let i = t.idx(p);
            if t.sim.eat_chorus_fruit(i) {
                landed.push(t.pos(p)[1]);
            }
        }
        assert!(landed.len() > 10);
        assert_eq!(landed.iter().all(|&y| y < 127.0), always_down, "{dimension:?} {landed:?}");
    }
}

/// `PathNavigation.createPath` gives no path below `level.getMinY()`, which is 0 in the Nether.
#[test]
fn no_path_starts_below_the_nether() {
    for (dimension, found) in [(Dimension::TheNether, false), (Dimension::Overworld, true)] {
        let mut t = T::within(data(), dimension);
        t.fill((-3, -2, -3), (6, -2, 3), "stone");
        let z = t.create("zombie", [0.5, -1.0, 0.5]);
        t.sim.entities_mut_for_tests().iter_mut().for_each(|e| e.on_ground = true);
        let i = t.idx(z);
        assert_eq!(t.sim.mob_create_path_at(i, [4.5, -1.0, 0.5], 0).is_some(), found, "{dimension:?}");
    }
}

/// `Biome.getHeightAdjustedTemperature(pos, seaLevel)` falls above `seaLevel + 17`.
#[test]
fn the_temperature_falls_above_the_dimensions_sea_level() {
    let c = Climate { has_precipitation: true, temperature: 0.2, temperature_modifier: TemperatureModifier::None };
    for d in Dimension::ALL {
        let sea = d.kind().sea_level;
        let fall = |y| c.temperature_at(Pos::new(17, y, -3), sea);
        assert_eq!(fall(sea + 17), 0.2, "{d:?}");
        // The noise at (17, -3) is positive, so the temperature falls from the next block on.
        assert!(fall(sea + 18) < 0.2, "{d:?}");
        let overworld = c.temperature_at(Pos::new(17, 103, -3), 63);
        assert!((fall(sea + 40) - overworld).abs() < 1.0e-6, "{d:?}");
    }
}

/// `Phantom.PhantomAttackStrategyGoal.setAnchorAboveTarget` puts the anchor 20 to 39 above the
/// player, but always above `getSeaLevel()`.
#[test]
fn a_phantoms_anchor_stays_above_the_dimensions_sea() {
    for (dimension, ys) in [(Dimension::Overworld, 64..=64), (Dimension::TheEnd, 21..=40)] {
        let mut t = T::within(data(), dimension);
        t.sim.set_clock(18000);
        let p = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
        let ph = t.create("phantom", [0.5, 20.0, 0.5]);
        let anchored = (0..200).any(|_| {
            t.sim.run(1);
            t.sim.mob_target(t.idx(ph)) == Some(t.idx(p))
        });
        assert!(anchored, "{dimension:?}: no target");
        t.sim.run(4);
        let y = t.sim.phantom_anchor(ph).expect("an anchor").y;
        assert!(ys.contains(&y), "{dimension:?}: {y}");
    }
}

/// `InteractWithDoor` reads the `PATH` memory, which keeps its path after the navigation has
/// dropped it.
#[test]
fn a_villager_opens_the_door_on_the_path_it_remembers() {
    let mut t = T::new();
    t.fill((3, 1, -4), (3, 3, 4), "stone");
    t.put((3, 1, 0), "oak_door[facing=east,half=lower,hinge=left,open=false,powered=false]");
    t.put((3, 2, 0), "oak_door[facing=east,half=upper,hinge=left,open=false,powered=false]");
    let v = t.create("villager", [0.5, 1.0, 0.5]);
    t.sim.run(2);
    let i = t.idx(v);
    let mut path = t.sim.mob_create_path_at(i, [6.5, 1.0, 0.5], 0).expect("a path");
    let door = Pos::new(3, 1, 0);
    while path.next_node_pos() != door {
        path.advance();
        assert!(!path.is_done(), "no door on {:?}", path.positions());
    }
    t.sim.mob_nav_stop(i);
    t.sim.brain_mut(i).set(Memory::Path, MemoryValue::Path);
    t.sim.mob_mut(i).nav.as_mut().unwrap().hold_path(None);
    assert!(t.sim.mob_move_to_path(i, Some(path), 0.5));
    t.sim.mob_nav_stop(i);
    assert!(t.sim.mob_nav_done(i));
    let time = t.sim.game_time() as i64;
    assert!(interact_with_door().try_start(&mut t.sim, i, time));
    let s = t.sim.get(door);
    assert_eq!(t.sim.data().get(s, "open"), Some("true"));
}

/// `SocializeAtBell` uses `NearestVisibleLivingEntities`, which tests the line of sight.
#[test]
fn a_villager_greets_only_whom_it_sees_at_the_bell() {
    for (wall, greets) in [(true, false), (false, true)] {
        let mut t = T::new();
        t.fill((-1, 1, -1), (3, 3, 1), "stone");
        t.fill((0, 1, 0), (0, 2, 0), "air");
        t.fill((2, 1, 0), (2, 2, 0), "air");
        if !wall {
            t.fill((1, 2, 0), (1, 2, 0), "air");
        }
        let v = t.create("villager", [0.5, 1.0, 0.5]);
        let other = t.create("villager", [2.5, 1.0, 0.5]);
        t.sim.run(25);
        let i = t.idx(v);
        let b = t.sim.brain_mut(i);
        assert!(b.has_memory(Memory::NearestVisibleLivingEntities));
        b.set(Memory::MeetingPoint, MemoryValue::Pos(Pos::new(0, 1, 0)));
        b.erase(Memory::InteractionTarget);
        let mut task = OneShot::boxed(SocializeAtBell);
        let time = t.sim.game_time() as i64;
        // It proceeds only if `nextInt(100) == 0`.
        let met = (0..3000).any(|_| {
            task.try_start(&mut t.sim, i, time);
            t.sim.brain(i).has_memory(Memory::InteractionTarget)
        });
        assert_eq!(met, greets, "wall {wall}");
        if met {
            assert_eq!(t.sim.brain(i).get_entity(Memory::InteractionTarget), Some(other));
        }
    }
}

/// `LivingEntity.resolveMobResponsibleForDamage` excludes `#no_anger`.
#[test]
fn a_villager_bears_no_grudge_for_harm_without_anger() {
    for (kind, reputation) in [("minecraft:mob_attack_no_aggro", 0), ("minecraft:mob_attack", -25)] {
        let mut t = T::new();
        let v = t.create("villager", [0.5, 1.0, 0.5]);
        let cow = t.still("cow", [4.5, 1.0, 0.5]);
        assert!(t.sim.damage_entity_by(v, kind, 1.0, cow));
        assert_eq!(t.sim.villager_reputation(t.idx(v), cow), reputation, "{kind}");
    }
}

/// `HurtByTargetGoal.alertOthers` skips mobs that are allied to the attacker (`isAlliedTo`).
#[test]
fn allies_of_the_attacker_are_not_alerted() {
    for (attacker, alerted) in [("vindicator", false), ("zombie", true)] {
        let mut t = T::new();
        let hurt = t.still("pillager", [0.5, 1.0, 0.5]);
        let other = t.still("pillager", [3.5, 1.0, 0.5]);
        let by = t.still(attacker, [0.5, 1.0, 3.5]);
        assert!(t.sim.damage_entity_by(hurt, "minecraft:mob_attack", 1.0, by));
        let i = t.idx(hurt);
        let mut goal = HurtByTargetGoal::new(Vec::new()).set_alert_others(Vec::new());
        goal.start(&mut t.sim, i);
        assert_eq!(t.sim.mob_target(i), Some(t.idx(by)), "{attacker}");
        assert_eq!(t.sim.mob_target(t.idx(other)).is_some(), alerted, "{attacker}");
    }
}

/// `MoveControl.isWalkable` asks `NodeEvaluator.getPathType(mob, pos)` for one block only, not for
/// all the blocks that the mob would fill.
#[test]
fn a_mob_strafes_under_a_low_ceiling_and_not_over_a_hole() {
    for (hole, right) in [(false, 0.5), (true, 0.0)] {
        let mut t = T::new();
        t.put((0, 2, 0), "stone");
        if hole {
            t.put((0, 0, 0), "air");
        }
        let s = t.still("skeleton", [0.5, 1.0, 0.5]);
        let i = t.idx(s);
        t.sim.mob_mut(i).move_control.strafe(0.5, 0.5);
        t.sim.default_move_tick(i);
        assert_eq!(t.sim.mob(i).move_control.strafe_right, right, "hole {hole}");
    }
}

/// `PanicGoal.canUse` looks for water only if `isOnFire()`, which is never true for a mob that is
/// immune to fire.
#[test]
fn only_a_burning_mob_panics_toward_water() {
    for (id, to_water) in [("pig", true), ("strider", false)] {
        let mut t = T::new();
        t.fill((2, 1, -1), (4, 1, 1), "stone");
        t.put((3, 1, 0), "water[level=0]");
        let m = t.still(id, [0.5, 1.0, 0.5]);
        let cow = t.still("cow", [-4.5, 1.0, 0.5]);
        t.sim.damage_entity_by(m, "minecraft:mob_attack", 1.0, cow);
        t.sim.set_entity_fire(m, 100);
        t.sim.entities_mut_for_tests().iter_mut().for_each(|e| e.on_ground = true);
        let i = t.idx(m);
        let mut goal = PanicGoal::new(1.25);
        assert!((0..50).any(|_| goal.can_use(&mut t.sim, i)), "{id} does not panic");
        assert_eq!(goal.pos == [3.0, 1.0, 0.0], to_water, "{id}: {:?}", goal.pos);
    }
}

/// `Zombie.doHurtTarget`: `igniteForSeconds(2 * (int)difficulty)` is 80 ticks at a difficulty of
/// 2.25, and `burning_time` halves it here. A zombified piglin is immune to fire.
#[test]
fn a_burning_zombie_ignites_its_target_for_its_burning_time() {
    let mut d = load();
    d.settings.difficulty = "hard".into();
    let d = Arc::new(d);
    for (id, fire) in [("zombie", 40), ("zombified_piglin", 0)] {
        let mut t = T::within(d.clone(), Dimension::Overworld);
        t.sim.set_clock(0);
        let z = t.still(id, [0.5, 1.0, 0.5]);
        // The chance is `difficulty * 0.3F`, which is 0.675.
        let lit = (0..12).map(|_| {
            let golem = t.still("iron_golem", [2.0, 1.0, 0.5]);
            t.sim.living_by_id_mut(golem).unwrap().attributes.set_base("minecraft:burning_time", 0.5);
            t.sim.set_entity_fire(z, 200);
            let (i, j) = (t.idx(z), t.idx(golem));
            assert!(t.sim.mob_do_hurt_target(i, j));
            t.sim.entity_fire(golem)
        });
        assert_eq!(lit.max(), Some(fire), "{id}");
    }
}

