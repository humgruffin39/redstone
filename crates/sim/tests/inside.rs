//! What blocks do to the entities in them, and block entities that tick on their own, against the
//! game's code: cauldrons, powder snow, frogspawn, portals and end gateways, campfires, vaults and
//! potent sulfur geysers.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{IntArray, Nbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Data;
use rdk_sim::{EntityKind, Rules, Sim};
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

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

fn tag(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

impl T {
    /// A stone floor at y 0.
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..6 {
            for z in -3..6 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(p(at), s);
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(p(at))).to_string()
    }

    /// An item of `id` at `at`, still, with the game's entity id `eid`.
    fn item(&mut self, id: &str, at: [f64; 3], eid: u64) -> u64 {
        self.sim.summon_item(at, [0.0; 3], id, 1, eid);
        eid
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn noted(&self, what: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(what))
    }

    fn items(&self) -> Vec<(String, u32)> {
        let items = self.sim.entities().iter().filter(|e| e.alive);
        items
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } => Some((stack.item.clone(), stack.count)),
                _ => None,
            })
            .collect()
    }

    fn be_field(&self, at: (i32, i32, i32), key: &str) -> Option<Nbt> {
        match self.sim.block_entity(p(at)).and_then(|b| b.nbt.as_ref()) {
            Some(Nbt::Compound(m)) => m.get(key).cloned(),
            _ => None,
        }
    }

    fn gateway_cooldown(&self, at: (i32, i32, i32)) -> i32 {
        match self.sim.block_entity(p(at)).map(|b| &b.data) {
            Some(Data::Gateway { cooldown }) => *cooldown,
            other => panic!("not a gateway: {other:?}"),
        }
    }
}

#[test]
fn a_burning_item_falling_into_a_water_cauldron_is_put_out_and_takes_a_level() {
    let mut t = T::new();
    t.put((0, 1, 0), "water_cauldron[level=3]");
    let item = t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    t.sim.set_entity_fire(item, 100);
    t.sim.run(5);
    assert_eq!(t.name((0, 1, 0)), "water_cauldron[level=2]");
    assert!(t.alive(item));
}

#[test]
fn an_item_not_burning_leaves_the_water_alone() {
    let mut t = T::new();
    t.put((0, 1, 0), "water_cauldron[level=3]");
    t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    t.sim.run(5);
    assert_eq!(t.name((0, 1, 0)), "water_cauldron[level=3]");
}

#[test]
fn powder_snow_in_a_cauldron_melts_to_water_a_level_lower() {
    let mut t = T::new();
    t.put((0, 1, 0), "powder_snow_cauldron[level=2]");
    let item = t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    t.sim.set_entity_fire(item, 100);
    t.sim.run(5);
    assert_eq!(t.name((0, 1, 0)), "water_cauldron[level=1]");
}

#[test]
fn the_last_level_of_water_leaves_an_empty_cauldron() {
    let mut t = T::new();
    t.put((0, 1, 0), "water_cauldron[level=1]");
    let item = t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    t.sim.set_entity_fire(item, 100);
    t.sim.run(5);
    assert_eq!(t.name((0, 1, 0)), "cauldron");
}

#[test]
fn an_item_in_a_lava_cauldron_burns_away() {
    let mut t = T::new();
    t.put((0, 1, 0), "lava_cauldron");
    t.put((2, 1, 0), "cauldron");
    let burnt = t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    let kept = t.item("minecraft:stone", [2.5, 1.5, 0.5], 1001);
    t.sim.run(3);
    assert!(!t.alive(burnt));
    assert!(t.alive(kept));
}

#[test]
fn a_burning_item_melts_powder_snow() {
    let mut t = T::new();
    t.put((0, 1, 0), "powder_snow");
    t.put((2, 1, 0), "powder_snow");
    let item = t.item("minecraft:stone", [0.5, 1.5, 0.5], 1000);
    t.sim.set_entity_fire(item, 100);
    t.item("minecraft:stone", [2.5, 1.5, 0.5], 1001);
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "air");
    assert_eq!(t.name((2, 1, 0)), "powder_snow");
}

#[test]
fn falling_sand_breaks_frogspawn() {
    let mut t = T::new();
    t.put((0, 1, 0), "water");
    t.put((0, 2, 0), "frogspawn");
    t.put((0, 5, 0), "sand");
    t.sim.schedule_tick(p((0, 5, 0)), 1);
    t.sim.run(40);
    assert_eq!(t.name((0, 2, 0)), "air");
    assert_eq!(t.name((0, 1, 0)), "sand");
    // Broken without drops.
    assert!(t.items().is_empty());
}

