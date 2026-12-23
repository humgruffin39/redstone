//! Item frames, paintings, leash knots and cushions: their boxes, their checks every hundred
//! ticks, breaking by explosions, projectiles and pistons, comparators reading frames, and
//! players placing and using them. Expected values are worked out from the game's code.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{AttachedKind, EntityKind, Rules, Sim, Wires, painting_size};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(dump())).clone()
}

fn dump() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor at y = 0; seed 1.
    fn new() -> T {
        T::with(data())
    }

    fn with(data: Arc<GameData>) -> T {
        let mut rules = Rules::detect(&data);
        rules.wires = Wires::Vanilla;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -4..8 {
            for z in -4..5 {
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

    fn set(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.set(Pos::new(at.0, at.1, at.2), s);
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    fn stack(&self, item: &str) -> Stack {
        let mut st = self.sim.held(item);
        st.count = 1;
        st
    }

    fn frame(&mut self, at: (i32, i32, i32), facing: Dir, item: Option<&str>, rotation: i32) -> u64 {
        let item = item.map(|i| self.stack(i));
        self.sim.summon_item_frame(false, Pos::new(at.0, at.1, at.2), facing, item, rotation)
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn entity(&self, uid: u64) -> &rdk_sim::Entity {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity")
    }

    fn items(&self, id: &str) -> Vec<[f64; 3]> {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive && stack.item == id => Some(e.pos),
                _ => None,
            })
            .collect()
    }

    fn frame_item(&self, uid: u64) -> Option<String> {
        match &self.sim.attached_by_id(uid).expect("a frame").kind {
            AttachedKind::ItemFrame { item, .. } => item.as_ref().map(|s| s.item.clone()),
            _ => None,
        }
    }
}

fn tag(text: &str) -> Nbt {
    from_snbt(text).expect("snbt")
}

/// `ItemFrame.createBoundingBox`: 0.75 square and a sixteenth deep, against the block behind;
/// the entity sits at the box's centre.
#[test]
fn an_item_frame_box_lies_against_the_block_behind() {
    let mut t = T::new();
    let north = t.frame((0, 1, 0), Dir::North, None, 0);
    let e = t.entity(north);
    assert_eq!(e.aabb(), [0.125, 1.125, 0.9375, 0.875, 1.875, 1.0]);
    assert_eq!(e.pos, [0.5, 1.5, 0.96875]);
    let up = t.frame((2, 1, 0), Dir::Up, None, 0);
    assert_eq!(t.entity(up).aabb(), [2.125, 1.0, 0.125, 2.875, 1.0625, 0.875]);
    // A map fills the whole face.
    let mut map = t.stack("minecraft:filled_map");
    map.components = Some("{\"minecraft:map_id\":3}".to_string());
    let with_map = t.sim.summon_item_frame(true, Pos::new(4, 1, 0), Dir::East, Some(map), 0);
    assert_eq!(t.entity(with_map).aabb(), [4.0, 1.0, 0.0, 4.0625, 2.0, 1.0]);
}

/// `Painting.calculateBoundingBox`: even sizes shift half a block to the left (counter-clockwise
/// of the facing) and up.
#[test]
fn a_painting_box_grows_left_and_up_for_even_sizes() {
    let mut t = T::new();
    let pool = t.sim.summon_painting(Pos::new(0, 1, 0), Dir::South, "pool").unwrap();
    assert_eq!(t.entity(pool).aabb(), [0.0, 1.0, 0.0, 2.0, 2.0, 0.0625]);
    let pointer = t.sim.summon_painting(Pos::new(0, 1, 0), Dir::West, "minecraft:pointer").unwrap();
    // West's left is south: z from 0.5 + 0.5 - 2 to 0.5 + 0.5 + 2; y from 1.5 + 0.5 - 2.
    assert_eq!(t.entity(pointer).aabb(), [0.9375, 0.0, -1.0, 1.0, 4.0, 3.0]);
    assert!(t.sim.summon_painting(Pos::new(0, 1, 0), Dir::Up, "pool").is_none());
    assert!(t.sim.summon_painting(Pos::new(0, 1, 0), Dir::North, "nope").is_none());
    assert_eq!(painting_size("skeleton"), Some((4, 3)));
}

/// `LeashFenceKnotEntity.recalculateBoundingBox`: 0.375 wide and half a block tall, 0.375 up the
/// fence.
#[test]
fn a_leash_knot_sits_on_its_fence() {
    let mut t = T::new();
    t.put((0, 1, 0), "oak_fence");
    let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
    assert_eq!(t.entity(knot).aabb(), [0.3125, 1.375, 0.3125, 0.6875, 1.875, 0.6875]);
    assert_eq!(t.entity(knot).pos, [0.5, 1.375, 0.5]);
    t.sim.run(101);
    assert!(t.alive(knot));
    // Without the fence it goes at the next check, dropping nothing.
    t.set((0, 1, 0), "air");
    t.sim.run(100);
    assert!(t.alive(knot));
    t.sim.run(1);
    assert!(!t.alive(knot));
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::Item { .. })));
}

