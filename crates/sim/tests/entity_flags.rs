//! What a saved entity's `NoGravity`, `Invulnerable` and `Silent` do when it is not living, and what
//! an interaction entity remembers. Expected values are read from the methods each test names.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{PlayerOptions, Rules, Sim, Slot};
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

/// A stone floor from -8 to 8 at y 0.
fn sim() -> Sim {
    let mut sim = Sim::new(data(), Rules::detect(&data()));
    sim.seed(5);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), "stone");
        }
    }
    sim
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn load(sim: &mut Sim, tag: &str, at: [f64; 3]) -> u64 {
    sim.load_entity(&from_snbt(tag).unwrap(), Some(at)).expect("an entity")
}

fn there(sim: &Sim, uid: u64) -> bool {
    sim.entities().iter().any(|e| e.uid == uid && e.alive)
}

fn height(sim: &Sim, uid: u64) -> f64 {
    sim.entities().iter().find(|e| e.uid == uid).unwrap().pos[1]
}

fn field(sim: &Sim, uid: u64, key: &str) -> Option<Nbt> {
    match sim.entity_data(uid) {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

const STONE: &str = "Item:{id:\"minecraft:stone\",count:1}";

/// `Entity.getGravity`: none with `NoGravity`, which is saved again.
#[test]
fn what_has_no_gravity_hangs_in_the_air() {
    let kinds = [
        format!("id:item,{STONE}"),
        "id:tnt,fuse:80s".into(),
        "id:falling_block,BlockState:{Name:\"minecraft:sand\"}".into(),
        "id:minecart".into(),
        "id:oak_boat".into(),
        "id:experience_orb,Value:1s".into(),
        "id:arrow".into(),
    ];
    for kind in kinds {
        for hangs in [true, false] {
            let mut s = sim();
            let e = load(&mut s, &format!("{{{kind},NoGravity:{hangs}}}"), [0.5, 6.0, 0.5]);
            s.run(5);
            assert_eq!(height(&s, e) == 6.0, hangs, "{kind}");
            assert_eq!(field(&s, e, "NoGravity").is_some(), hangs, "{kind}");
        }
    }
}

/// `Entity.isInvulnerableToBase`: an invulnerable item, orb, minecart or boat outlasts an explosion
/// that ends the others.
#[test]
fn what_is_invulnerable_outlasts_an_explosion() {
    let kinds = [format!("id:item,{STONE}"), "id:experience_orb,Value:1s".into(), "id:minecart".into(), "id:oak_boat".into()];
    for kind in kinds {
        for safe in [true, false] {
            let mut s = sim();
            let e = load(&mut s, &format!("{{{kind},NoGravity:1b,Invulnerable:{safe}}}"), [1.5, 1.0, 0.5]);
            s.summon_tnt([0.5, 1.0, 0.5], [0.0; 3], 1, 900);
            s.run(2);
            assert_eq!(there(&s, e), safe, "{kind}");
        }
    }
}

/// `Interaction.skipAttackInteraction` and `interact`: who hit it and who used it last, and when;
/// `getLastAttacker` and `getTarget` are what `execute on` finds.
#[test]
fn an_interaction_remembers_who_hit_and_used_it() {
    let mut s = sim();
    let it = s.summon_interaction([0.5, 1.0, 2.5], 1.0, 1.0, false);
    let [a, b] = [-0.5, 1.5].map(|x| s.add_player([x, 1.0, 0.5], &PlayerOptions::default()));
    s.run(3);
    assert_eq!((field(&s, it, "attack"), field(&s, it, "interaction")), (None, None));
    s.player_attack(a, it);
    s.run(2);
    s.player_interact(b, it, Slot::MainHand);
    let when = |key: &str| match field(&s, it, key) {
        Some(Nbt::Compound(m)) => match m.get("timestamp") {
            Some(Nbt::Long(t)) => *t,
            other => panic!("{other:?}"),
        },
        other => panic!("{key}: {other:?}"),
    };
    assert_eq!(when("interaction") - when("attack"), 2);
    let run = |s: &mut Sim, c: &str| assert!(s.run_command(Pos::new(0, 1, 0), c).is_empty(), "{c}");
    run(&mut s, "execute as @e[type=interaction] on attacker run tag @s add hit");
    run(&mut s, "execute as @e[type=interaction] on target run tag @s add used");
    let tags = |uid| s.entities().iter().find(|e| e.uid == uid).unwrap().tags.clone();
    assert_eq!((tags(a), tags(b)), (vec!["hit".to_string()], vec!["used".to_string()]));

    let Some(Nbt::Compound(mut tag)) = s.entity_data(it) else { panic!("no data") };
    tag.remove("UUID");
    tag.insert("id".into(), Nbt::String("interaction".into()));
    let copy = s.load_entity(&Nbt::Compound(tag), Some([4.5, 1.0, 2.5])).unwrap();
    assert_eq!(field(&s, copy, "attack"), field(&s, it, "attack"));
}

/// `Interaction.getLastAttacker` and `getTarget` go through `Level.getPlayerByUUID`: a mob whose
/// UUID is saved there is not found.
#[test]
fn an_interaction_finds_only_players() {
    let mut s = sim();
    let pig = load(&mut s, "{id:pig,NoAI:1b,UUID:[I;1,2,3,4]}", [3.5, 1.0, 0.5]);
    let who = "{player:[I;1,2,3,4],timestamp:1L}";
    load(&mut s, &format!("{{id:interaction,attack:{who},interaction:{who}}}"), [0.5, 1.0, 0.5]);
    for relation in ["attacker", "target"] {
        s.run_command(Pos::new(0, 1, 0), &format!("execute as @e[type=interaction] on {relation} run tag @s add found"));
    }
    assert!(s.entities().iter().find(|e| e.uid == pig).unwrap().tags.is_empty());
}

/// `PrimedTnt.tick` goes on after `handlePortal`: TNT whose fuse runs out in the tick it leaves
/// explodes where it was as well.
#[test]
fn tnt_that_leaves_as_its_fuse_ends_explodes_here_too() {
    for (fuse, explodes) in [(2, true), (3, false)] {
        let mut s = sim();
        put(&mut s, (0, 1, 0), "end_portal");
        let item = load(&mut s, &format!("{{id:item,{STONE},NoGravity:1b}}"), [2.5, 1.5, 0.5]);
        s.summon_tnt([0.5, 1.0, 0.5], [0.0; 3], fuse, 900);
        s.run(6);
        assert_eq!(s.take_departed().len(), 1, "{fuse}");
        assert_eq!(there(&s, item), !explodes, "{fuse}");
    }
}

/// `Entity.isFreezing` of what is not living: powder snow freezes it a tick at a time, it is saved,
/// and only fire or lava thaws it, with a hiss (`playEntityOnFireExtinguishedSound`).
#[test]
fn a_frozen_item_thaws_in_fire_with_a_hiss() {
    for (block, ticks, after, hisses) in
        [("powder_snow", 5, Some(6), false), ("air", 5, Some(5), false), ("fire", 5, None, true), ("fire", 0, None, false)]
    {
        let mut sim = sim();
        put(&mut sim, (0, 1, 0), block);
        let said = sim.run_command(
            Pos::new(0, 1, 0),
            &format!("summon item 0.5 1 0.5 {{Item:{{id:\"netherite_ingot\",count:1}},TicksFrozen:{ticks}}}"),
        );
        assert!(said.is_empty(), "{said:?}");
        let uid = sim.entities().last().unwrap().uid;
        let mut own = sim.entity_random(uid).unwrap();
        sim.run(1);
        if hisses {
            own.next_float();
            own.next_float();
        }
        assert_eq!(field(&sim, uid, "TicksFrozen"), after.map(Nbt::Int), "{block}");
        assert_eq!(sim.entity_random(uid).unwrap().next_long(), own.next_long(), "{block} {ticks}");
    }
}