#[test]
fn an_item_in_a_nether_portal_leaves_the_tick_after() {
    let mut t = T::new();
    t.put((0, 1, 0), "nether_portal[axis=x]");
    let item = t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
    t.sim.run(1);
    assert!(t.alive(item));
    t.sim.run(1);
    assert!(!t.alive(item));
    assert!(t.noted("goes to the Nether"));
}

#[test]
fn an_end_portal_takes_only_what_reaches_its_middle() {
    let mut t = T::new();
    t.put((0, 1, 0), "end_portal");
    t.put((2, 1, 0), "end_portal");
    // Lying on the floor, below the portal's 6 to 12 pixels.
    let lying = t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
    let falling = t.item("minecraft:stone", [2.5, 1.5, 0.5], 1001);
    t.sim.run(5);
    assert!(t.alive(lying));
    assert!(!t.alive(falling));
    assert!(t.noted("goes to the End"));
}

fn gateway(t: &mut T, exit: [i32; 3], exact: bool) {
    t.put((0, 1, 0), "end_gateway");
    let exit = Nbt::IntArray(IntArray::new(exit.to_vec()));
    let tag = tag(vec![("Age", Nbt::Long(300)), ("exit_portal", exit), ("ExactTeleport", Nbt::Byte(exact as i8))]);
    t.sim.load_block_entity(p((0, 1, 0)), tag);
}

#[test]
fn an_end_gateway_cools_down_and_sends_one_item_to_the_exact_exit() {
    let mut t = T::new();
    gateway(&mut t, [100, 70, 100], true);
    t.put((100, 69, 100), "stone");
    t.put((101, 80, 100), "stone");
    t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
    t.item("minecraft:dirt", [0.5, 1.0, 0.5], 1001);
    t.sim.run(1);
    // Entering starts the cooldown at 40, and the gateway's own tick takes one off.
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 39);
    assert_eq!(t.sim.entities()[0].pos, [0.5, 1.0, 0.5]);
    t.sim.run(1);
    assert_eq!(t.sim.entities()[0].pos, [100.5, 70.0, 100.5]);
    assert_eq!(t.sim.entities()[1].pos, [0.5, 1.0, 0.5]);
    assert!(!t.noted("end gateway"));
    // The block event of the first tick sets it back to 40.
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 39);
    assert_eq!(t.be_field((0, 1, 0), "Age"), Some(Nbt::Long(302)));
    t.sim.run(39);
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 0);
    t.sim.run(2);
    assert_eq!(t.sim.entities()[1].pos, [100.5, 70.0, 100.5]);
}

/// `DoubleTag.byteValue` holds 256 to 127, which `getBooleanOr` takes for true; the byte of an
/// int is its low bits, here 0.
#[test]
fn a_gateway_reads_its_exact_teleport_as_a_byte() {
    for (value, exact) in [(Nbt::Double(256.0), true), (Nbt::Int(256), false)] {
        let mut t = T::new();
        gateway(&mut t, [100, 70, 100], true);
        let exit = Nbt::IntArray(IntArray::new(vec![100, 70, 100]));
        t.sim.load_block_entity(p((0, 1, 0)), tag(vec![("Age", Nbt::Long(300)), ("exit_portal", exit), ("ExactTeleport", value)]));
        t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
        t.sim.run(2);
        assert_eq!(t.sim.entities()[0].pos[1] == 70.0, exact);
    }
}

#[test]
fn an_end_gateway_lands_on_the_first_tallest_full_block_near_the_exit() {
    let mut t = T::new();
    gateway(&mut t, [20, 70, 20], false);
    // Ties favour the smallest x, then the smallest z.
    t.put((15, 12, 24), "glass");
    t.put((15, 12, 25), "stone");
    t.put((16, 12, 15), "stone");
    t.put((15, 20, 24), "bedrock");
    t.put((18, 30, 21), "stone_slab[type=top,waterlogged=false]");
    t.put((20, 40, 20), "stone");
    t.put((26, 50, 20), "stone");
    t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
    t.sim.run(2);
    assert_eq!(t.sim.entities()[0].pos, [15.5, 13.0, 24.5]);
}