/// `BlockAttachedEntity.tick`: the check runs when `ticksSinceLastCheck++ >= 100`, so on the
/// 101st tick; with the block behind gone the frame breaks and drops itself and its item 0.15
/// out from the wall (`HangingEntity.spawnAtLocation`).
#[test]
fn an_item_frame_breaks_on_its_check_when_its_block_is_gone() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let f = t.frame((0, 1, 0), Dir::North, Some("minecraft:diamond"), 0);
    t.set((0, 1, 1), "air");
    t.sim.run(100);
    assert!(t.alive(f));
    t.sim.run(1);
    assert!(!t.alive(f));
    let z = 0.96875 + (-0.15f32) as f64;
    assert_eq!(t.items("minecraft:item_frame"), vec![[0.5, 1.5, z]]);
    assert_eq!(t.items("minecraft:diamond"), vec![[0.5, 1.5, z]]);
}

#[test]
fn an_item_frame_on_a_solid_block_or_a_diode_stays() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let on_stone = t.frame((0, 1, 0), Dir::North, None, 0);
    t.put((2, 1, 0), "repeater[delay=1,facing=north,locked=false,powered=false]");
    let on_repeater = t.frame((2, 2, 0), Dir::Up, None, 0);
    t.put((4, 1, 1), "repeater[delay=1,facing=north,locked=false,powered=false]");
    let beside_repeater = t.frame((4, 1, 0), Dir::North, None, 0);
    t.sim.run(101);
    assert!(t.alive(on_stone));
    // A diode holds a frame only from the side; repeaters are not solid.
    assert!(!t.alive(on_repeater));
    assert!(t.alive(beside_repeater));
}

/// `canCoexist`: two frames in one place facing the same way each see the other, but they check
/// in turn, so the first breaks and the second, alone by then, stays.
#[test]
fn of_two_frames_in_one_place_the_first_to_check_breaks() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let first = t.frame((0, 1, 0), Dir::North, None, 0);
    let second = t.frame((0, 1, 0), Dir::North, None, 0);
    t.sim.run(101);
    assert!(!t.alive(first));
    assert!(t.alive(second));
    assert_eq!(t.items("minecraft:item_frame").len(), 1);
}

/// `ItemFrame.getAnalogOutput` through a block: nothing in the frame reads 0, an item reads its
/// rotation plus one, and the eighth turn comes back to 1.
#[test]
fn a_comparator_reads_an_item_frame_through_a_block() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let f = t.frame((0, 1, 0), Dir::North, None, 0);
    t.place((0, 1, 2), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 3), "redstone_wire");
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 3), "power"), "0");
    let diamond = t.stack("minecraft:diamond");
    assert!(t.sim.use_entity(f, Some(&diamond)));
    assert_eq!(t.frame_item(f).as_deref(), Some("minecraft:diamond"));
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 3), "power"), "1");
    for want in [2, 3, 4, 5, 6, 7, 8, 1] {
        assert!(t.sim.use_entity(f, None));
        t.sim.run(4);
        assert_eq!(t.prop((0, 1, 3), "power"), want.to_string());
    }
    // A frame there facing another way is not read: turning it changes nothing.
    let f2 = t.frame((0, 1, 0), Dir::East, Some("minecraft:stick"), 3);
    assert!(t.sim.use_entity(f2, None));
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 3), "power"), "1");
}

