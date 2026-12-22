//! Leads: tying and untying by a click, knots on fences, and the pull each tick
//! (`Leashable`, `LeadItem`, `LeashFenceKnotEntity`).

use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot, UseResult};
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
    /// A stone floor from -20 to 20 at y 0.
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -20..=20 {
            for z in -20..=20 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// A mob facing south, with or without AI.
    fn mob(&mut self, id: &str, at: [f64; 3], no_ai: bool) -> u64 {
        let living = LivingOptions { y_rot: Some(0.0), ..Default::default() };
        let opts = MobOptions { no_ai, reason: None, living, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn player(&mut self, at: [f64; 3], item: &str, count: u32, crouching: bool, creative: bool) -> u64 {
        let held = (!item.is_empty())
            .then(|| Stack { item: format!("minecraft:{item}"), count, max: if item == "shears" { 1 } else { 64 }, components: None });
        self.sim.add_player(at, &PlayerOptions { main_hand: held, crouching, creative, ..Default::default() })
    }

    fn click(&mut self, mob: u64, player: u64) -> bool {
        self.sim.interact_mob(mob, player, Slot::MainHand)
    }

    fn held(&self, player: u64) -> u32 {
        self.sim.living_by_id(player).unwrap().item(Slot::MainHand).map_or(0, |s| s.count)
    }

    fn holder(&self, mob: u64) -> Option<u64> {
        self.sim.leash_holder_of(mob)
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).unwrap().pos
    }

    fn vel(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).unwrap().vel
    }

    fn leads(&self) -> u32 {
        let lead = |e: &rdk_sim::Entity| match &e.kind {
            EntityKind::Item { stack, .. } if e.alive && stack.item == "minecraft:lead" => stack.count,
            _ => 0,
        };
        self.sim.entities().iter().map(lead).sum()
    }

    /// Ties `mob` to the fence at `at` by a creative player beside it, who then goes away.
    fn tie(&mut self, mob: u64, at: (i32, i32, i32)) -> u64 {
        let p = self.player([at.0 as f64 + 0.5, at.1 as f64, at.2 as f64 + 1.5], "lead", 1, false, true);
        assert!(self.click(mob, p));
        self.put(at, "oak_fence");
        let hit = [at.0 as f64 + 0.5, at.1 as f64 + 0.5, at.2 as f64 + 1.0];
        let used = self.sim.player_use_item_on(p, Slot::MainHand, Pos::new(at.0, at.1, at.2), Dir::South, hit);
        assert_eq!(used, UseResult::Success);
        let knot = self.holder(mob).expect("a holder");
        assert_ne!(knot, p);
        knot
    }
}

/// `Entity.interact`: a lead ties a mob and is used up; another click lets it go and drops the
/// lead, which a creative player does not get.
#[test]
fn a_lead_ties_a_mob_and_a_click_lets_it_go() {
    for creative in [false, true] {
        let mut t = T::new();
        let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
        let p = t.player([2.5, 1.0, 0.5], "lead", 3, false, creative);
        assert!(t.click(cow, p));
        assert_eq!(t.holder(cow), Some(p));
        assert_eq!(t.held(p), if creative { 3 } else { 2 });
        assert!(t.click(cow, p));
        assert_eq!(t.holder(cow), None);
        assert_eq!(t.leads(), if creative { 0 } else { 1 });
    }
}