#[test]
fn an_end_gateway_with_no_landing_stops_a_pearl_three_blocks_above_the_exit() {
    let mut t = T::new();
    t.put((0, 1, 0), "end_gateway");
    let exit = Nbt::List(vec![Nbt::Int(-20), Nbt::Int(50), Nbt::Int(30)]);
    t.sim.load_block_entity(p((0, 1, 0)), tag(vec![("exit_portal", exit)]));
    t.put((-19, -64, 30), "stone");
    t.put((-20, 60, 30), "bedrock");
    t.sim.summon_ender_pearl([0.5, 1.5, 0.5], [0.25, 0.1, 0.0]);
    // A throwable processes its portal after moving in the same tick.
    t.sim.run(1);
    assert_eq!(t.sim.entities()[0].pos, [-19.5, 53.0, 30.5]);
    assert_eq!(t.sim.entities()[0].vel, [0.0; 3]);
}

#[test]
fn an_end_gateway_preserves_an_items_motion() {
    let mut t = T::new();
    gateway(&mut t, [4, 1, 0], true);
    t.sim.summon_item([0.5, 1.0, 0.5], [0.25, 0.0, 0.0], "minecraft:stone", 1, 1000);
    t.sim.run(1);
    let speed = t.sim.entities()[0].vel[0];
    assert!(speed > 0.0);
    t.sim.run(1);
    assert_eq!(t.sim.entities()[0].pos[0], 4.5 + speed);
}

#[test]
fn an_item_merges_as_soon_as_an_end_gateway_sends_it_to_another() {
    let mut t = T::new();
    gateway(&mut t, [4, 1, 0], true);
    t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
    t.item("minecraft:stone", [4.5, 1.0, 0.5], 1001);
    t.sim.run(2);
    assert_eq!(t.items(), vec![("minecraft:stone".into(), 2)]);
    assert!(t.alive(1001));
}

#[test]
fn an_end_gateway_moves_a_player_without_changing_their_rotation() {
    let mut t = T::new();
    gateway(&mut t, [4, 1, 0], true);
    t.put((2, 1, 0), "end_gateway");
    let uid = t.sim.add_player([0.5, 1.0, 0.5], &Default::default());
    assert!(t.sim.set_player_rotation(uid, 75.0, -20.0));
    t.sim.run(3);
    assert_eq!(t.sim.entities()[0].pos, [4.5, 1.0, 0.5]);
    let player = t.sim.living_by_id(uid).unwrap();
    assert_eq!((player.y_rot, player.x_rot), (75.0, -20.0));
    assert_eq!(t.gateway_cooldown((2, 1, 0)), 0);
}

#[test]
fn an_end_gateway_takes_a_cart_and_its_rider_but_not_the_rider_alone() {
    let mut t = T::new();
    t.put((0, 2, 0), "end_gateway");
    let cart = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let rider = t.sim.summon_living("mannequin", [0.5, 1.0, 0.5], &Default::default()).unwrap();
    assert!(t.sim.start_riding(rider, cart));
    t.sim.run(1);
    assert_eq!(t.gateway_cooldown((0, 2, 0)), 0);
    gateway(&mut t, [4, 1, 0], true);
    t.sim.run(2);
    assert_eq!(t.sim.vehicle_of(rider), Some(cart));
    assert_eq!(t.sim.entities()[0].pos[0], 4.5);
    assert_eq!(t.sim.entities()[1].pos[0], 4.5);
}

#[test]
fn a_wither_does_not_start_an_end_gateway_cooldown() {
    let mut t = T::new();
    gateway(&mut t, [4, 1, 0], true);
    let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
    t.sim.summon_mob("minecraft:wither", [0.5, 1.0, 0.5], &opts).unwrap();
    t.sim.run(2);
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 0);
}

#[test]
fn tnt_that_used_an_end_gateway_spares_nether_portal_blocks() {
    for through_gateway in [false, true] {
        let mut t = T::new();
        gateway(&mut t, [20, 20, 20], true);
        t.put((20, 20, 20), "nether_portal[axis=x]");
        t.put((20, 20, 21), "dirt");
        if through_gateway {
            t.sim.summon_tnt([0.5, 1.0, 0.5], [0.0; 3], 2, 1000);
            t.sim.run(2);
        } else {
            t.sim.summon_tnt([20.5, 20.0, 20.5], [0.0; 3], 1, 1000);
            t.sim.run(1);
        }
        assert_eq!(t.name((20, 20, 21)), "air");
        assert_eq!(t.name((20, 20, 20)), if through_gateway { "nether_portal[axis=x]" } else { "air" });
    }
}