#[test]
fn a_comparator_reads_nothing_from_two_frames() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    t.frame((0, 1, 0), Dir::North, Some("minecraft:diamond"), 2);
    t.frame((0, 1, 0), Dir::North, Some("minecraft:diamond"), 4);
    t.place((0, 1, 2), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 3), "redstone_wire");
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 3), "power"), "0");
}

/// `HangingEntityItem.useOn` with `ItemFrameItem.mayPlace`: in front of the face clicked, on any
/// face; a frame facing the same way already there keeps another out.
#[test]
fn a_player_hangs_item_frames_on_any_face() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let frame = t.stack("minecraft:item_frame");
    assert!(t.sim.use_item_on(Pos::new(0, 1, 1), &frame, Dir::North, [0.5, 1.5, 1.0], Dir::South));
    let frames: Vec<_> = t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Attached(_))).collect();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].pos, [0.5, 1.5, 0.96875]);
    // `CONSUME` with no frame made: the place is taken.
    assert!(t.sim.use_item_on(Pos::new(0, 1, 1), &frame, Dir::North, [0.5, 1.5, 1.0], Dir::South));
    assert_eq!(t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Attached(_))).count(), 1);
    // On the top of the floor.
    let glow = t.stack("minecraft:glow_item_frame");
    assert!(t.sim.use_item_on(Pos::new(3, 0, 0), &glow, Dir::Up, [3.5, 1.0, 0.5], Dir::South));
    let up = t.sim.entities().iter().find(|e| e.pos == [3.5, 1.03125, 0.5]).expect("a glow frame");
    match &up.kind {
        EntityKind::Attached(a) => {
            assert_eq!(a.facing, Dir::Up);
            assert_eq!(a.type_id(), "minecraft:glow_item_frame");
        }
        _ => panic!("not a frame"),
    }
}