/// `canBeLeashed` of the types, and `canHaveALeashAttachedTo` no further than 12 from middle to
/// middle: 11.9 is near enough and 12.1 is not.
#[test]
fn only_some_mobs_take_a_lead_and_only_from_near() {
    let cases = [
        ("cow", true),
        ("wolf", true),
        ("squid", true),
        ("dolphin", true),
        ("axolotl", true),
        ("hoglin", true),
        ("zoglin", true),
        ("iron_golem", true),
        ("camel_husk", true),
        ("zombie_horse", true),
        ("nautilus", true),
        ("zombie_nautilus", true),
        ("sulfur_cube", false),
        ("zombie", false),
        ("slime", false),
        ("ghast", false),
        ("villager", false),
        ("wandering_trader", false),
        ("bat", false),
        ("cod", false),
        ("turtle", false),
        ("panda", false),
    ];
    for (id, can) in cases {
        let mut t = T::new();
        let m = t.mob(id, [0.5, 1.0, 0.5], true);
        let p = t.player([2.5, 1.0, 0.5], "lead", 1, false, false);
        t.click(m, p);
        assert_eq!(t.holder(m) == Some(p), can, "{id}");
    }
    for (x, can) in [(11.9, true), (12.1, false)] {
        let mut t = T::new();
        // The boxes are 1.4 and 1.8 high, so the middles are 0.2 apart in height.
        let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
        let p = t.player([0.5 + x, 1.0, 0.5], "lead", 1, false, false);
        t.click(cow, p);
        assert_eq!(t.holder(cow).is_some(), can, "{x}");
    }
}

/// `LeadItem.bindPlayerMobs` and `LeashFenceKnotEntity.interact`: a fence takes the mobs a
/// player leads on one knot, a click on the knot gives them back, and the empty knot goes.
#[test]
fn a_fence_takes_the_mobs_a_player_leads() {
    let mut t = T::new();
    t.put((2, 1, 2), "oak_fence");
    let (a, b) = (t.mob("cow", [0.5, 1.0, 0.5], true), t.mob("pig", [0.5, 1.0, 3.5], true));
    let p = t.player([2.5, 1.0, 0.5], "lead", 2, false, false);
    let fence = |t: &mut T| t.sim.player_use_item_on(p, Slot::MainHand, Pos::new(2, 1, 2), Dir::North, [2.5, 1.5, 2.375]);
    fence(&mut t);
    assert!(!t.sim.entities().iter().any(|e| matches!(e.kind, EntityKind::Attached(_))), "no knot for nobody");
    assert!(t.click(a, p) && t.click(b, p));
    // The hand is empty now, so this is `FenceBlock.useWithoutItem`.
    assert_eq!(t.held(p), 0);
    assert_eq!(fence(&mut t), UseResult::Success);
    let knot = t.holder(a).unwrap();
    assert!(knot != p && t.alive(knot));
    assert_eq!(t.holder(b), Some(knot));
    assert!(t.sim.player_interact(p, knot, Slot::MainHand));
    assert_eq!((t.holder(a), t.holder(b)), (Some(p), Some(p)));
    assert!(!t.alive(knot), "`notifyLeasheeRemoved`");
    assert_eq!(t.leads(), 0);
}

/// `shearOffAllLeashConnections` on a knot: every lead drops, and the knot goes.
#[test]
fn shears_cut_the_leads_of_a_knot() {
    let mut t = T::new();
    let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
    let knot = t.tie(cow, (2, 1, 2));
    let p = t.player([4.5, 1.0, 2.5], "shears", 1, false, false);
    assert!(t.sim.player_interact(p, knot, Slot::MainHand));
    assert_eq!((t.holder(cow), t.leads(), t.alive(knot)), (None, 1, false));
}

/// `Entity.interact` of a sneaking player: the mobs it leads are tied to the mob it clicks,
/// but not to a baby.
#[test]
fn a_sneaking_click_ties_led_mobs_to_another() {
    for baby in [false, true] {
        let mut t = T::new();
        let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
        let opts = MobOptions { no_ai: true, reason: None, age: baby.then_some(-24000), ..Default::default() };
        let horse = t.sim.summon_mob("horse", [3.5, 1.0, 0.5], &opts).unwrap();
        let p = t.player([2.5, 1.0, 2.5], "lead", 1, true, false);
        assert!(t.click(cow, p));
        t.click(horse, p);
        assert_eq!(t.holder(cow), Some(if baby { p } else { horse }));
    }
}