#[test]
fn an_end_gateway_without_a_valid_exit_only_cools_down() {
    for exit in [None, Some([30_000_000, 1, 0]), Some([0, 20_000_000, 0]), Some([0, 1, -30_000_001])] {
        let mut t = T::new();
        if let Some(exit) = exit {
            gateway(&mut t, exit, true);
        } else {
            t.put((0, 1, 0), "end_gateway");
        }
        t.item("minecraft:stone", [0.5, 1.0, 0.5], 1000);
        t.sim.run(2);
        assert_eq!(t.sim.entities()[0].pos, [0.5, 1.0, 0.5]);
        assert_eq!(t.gateway_cooldown((0, 1, 0)), 39);
    }
}

#[test]
fn an_end_gateway_beams_every_2400_ticks_of_age() {
    let mut t = T::new();
    t.put((0, 1, 0), "end_gateway");
    t.sim.load_block_entity(p((0, 1, 0)), tag(vec![("Age", Nbt::Long(2399))]));
    t.sim.run(1);
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 40);
    t.sim.run(1);
    assert_eq!(t.gateway_cooldown((0, 1, 0)), 39);
}

fn campfire_tag(item: &str, progress: i32, total: i32) -> Nbt {
    let stack = tag(vec![("Slot", Nbt::Byte(0)), ("id", Nbt::String(item.into())), ("count", Nbt::Int(1))]);
    tag(vec![
        ("Items", Nbt::List(vec![stack])),
        ("CookingTimes", Nbt::IntArray(IntArray::new(vec![progress, 0, 0, 0]))),
        ("CookingTotalTimes", Nbt::IntArray(IntArray::new(vec![total, 0, 0, 0]))),
    ])
}

fn ints(v: Option<Nbt>) -> Vec<i32> {
    match v {
        Some(Nbt::IntArray(a)) => a.to_vec(),
        other => panic!("not an int array: {other:?}"),
    }
}

#[test]
fn a_lit_campfire_drops_what_it_has_cooked() {
    let mut t = T::new();
    t.put((0, 1, 0), "campfire[lit=true]");
    t.sim.load_block_entity(p((0, 1, 0)), campfire_tag("minecraft:beef", 598, 600));
    t.sim.run(1);
    assert!(t.items().is_empty());
    assert_eq!(ints(t.be_field((0, 1, 0), "CookingTimes"))[0], 599);
    t.sim.run(1);
    assert_eq!(t.items(), vec![("minecraft:cooked_beef".to_string(), 1)]);
    assert_eq!(t.be_field((0, 1, 0), "Items"), Some(Nbt::List(vec![])));
    let e = t.sim.entities().iter().find(|e| e.alive).unwrap();
    // `Containers.dropItemStack`: somewhere in the campfire's block, above its floor.
    assert!((0.125..0.875).contains(&e.pos[0]) && (0.125..0.875).contains(&e.pos[2]));
}

#[test]
fn an_unlit_campfire_loses_two_ticks_of_progress_a_tick() {
    let mut t = T::new();
    t.put((0, 1, 0), "campfire[lit=false]");
    t.sim.load_block_entity(p((0, 1, 0)), campfire_tag("minecraft:beef", 5, 600));
    t.sim.run(1);
    assert_eq!(ints(t.be_field((0, 1, 0), "CookingTimes"))[0], 3);
    t.sim.run(2);
    assert_eq!(ints(t.be_field((0, 1, 0), "CookingTimes"))[0], 0);
    assert!(t.items().is_empty());
    // `Math.max(0, cookingTime)`: no less than none, whatever the total.
    t.sim.load_block_entity(p((0, 1, 0)), campfire_tag("minecraft:beef", 5, -7));
    t.sim.run(1);
    assert_eq!(ints(t.be_field((0, 1, 0), "CookingTimes"))[0], 0);
}

fn prop(t: &T, at: (i32, i32, i32), key: &str) -> String {
    t.sim.data().get(t.sim.get(p(at)), key).unwrap_or("-").to_string()
}