/// `Painting.create`: of the placeable variants that fit, the largest are kept; on one block
/// only 1x1 paintings fit, on two blocks side by side the 2x1 ones.
#[test]
fn a_placed_painting_is_the_largest_that_fits() {
    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    let painting = t.stack("minecraft:painting");
    assert!(t.sim.use_item_on(Pos::new(0, 1, 1), &painting, Dir::North, [0.5, 1.5, 1.0], Dir::South));
    let variant = |t: &T| {
        t.sim
            .entities()
            .iter()
            .rev()
            .find_map(|e| match &e.kind {
                EntityKind::Attached(a) => match &a.kind {
                    AttachedKind::Painting { variant, .. } => Some(variant.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("a painting")
    };
    assert_eq!(painting_size(&variant(&t)), Some((1, 1)));

    let mut t = T::new();
    t.put((0, 1, 1), "stone");
    t.put((-1, 1, 1), "stone");
    assert!(t.sim.use_item_on(Pos::new(0, 1, 1), &painting, Dir::North, [0.5, 1.5, 1.0], Dir::South));
    assert_eq!(painting_size(&variant(&t)), Some((2, 1)));
    // Not on a floor.
    assert!(!t.sim.use_item_on(Pos::new(3, 0, 0), &painting, Dir::Up, [3.5, 1.0, 0.5], Dir::South));
}

/// `Painting.create` picks from the `#placeable` tag of the variants the game has loaded, a data
/// pack's too, and one that is not there leaves a loaded painting with the first of them.
#[test]
fn a_data_packs_paintings_are_placed_and_loaded() {
    let mut d = dump();
    let variant = |w: i32, h: i32| serde_json::json!({ "width": w, "height": h, "asset_id": "pack:x" });
    d.painting_variants = vec![("minecraft:kebab".into(), variant(1, 1)), ("pack:tower".into(), variant(1, 3))];
    let placeable = ("minecraft:placeable".to_string(), vec!["minecraft:kebab".to_string(), "pack:tower".to_string()]);
    d.registry_tags.insert("minecraft:painting_variant".into(), [placeable].into_iter().collect());
    let mut t = T::with(Arc::new(d));
    for y in 1..=3 {
        t.put((0, y, 1), "stone");
    }
    let painting = t.stack("minecraft:painting");
    assert!(t.sim.use_item_on(Pos::new(0, 2, 1), &painting, Dir::North, [0.5, 2.5, 1.0], Dir::South));
    let uid = t.sim.entities().last().expect("a painting").uid;
    let saved = |t: &T, uid| rdk_core::nbt::path(&t.sim.entity_data(uid).unwrap(), &["variant"]).cloned();
    assert_eq!(saved(&t, uid), Some(Nbt::String("pack:tower".into())));
    let b = t.sim.entities().last().unwrap().aabb();
    assert_eq!((b[1], b[4]), (1.0, 4.0));
    let gone = t.sim.load_attached(&tag(r#"{id:"minecraft:painting",block_pos:[I;5,1,0],facing:2b,variant:"pack:gone"}"#));
    assert_eq!(saved(&t, gone.expect("a painting")), Some(Nbt::String("minecraft:kebab".into())));
}

/// An explosion's damage is `minecraft:explosion`, so a frame with an item breaks with both; a
/// painting drops itself.
#[test]
fn an_explosion_breaks_frames_and_paintings() {
    let mut t = T::new();
    for x in -1..2 {
        t.put((x, 1, 1), "obsidian");
    }
    let f = t.frame((-1, 1, 0), Dir::North, Some("minecraft:diamond"), 0);
    let p = t.sim.summon_painting(Pos::new(1, 1, 0), Dir::North, "kebab").unwrap();
    t.sim.summon_tnt([0.5, 1.0, -1.5], [0.0; 3], 1, 999);
    t.sim.run(1);
    assert!(!t.alive(f));
    assert!(!t.alive(p));
    assert_eq!(t.items("minecraft:item_frame").len(), 1);
    assert_eq!(t.items("minecraft:diamond").len(), 1);
    assert_eq!(t.items("minecraft:painting").len(), 1);
}

/// `BlockAttachedEntity.ignoreExplosion`: what explodes in water leaves them be.
#[test]
fn tnt_exploding_in_water_leaves_a_frame_be() {
    let mut t = T::new();
    t.put((0, 1, 1), "obsidian");
    let f = t.frame((0, 1, 0), Dir::North, None, 0);
    t.put((0, 1, -2), "water");
    t.sim.summon_tnt([0.5, 1.0, -1.5], [0.0; 3], 3, 999);
    t.sim.run(3);
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::PrimedTnt { .. }) || !e.alive));
    assert!(t.alive(f));
}

/// An invulnerable painting takes no damage, but the explosion's push (`pushFromExplosion`)
/// moves it, and `BlockAttachedEntity.push` breaks it.
#[test]
fn an_explosion_pushes_an_invulnerable_painting_off_its_wall() {
    let mut t = T::new();
    t.put((0, 1, 1), "obsidian");
    let p = t
        .sim
        .load_attached(&tag(r#"{id:"minecraft:painting",block_pos:[I;0,1,0],facing:2b,variant:"minecraft:kebab",Invulnerable:1b}"#))
        .expect("a painting");
    assert_eq!(t.sim.attached_by_id(p).unwrap().facing, Dir::North);
    t.sim.summon_tnt([0.5, 1.0, -1.5], [0.0; 3], 1, 999);
    t.sim.run(1);
    assert!(!t.alive(p));
    assert_eq!(t.items("minecraft:painting").len(), 1);
}

/// `PistonMovingBlockEntity.moveCollidedEntities` moves the frame, and `BlockAttachedEntity.move`
/// breaks it; a fixed frame does not move.
#[test]
fn a_piston_pushing_into_a_frame_breaks_it_unless_fixed() {
    for fixed in [false, true] {
        let mut t = T::new();
        let f = if fixed {
            t.sim.load_attached(&tag(r#"{id:"minecraft:item_frame",block_pos:[I;0,1,0],Facing:1b,Fixed:1b}"#)).unwrap()
        } else {
            t.frame((0, 1, 0), Dir::Up, None, 0)
        };
        t.put((-1, 1, 0), "stone");
        t.place((-2, 1, 0), "piston[facing=east]");
        t.place((-3, 1, 0), "redstone_block");
        t.sim.run(4);
        assert_eq!(t.prop((-2, 1, 0), "extended"), "true");
        assert_eq!(t.alive(f), fixed);
        assert_eq!(t.items("minecraft:item_frame").len(), if fixed { 0 } else { 1 });
    }
}

/// A dispensed snowball's `hurt` of nothing still breaks a painting.
#[test]
fn a_snowball_breaks_a_painting() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=east]");
    let snowballs = tag(r#"{Items:[{Slot:0b,id:"minecraft:snowball",count:1}]}"#);
    t.sim.load_block_entity(Pos::new(0, 1, 0), snowballs);
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.put((4, 1, 0), "stone");
    let p = t.sim.summon_painting(Pos::new(3, 1, 0), Dir::West, "kebab").unwrap();
    assert!(t.sim.use_block(Pos::new(0, 1, -1), Dir::North));
    t.sim.run(20);
    assert!(!t.alive(p));
    assert_eq!(t.items("minecraft:painting").len(), 1);
}

/// `ItemFrame.hurtServer`: an arrow's damage is no explosion, so a frame with an item gives up
/// only the item and stays; the arrow is used up.
#[test]
fn an_arrow_knocks_the_item_out_of_a_frame() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=east]");
    let arrows = tag(r#"{Items:[{Slot:0b,id:"minecraft:arrow",count:1}]}"#);
    t.sim.load_block_entity(Pos::new(0, 1, 0), arrows);
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.put((4, 1, 0), "stone");
    let f = t.frame((3, 1, 0), Dir::West, Some("minecraft:diamond"), 0);
    assert!(t.sim.use_block(Pos::new(0, 1, -1), Dir::North));
    t.sim.run(20);
    assert!(t.alive(f));
    assert_eq!(t.frame_item(f), None);
    assert_eq!(t.items("minecraft:diamond").len(), 1);
    assert!(t.items("minecraft:item_frame").is_empty());
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::Arrow { .. }) || !e.alive));
}

/// `Cushion.wouldSurviveAt`: something under it; without, it breaks at its check and drops its
/// item where it was (`Entity.spawnAtLocation`).
#[test]
fn a_cushion_falls_apart_without_a_block_under_it() {
    let mut t = T::new();
    let c = t.sim.summon_cushion([0.5, 1.0, 0.5], "white").unwrap();
    assert_eq!(t.entity(c).aabb(), [0.0, 1.0, 0.0, 1.0, 1.25, 1.0]);
    t.sim.run(101);
    assert!(t.alive(c));
    t.set((0, 0, 0), "air");
    t.sim.run(100);
    assert!(t.alive(c));
    t.sim.run(1);
    assert!(!t.alive(c));
    assert_eq!(t.items("minecraft:white_cushion"), vec![[0.5, 1.0, 0.5]]);
}

/// `Cushion.tickAtCheckInterval`: lava at its block hurts it at its check (`lavaHurt`).
#[test]
fn a_cushion_in_lava_burns_at_its_check() {
    let mut t = T::new();
    let c = t.sim.summon_cushion([0.5, 1.0, 0.5], "red").unwrap();
    t.put((0, 1, 0), "lava");
    t.sim.run(100);
    assert!(t.alive(c));
    t.sim.run(1);
    assert!(!t.alive(c));
    assert_eq!(t.items("minecraft:red_cushion").len(), 1);
}

/// `CushionItem.useOn`: only on a top face, and not where a cushion already is.
#[test]
fn a_player_puts_a_cushion_on_a_block() {
    let mut t = T::new();
    let cushion = t.stack("minecraft:blue_cushion");
    assert!(!t.sim.use_item_on(Pos::new(0, 0, 0), &cushion, Dir::North, [0.5, 0.5, 0.0], Dir::South));
    assert!(t.sim.use_item_on(Pos::new(0, 0, 0), &cushion, Dir::Up, [0.5, 1.0, 0.5], Dir::South));
    let found: Vec<_> = t
        .sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Attached(a) => Some((e.pos, a.kind.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(found, vec![([0.5, 1.0, 0.5], AttachedKind::Cushion { color: "blue".to_string() })]);
    assert!(!t.sim.use_item_on(Pos::new(0, 0, 0), &cushion, Dir::Up, [0.5, 1.0, 0.5], Dir::South));
    // Under a full block it would be buried.
    t.put((2, 1, 0), "stone");
    assert!(!t.sim.use_item_on(Pos::new(2, 0, 0), &cushion, Dir::Up, [2.5, 1.0, 0.5], Dir::South));
}

/// `Entity.interact`: a knot with no mobs and a painting pass the click; a fixed frame passes too.
#[test]
fn a_leash_knot_and_a_painting_pass_a_players_click() {
    let mut t = T::new();
    t.put((0, 1, 0), "oak_fence");
    let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
    assert!(!t.sim.use_entity(knot, None));
    t.put((2, 1, 1), "stone");
    let p = t.sim.summon_painting(Pos::new(2, 1, 0), Dir::North, "kebab").unwrap();
    let diamond = t.stack("minecraft:diamond");
    assert!(!t.sim.use_entity(p, Some(&diamond)));
    // A fixed frame takes nothing.
    let f = t.sim.load_attached(&tag(r#"{id:"minecraft:item_frame",block_pos:[I;4,1,0],Facing:2b,Fixed:1b}"#)).unwrap();
    assert!(!t.sim.use_entity(f, Some(&diamond)));
    assert_eq!(t.frame_item(f), None);
}

/// `HangingEntity.survives` leaves the world border out: only placing looks at it.
#[test]
fn a_frame_stays_where_the_border_closes_over_it() {
    let mut t = T::new();
    let f = t.frame((5, 1, 0), Dir::Up, None, 0);
    t.sim.world_border_mut().set_size(10.0);
    t.sim.run(210);
    assert!(t.alive(f));
}

/// `ItemFrame.hurtServer`: what a frame facing down drops starts 0.25 lower.
#[test]
fn a_frame_facing_down_drops_lower() {
    for (facing, lower) in [(Dir::Up, 0.0), (Dir::Down, 0.25)] {
        let mut t = T::new();
        t.put((0, 3, 0), "stone");
        t.put((0, 1, 0), "stone");
        let f = t.frame((0, 2, 0), facing, None, 0);
        let y = t.entity(f).pos[1];
        t.sim.damage_entity(f, "minecraft:generic", 1.0);
        let [at] = t.items("minecraft:item_frame")[..] else { panic!("one frame") };
        assert_eq!(at[1], y - lower);
    }
}

/// `DoubleTag.byteValue` holds a large number to 127 and `IntTag.byteValue` cuts it to its low
/// bits; `ItemFrame.setRotation` takes the rest by 8.
#[test]
fn a_frame_reads_its_rotation_as_a_byte() {
    for (number, rotation) in [("300.0d", 127 % 8), ("300", 44 % 8), ("5b", 5)] {
        let mut t = T::new();
        let text = format!(r#"{{id:"minecraft:item_frame",block_pos:[I;0,1,0],Facing:1b,ItemRotation:{number}}}"#);
        let f = t.sim.load_attached(&tag(&text)).expect("a frame");
        let AttachedKind::ItemFrame { rotation: r, .. } = t.sim.attached_by_id(f).unwrap().kind else { panic!() };
        assert_eq!(r, rotation, "{number}");
    }
}

/// `ItemFrame.createBoundingBox`: a summoned frame sits against the block it hangs on, not where
/// the command put it.
#[test]
fn a_summoned_frame_goes_to_the_middle_of_its_box() {
    for (facing, want) in [(0, [2.5, 3.96875, 2.5]), (1, [2.5, 3.03125, 2.5]), (2, [2.5, 3.5, 2.96875]), (5, [2.03125, 3.5, 2.5])] {
        let mut t = T::new();
        let tag = format!("{{id:\"minecraft:item_frame\",Facing:{facing}b,block_pos:[I;2,3,2]}}");
        let uid = t.sim.load_entity(&from_snbt(&tag).unwrap(), Some([2.5, 3.5, 2.5])).unwrap();
        let at = t.sim.entities().iter().find(|e| e.uid == uid).unwrap().pos;
        assert_eq!(at, want, "{facing}");
    }
}