/// `checkElasticInteractions`: the lead of a cow 8 blocks from a knot, slack for 6, pulls at
/// its front (0, h/2, w/2) toward (0, h/2, 0) of the knot, and turns it by ten times the torque.
#[test]
fn a_taut_lead_pulls_and_turns() {
    let mut t = T::new();
    let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
    let knot = t.tie(cow, (8, 1, 0));
    let k = t.pos(knot);
    t.sim.tick();
    // The cow is 0.9 wide and 1.4 high, the knot 0.375 and 0.5.
    let (w, h) = (0.9f32 as f64, 1.4f32 as f64);
    let d = [k[0] - 0.5, k[1] + 0.25 - 1.0 - h / 2.0, k[2] - 0.5 - w / 2.0];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let f = d.map(|c| c / dist * (dist - 6.0));
    // It does not move, so the force counts 0.3.
    let v = t.vel(cow);
    assert!((v[0] - f[0] * 0.3f32 as f64 * 0.8).abs() < 1e-6, "{v:?} {f:?}");
    assert!((v[2] - f[2] * 0.3f32 as f64 * 0.8).abs() < 1e-6, "{v:?} {f:?}");
    let y_rot = t.sim.living_by_id(cow).unwrap().y_rot as f64;
    assert!((y_rot + 10.0 * (w / 2.0) * f[0]).abs() < 1e-4, "{y_rot}");
}

/// `supportQuadLeash`: four leads from a happy ghast to a horse beside it pull it evenly and
/// do not turn it, though it is `leashElasticDistance` 6 that is slack.
#[test]
fn four_leads_do_not_turn_a_horse() {
    let mut t = T::new();
    let ghast = t.mob("happy_ghast", [11.0, 1.0, 0.5], true);
    let horse = t.mob("horse", [0.5, 1.0, 0.5], true);
    let p = t.player([4.5, 1.0, 2.5], "lead", 1, true, false);
    assert!(t.click(horse, p));
    assert!(t.click(ghast, p));
    assert_eq!(t.holder(horse), Some(ghast));
    t.sim.tick();
    assert!(t.vel(horse)[0] > 0.1, "{:?}", t.vel(horse));
    assert!(t.sim.living_by_id(horse).unwrap().y_rot.abs() < 1e-3);
}

/// `leashTooFarBehaviour` beyond 12, a dead mob and a fence that is gone: the lead drops.
#[test]
fn a_lead_breaks_or_drops() {
    for how in ["far", "dead", "fence", "ride"] {
        let mut t = T::new();
        let cow = t.mob("cow", [0.5, 1.0, 0.5], true);
        let knot = t.tie(cow, (3, 1, 0));
        t.sim.tick();
        assert_eq!((t.holder(cow), t.leads()), (Some(knot), 0), "{how}");
        match how {
            "far" => {
                let i = t.sim.entity_index(cow).unwrap();
                t.sim.entities_mut_for_tests()[i].pos = [-9.5, 1.0, 0.5];
            }
            "dead" => {
                assert!(t.sim.damage_entity(cow, "minecraft:generic_kill", 1000.0));
            }
            "fence" => t.put((3, 1, 0), "air"),
            _ => {
                let horse = t.mob("horse", [-1.5, 1.0, 0.5], true);
                assert!(t.sim.start_riding(cow, horse));
            }
        }
        // A knot looks every 100 ticks whether its fence still stands.
        for _ in 0..102 {
            t.sim.tick();
        }
        assert_eq!((t.holder(cow), t.leads()), (None, 1), "{how}");
        assert!(!t.alive(knot), "{how}");
    }
}

/// `closeRangeLeashBehaviour` and `whenLeashedTo`: a cow on a slack lead walks up to its holder
/// and stays about.
#[test]
fn a_led_cow_stays_near_its_holder() {
    let mut t = T::new();
    let cow = t.mob("cow", [0.5, 1.0, 0.5], false);
    let p = t.player([5.0, 1.0, 0.5], "lead", 1, false, false);
    assert!(t.click(cow, p));
    for _ in 0..60 {
        t.sim.tick();
    }
    let near = |t: &T| {
        let c = t.pos(cow);
        ((c[0] - 5.0).powi(2) + (c[2] - 0.5).powi(2)).sqrt()
    };
    assert!(near(&t) < 3.0, "{}", near(&t));
    for _ in 0..600 {
        t.sim.tick();
        assert!(near(&t) < 7.0, "{}", near(&t));
    }
    assert_eq!(t.holder(cow), Some(p));
}