fn server_field(t: &T, at: (i32, i32, i32), key: &str) -> Option<Nbt> {
    match t.be_field(at, "server_data") {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

#[test]
fn an_active_vault_with_nobody_about_goes_inactive() {
    let mut t = T::new();
    t.put((0, 1, 0), "vault[vault_state=active]");
    t.sim.run(1);
    assert_eq!(prop(&t, (0, 1, 0), "vault_state"), "inactive");
    assert_eq!(server_field(&t, (0, 1, 0), "state_updating_resumes_at"), Some(Nbt::Long(21)));
}

#[test]
fn an_unlocking_vault_starts_ejecting() {
    let mut t = T::new();
    t.put((0, 1, 0), "vault[vault_state=unlocking]");
    t.sim.run(1);
    assert_eq!(prop(&t, (0, 1, 0), "vault_state"), "ejecting");
}

#[test]
fn an_ejecting_vault_throws_out_its_rewards_last_first_then_goes_inactive() {
    let mut t = T::new();
    t.put((0, 1, 0), "vault[vault_state=ejecting]");
    let stack = |id: &str| tag(vec![("id", Nbt::String(id.into())), ("count", Nbt::Int(1))]);
    let items = Nbt::List(vec![stack("minecraft:diamond"), stack("minecraft:emerald")]);
    let server = tag(vec![("items_to_eject", items), ("state_updating_resumes_at", Nbt::Long(0))]);
    t.sim.load_block_entity(p((0, 1, 0)), tag(vec![("server_data", server)]));
    t.sim.run(1);
    assert_eq!(t.items(), vec![("minecraft:emerald".to_string(), 1)]);
    // `Vec3.atBottomCenterOf(pos).relative(UP, 1.2)`, an eighth lower for a throw up.
    let e = t.sim.entities().iter().find(|e| e.alive).unwrap();
    assert_eq!(e.pos, [0.5, 1.0 + 1.2 - 0.125, 0.5]);
    t.sim.run(19);
    assert_eq!(t.items().len(), 1);
    t.sim.run(1);
    assert_eq!(t.items().len(), 2);
    assert_eq!(prop(&t, (0, 1, 0), "vault_state"), "ejecting");
    t.sim.run(20);
    assert_eq!(prop(&t, (0, 1, 0), "vault_state"), "inactive");
}

/// Potent sulfur at (0, 1, 0) under two blocks of water.
fn geyser(state: &str) -> T {
    let mut t = T::new();
    t.put((0, 1, 0), &format!("potent_sulfur[potent_sulfur_state={state}]"));
    t.put((0, 2, 0), "water");
    t.put((0, 3, 0), "water");
    t
}

fn vel(t: &T, uid: u64) -> [f64; 3] {
    t.sim.entities().iter().find(|e| e.uid == uid).unwrap().vel
}

#[test]
fn an_erupting_geyser_pushes_up_what_rises_slowly_above_it() {
    let mut t = geyser("erupting");
    let slow = t.item("minecraft:stone", [0.5, 6.0, 0.5], 1000);
    t.sim.run(1);
    // Gravity and drag first, in the item's own tick, then the push.
    let expected = -0.04 * 0.98f32 as f64 + 0.2f32 as f64;
    assert_eq!(vel(&t, slow)[1], expected);

    let mut t = geyser("erupting");
    t.sim.summon_item([0.5, 6.0, 0.5], [0.0, 1.0, 0.0], "minecraft:stone", 1, 1001);
    t.sim.run(1);
    // Two blocks of water push only what rises slower than 0.5 a tick.
    assert_eq!(vel(&t, 1001)[1], (1.0 - 0.04) * 0.98f32 as f64);
}

#[test]
fn a_dry_geyser_pushes_nothing() {
    let mut t = geyser("dry");
    t.put((0, 2, 0), "air");
    t.put((0, 3, 0), "air");
    let item = t.item("minecraft:stone", [0.5, 6.0, 0.5], 1000);
    t.sim.run(1);
    assert_eq!(vel(&t, item)[1], -0.04 * 0.98f32 as f64);
}

#[test]
fn a_dormant_geyser_erupts_when_its_countdown_runs_out() {
    let mut t = geyser("dormant");
    t.sim.load_block_entity(p((0, 1, 0)), tag(vec![("countdown", Nbt::Int(1))]));
    t.sim.run(19);
    assert_eq!(prop(&t, (0, 1, 0), "potent_sulfur_state"), "dormant");
    t.sim.run(1);
    assert_eq!(prop(&t, (0, 1, 0), "potent_sulfur_state"), "erupting");
}

#[test]
fn a_dormant_geyser_draws_its_wait_from_the_world_seed() {
    let mut t = geyser("dormant");
    t.sim.run(20);
    // `10 * (waterBlocks - 1) + nextIntBetweenInclusive(15, 30)`, less the count on the same tick.
    let Some(Nbt::Int(n)) = t.be_field((0, 1, 0), "countdown") else { panic!("no countdown") };
    assert!((24..=39).contains(&n), "{n}");
    let mut again = geyser("dormant");
    again.sim.run(20);
    assert_eq!(again.be_field((0, 1, 0), "countdown"), Some(Nbt::Int(n)));
}

/// `Entity.checkInsideBlocks` stops for what is not alive, which a dying mob is not.
#[test]
fn a_dying_mob_presses_no_plate() {
    for health in [10.0, 0.0] {
        let mut t = T::new();
        t.put((0, 1, 0), "oak_pressure_plate");
        let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
        let pig = t.sim.summon_mob("minecraft:pig", [0.5, 1.0, 0.5], &opts).unwrap();
        t.sim.living_by_id_mut(pig).unwrap().health = health;
        t.sim.run(1);
        assert_eq!(t.name((0, 1, 0)), format!("oak_pressure_plate[powered={}]", health > 0.0));
    }
}

/// `WitherBoss.makeStuckInBlock` does nothing.
#[test]
fn a_cobweb_does_not_hold_a_wither() {
    for (id, held) in [("minecraft:pig", true), ("minecraft:wither", false)] {
        let mut t = T::new();
        t.put((0, 1, 0), "cobweb");
        let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
        t.sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).unwrap();
        t.sim.run(1);
        assert_eq!(t.sim.entities()[0].stuck_speed_multiplier() != [0.0; 3], held, "{id}");
    }
}

/// `RedStoneOreBlock.interact` sparks even when lit: two floats of the level's generator for each of
/// the five sides that are not solid.
#[test]
fn touching_lit_redstone_ore_draws_for_its_sparks() {
    let mut t = T::new();
    t.put((0, 1, 0), "redstone_ore[lit=true]");
    let mut expected = t.sim.level_random();
    t.sim.attack(p((0, 1, 0)));
    for _ in 0..10 {
        expected.next_float();
    }
    assert_eq!(t.sim.level_random().next_float(), expected.next_float());
}

/// `Shapes.joinIsNotEmpty`: 0.5e-7 of an item inside a slab, once its box is deflated, is no
/// collision, so `ItemEntity.tick` does not push it out.
#[test]
fn an_item_a_hair_inside_a_slab_is_not_pushed_out() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone_slab[type=bottom]");
    let item = t.item("minecraft:stone", [0.5, 1.5 - 1.5e-7, 0.5], 1000);
    t.sim.run(1);
    let e = t.sim.entities().iter().find(|e| e.uid == item).unwrap();
    assert!(e.vel[1] < 0.05, "{:?}", e.vel);
}

/// `ItemEntity.tick` compares the water's height with `0.1F`, a little over 0.1.
#[test]
fn an_item_barely_in_water_still_falls() {
    let mut t = T::new();
    t.put((0, 1, 0), "water");
    let top = 1.0 + (8.0f32 / 9.0f32) as f64;
    let item = t.item("minecraft:stone", [0.5, top - 0.1000000007, 0.5], 1000);
    t.sim.run(1);
    let e = t.sim.entities().iter().find(|e| e.uid == item).unwrap();
    assert!(e.vel[1] < 0.0, "{:?}", e.vel);
}

/// `Entity.checkBelowWorld`: 64 blocks under the world an item is gone.
#[test]
fn an_item_far_below_the_world_is_gone() {
    let mut t = T::new();
    let item = t.item("minecraft:stone", [0.5, -129.0, 0.5], 1000);
    t.sim.run(1);
    assert!(!t.alive(item));
}

/// `PowderSnowBlock.entityInside` goes by `getKnownMovement`, which for a player is the step its
/// client reported and not the speed the server holds.
#[test]
fn a_player_wading_through_powder_snow_may_throw_a_snowflake() {
    for (wades, thrown) in [(true, true), (false, false)] {
        let mut t = T::new();
        t.put((0, 1, 0), "powder_snow");
        let p = t.sim.add_player([0.4, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
        t.sim.run(2);
        assert!(!t.noted("snowflake"));
        if wades {
            assert!(t.sim.walk_player(p, [0.45, 1.0, 0.5], true));
        }
        t.sim.run(1);
        assert_eq!(t.noted("snowflake"), thrown);
    }
}
