//! Methods single types override (`canRide`, `isFlapping`, `decreaseAirSupply`, `canFallInLove`,
//! `thunderHit`, `hurtArmor`), and the numbers loot reads from scores and command storage.
//! Expected values are worked out from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::nbt::Nbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// A stone floor from -8 to 8 at y 0, with no random ticks.
fn sim() -> Sim {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data(), rules);
    sim.seed(5);
    fill(&mut sim, (-8, 0, -8), (8, 0, 8), "stone");
    sim
}

fn fill(sim: &mut Sim, from: (i32, i32, i32), to: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    for x in from.0..=to.0 {
        for y in from.1..=to.1 {
            for z in from.2..=to.2 {
                sim.put(Pos::new(x, y, z), s);
            }
        }
    }
}

fn mob(sim: &mut Sim, id: &str, at: [f64; 3], no_ai: bool) -> u64 {
    sim.summon_mob(id, at, &MobOptions { reason: None, no_ai, ..Default::default() }).expect("a mob")
}

fn stack(item: &str) -> Stack {
    Stack { item: format!("minecraft:{item}"), count: 1, max: 64, components: None }
}

fn field(sim: &Sim, uid: u64, key: &str) -> Option<Nbt> {
    match sim.entity_data(uid) {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

fn command(sim: &mut Sim, text: &str) {
    let said = sim.run_command(Pos::new(0, 1, 0), text);
    assert!(said.is_empty(), "{text}: {said:?}");
}

/// `IronGolem.decreaseAirSupply` gives back what it was given; a pig drowns meanwhile.
#[test]
fn an_iron_golem_does_not_drown() {
    let mut s = sim();
    fill(&mut s, (-3, 1, -3), (3, 7, 3), "stone");
    fill(&mut s, (-2, 1, -2), (2, 6, 2), "water");
    let golem = mob(&mut s, "iron_golem", [1.0, 1.0, 1.0], true);
    let pig = mob(&mut s, "pig", [-1.0, 1.0, -1.0], true);
    s.run(900);
    assert_eq!(field(&s, golem, "Air"), Some(Nbt::Short(300)));
    assert_eq!(s.living_by_id(golem).unwrap().health, 100.0);
    assert!(s.living_by_id(pig).is_none_or(|l| l.health <= 0.0), "the pig drowns");
}

/// `WitherBoss.canRide` and `EnderDragon.canRide` are false.
#[test]
fn bosses_ride_nothing() {
    for (id, rides) in [("pig", true), ("wither", false), ("ender_dragon", false)] {
        let mut s = sim();
        let camel = mob(&mut s, "camel", [0.5, 1.0, 0.5], true);
        let m = mob(&mut s, id, [0.5, 1.0, 0.5], true);
        assert_eq!(s.start_riding(m, camel), rides, "{id}");
    }
}

/// `Allay`, `Bee` and `Parrot` have their own `isFlapping`: a `flap` a sculk sensor hears as they
/// move over air.
#[test]
fn small_fliers_flap() {
    for id in ["allay", "bee", "parrot"] {
        let mut s = sim();
        fill(&mut s, (0, 1, 0), (0, 1, 0), "sculk_sensor");
        mob(&mut s, id, [0.5, 6.0, 0.5], false);
        let heard = (0..30).any(|_| {
            s.run(1);
            s.data().get(s.get(Pos::new(0, 1, 0)), "sculk_sensor_phase") == Some("active")
        });
        assert!(heard, "{id}");
    }
}

/// `canFallInLove`: a turtle with an egg, a scared armadillo and any happy ghast refuse.
#[test]
fn some_animals_take_food_but_not_love() {
    let cases = [
        ("turtle", "seagrass", "{has_egg:0b}", true),
        ("turtle", "seagrass", "{has_egg:1b}", false),
        ("armadillo", "spider_eye", "{state:\"idle\"}", true),
        ("armadillo", "spider_eye", "{state:\"scared\"}", false),
        ("happy_ghast", "snowball", "{}", false),
    ];
    for (id, food, tag, loves) in cases {
        let mut s = sim();
        command(&mut s, &format!("summon {id} 0.5 1 0.5 {tag}"));
        let m = s.entities().iter().find(|e| e.alive).expect("the animal").uid;
        let p = s.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(stack(food)), ..Default::default() });
        s.interact_mob(m, p, Slot::MainHand);
        let love = matches!(field(&s, m, "InLove"), Some(Nbt::Int(n)) if n > 0);
        assert_eq!(love, loves, "{id} {tag}");
    }
}

/// `Evoker.EvokerWololoSpellGoal`: with no target it turns a blue sheep red, and leaves others.
#[test]
fn an_evoker_turns_a_blue_sheep_red() {
    for (color, after) in [("blue", 14), ("green", 13)] {
        let mut s = sim();
        mob(&mut s, "evoker", [0.5, 1.0, 0.5], false);
        let sheep = mob(&mut s, "sheep", [3.5, 1.0, 0.5], true);
        assert!(s.set_sheep_wool(sheep, color, false));
        s.run(200);
        assert_eq!(field(&s, sheep, "Color"), Some(Nbt::Byte(after)), "{color}");
    }
}

/// `Cushion.thunderHit` breaks it, and its item, invulnerable for 20 ticks, outlives the bolt;
/// `ArmorStand.thunderHit` does nothing.
#[test]
fn lightning_breaks_a_cushion_and_spares_its_item() {
    let mut s = sim();
    command(&mut s, "gamerule fire_spread_radius_around_player 0");
    command(&mut s, "summon armor_stand 1.5 1 0.5");
    let stand = s.entities().last().unwrap().uid;
    let cushion = s.summon_cushion([-0.5, 1.0, 0.5], "white").expect("a cushion");
    s.summon_lightning([0.5, 1.0, 0.5], false);
    s.run(3);
    assert!(s.entity_index(stand).is_some_and(|i| s.entities()[i].alive));
    assert_eq!(field(&s, stand, "Fire"), Some(Nbt::Short(0)));
    assert!(s.entity_index(cushion).is_none_or(|i| !s.entities()[i].alive));
    let dropped = s
        .entities()
        .iter()
        .filter(|e| {
            e.alive && matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:white_cushion")
        })
        .count();
    assert_eq!(dropped, 1);
}

/// `AbstractHorse.causeFallDamage` hurts the rider only when it hurts the horse, whose safe fall is
/// six blocks; `Llama`'s does nothing below six; under a pig the rider falls its own height.
#[test]
fn a_horse_breaks_its_riders_fall() {
    // Falls of five and nine blocks: the rider's own damage is `fall - 3`.
    for (id, five, nine) in [("pig", 2.0, 6.0), ("horse", 0.0, 6.0), ("camel", 0.0, 6.0), ("llama", 0.0, 6.0)] {
        for (height, want) in [(5, five), (9, nine)] {
            let mut s = sim();
            let mount = mob(&mut s, id, [0.5, 1.0 + height as f64, 0.5], false);
            let rider = mob(&mut s, "zombie", [0.5, 1.0 + height as f64, 0.5], true);
            s.set_clock(18000);
            assert!(s.start_riding(rider, mount));
            let full = s.living_by_id(rider).unwrap().health;
            s.run(40);
            assert_eq!(full - s.living_by_id(rider).unwrap().health, want, "{id} from {height}");
        }
    }
}

/// How worn the item in `slot` is.
fn wear(sim: &Sim, uid: u64, slot: Slot) -> Option<i32> {
    let st = sim.living_by_id(uid)?.item(slot)?;
    let c =
        st.components.as_deref().map_or(Nbt::Compound(Default::default()), |c| rdk_core::nbt::from_snbt(c).unwrap());
    match rdk_core::nbt::path(&c, &["minecraft:damage"]) {
        Some(Nbt::Int(n)) => Some(*n),
        _ => Some(0),
    }
}

/// `Player.hurtArmor`: each piece wears by a quarter of the damage, at least 1, unless the damage
/// passes armor by, the item resists it or never wears when hurt (an elytra).
#[test]
fn a_hurt_players_armor_wears() {
    let cases = [
        ("mob_attack", 12, "iron_helmet", "iron_chestplate", (3, 3)),
        ("mob_attack", 1, "iron_helmet", "elytra", (1, 0)),
        ("magic", 12, "iron_helmet", "iron_chestplate", (0, 0)),
        ("lava", 4, "netherite_helmet", "iron_chestplate", (0, 1)),
        // `Player.hurtHelmet` as well: 8 / 4, then three quarters of 8 over 4.
        ("falling_anvil", 8, "iron_helmet", "iron_chestplate", (3, 1)),
    ];
    for (kind, amount, head, chest, want) in cases {
        let mut s = sim();
        let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
        let l = s.living_by_id_mut(p).unwrap();
        l.equipment[Slot::Head as usize] = Some(stack(head));
        l.equipment[Slot::Chest as usize] = Some(stack(chest));
        s.run(2);
        command(&mut s, &format!("damage @a[limit=1] {amount} minecraft:{kind}"));
        assert_eq!((wear(&s, p, Slot::Head), wear(&s, p, Slot::Chest)), (Some(want.0), Some(want.1)), "{kind}");
    }
}

/// `ScoreboardValue` and `StorageValue`: the number, or the fallback when there is none, the path
/// finds several or it finds no number.
#[test]
fn loot_numbers_come_from_scores_and_storage() {
    let mut s = sim();
    command(&mut s, "scoreboard objectives add o dummy");
    command(&mut s, "scoreboard players set #a o 7");
    command(&mut s, "data merge storage rdk:s {n:5.9d,l:[1,2],t:\"x\"}");
    let score = |who: &str| {
        format!(
            "{{type:\"minecraft:score\",target:{{type:\"minecraft:fixed\",name:\"{who}\"}},score:\"o\",fallback:3}}"
        )
    };
    let stored = |path: &str| format!("{{type:\"minecraft:storage\",storage:\"rdk:s\",path:\"{path}\",fallback:3}}");
    // `floatValue` of a stored double, which `intValue` cuts to 5.
    let float = stored("n");
    command(
        &mut s,
        &format!(
            "execute if predicate {{type:\"minecraft:float_value_check\",value:{float},test:{{min:5.8,max:6.0}}}} run scoreboard players set #f o 1"
        ),
    );
    assert_eq!(s.score("#f", "o"), Some(1));
    let cases = [
        (score("#a"), 7),
        (score("#b"), 3),
        (stored("n"), 5),
        (stored("l[]"), 3),
        (stored("l[1]"), 2),
        (stored("t"), 3),
    ];
    for (value, want) in cases {
        for (range, passes) in [(want, true), (want + 1, false)] {
            command(&mut s, "scoreboard players set #r o 0");
            s.run_command(
                Pos::new(0, 1, 0),
                &format!("execute if predicate {{type:\"minecraft:int_value_check\",value:{value},test:{range}}} run scoreboard players set #r o 1"),
            );
            assert_eq!(s.score("#r", "o"), Some(passes as i32), "{value} against {range}");
        }
    }
}

/// `Strider.nextStep`, `SkeletonHorse.getWaterSlowDown`, `ZombieHorse.sunProtectionSlot`,
/// `Pillager.getPreferredWeaponType` and `Llama.getStrength`.
#[test]
fn single_types_have_their_own_constants() {
    let mut s = sim();
    let mut at = |id: &str| {
        let u = mob(&mut s, id, [0.5, 1.0, 0.5], true);
        s.entity_index(u).unwrap()
    };
    let (strider, bones, zombie, pillager) = (at("strider"), at("skeleton_horse"), at("zombie_horse"), at("pillager"));
    assert_eq!(s.mob_kind(strider).next_step(&s, strider), 0.6);
    assert_eq!(s.mob_kind(bones).water_slow_down(), 0.96);
    assert_eq!(s.mob_kind(bones).sun_protection_slot(), Slot::Head);
    assert_eq!(s.mob_kind(zombie).sun_protection_slot(), Slot::Body);
    assert_eq!(s.mob_kind(zombie).charge_speed_modifier(&s, zombie), 1.4);
    assert!(!s.mob_kind(zombie).can_fall_in_love(&s, zombie));
    assert_eq!(s.mob_kind(pillager).preferred_weapon_tag(&s, pillager), Some("minecraft:pillager_preferred_weapons"));
    command(&mut s, "summon llama 4 1 4 {Strength:4}");
    let llama = s.entities().len() - 1;
    assert_eq!(s.mob_kind(llama).llama_strength(&s, llama), 4);
}

/// `CreakingHeartBlockEntity` saves its creaking's UUID and finds it again by it, where a creaking
/// its heart does not know (`isProtector`) is torn down.
#[test]
fn a_loaded_heart_finds_its_creaking() {
    let mut s = sim();
    s.set_clock(18000);
    fill(&mut s, (0, 1, 0), (0, 3, 0), "pale_oak_log[axis=y]");
    fill(&mut s, (0, 2, 0), (0, 2, 0), "creaking_heart[axis=y,creaking_heart_state=awake,natural=true]");
    let heart = Pos::new(0, 2, 0);
    let creaking = mob(&mut s, "creaking", [4.5, 1.0, 0.5], false);
    assert!(s.bind_creaking(creaking, heart));
    command(&mut s, "data modify storage rdk:s heart set from block 0 2 0 creaking");
    command(&mut s, "data modify storage rdk:s mob set from entity @e[type=creaking,limit=1] UUID");
    let store = s.command_storage("rdk:s").expect("the storage").clone();
    let saved = |key: &str| rdk_core::nbt::path(&store, &[key]).cloned();
    assert_eq!(saved("heart"), saved("mob"));
    assert!(saved("heart").is_some());

    for known in [true, false] {
        let mut s = sim();
        s.set_clock(18000);
        fill(&mut s, (0, 1, 0), (0, 3, 0), "pale_oak_log[axis=y]");
        fill(&mut s, (0, 2, 0), (0, 2, 0), "creaking_heart[axis=y,creaking_heart_state=awake,natural=true]");
        if known {
            s.load_block_entity(heart, rdk_core::nbt::from_snbt("{creaking:[I;1,2,3,4]}").unwrap());
        }
        let tag = "{id:\"minecraft:creaking\",UUID:[I;1,2,3,4],Pos:[4.5d,1.0d,0.5d],home_pos:[I;0,2,0]}";
        let c = s.load_entity(&rdk_core::nbt::from_snbt(tag).unwrap(), None).expect("a creaking");
        s.run(60);
        assert_eq!(s.heart_creaking(heart) == Some(c), known);
        assert_eq!(s.living_by_id(c).is_some_and(|l| l.health > 0.0), known);
    }
}

/// `CopperGolemStatueBlockEntity.removeStatue`: the golem takes the statue's name.
#[test]
fn a_named_statue_becomes_a_named_golem() {
    let mut s = sim();
    fill(&mut s, (0, 1, 0), (0, 1, 0), "copper_golem_statue");
    s.load_block_entity(
        Pos::new(0, 1, 0),
        rdk_core::nbt::from_snbt("{components:{\"minecraft:custom_name\":\"Rusty\"}}").unwrap(),
    );
    let p = s.add_player([2.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(stack("iron_axe")), ..Default::default() });
    s.player_use_item_on(p, Slot::MainHand, Pos::new(0, 1, 0), rdk_core::Dir::East, [1.0, 1.5, 0.5]);
    let golem = s.entities().iter().find(|e| e.alive && e.uid != p).expect("a golem").uid;
    assert_eq!(field(&s, golem, "CustomName"), Some(Nbt::String("Rusty".into())));
}

/// `CopperGolemStatueBlockEntity.createStatue`: the statue takes the golem's name, as a component,
/// and the item it drops has it.
#[test]
fn a_named_golem_becomes_a_named_statue() {
    for name in [Some("Rusty"), None] {
        let mut s = sim();
        s.set_clock(6000);
        let tag = name.map_or(String::new(), |n| format!("CustomName:\"{n}\","));
        command(&mut s, &format!("summon copper_golem 0.5 1 0.5 {{{tag}weather_state:\"oxidized\",next_weather_age:0L,NoAI:1b}}"));
        let at = Pos::new(0, 1, 0);
        let turned = (0..5000).any(|_| {
            s.run(1);
            s.data().name(s.get(at)).to_string().starts_with("oxidized_copper_golem_statue")
        });
        assert!(turned, "it never turned");
        s.run_command(at, "data modify storage rdk:s name set from block 0 1 0 components.minecraft:custom_name");
        let stored = s.command_storage("rdk:s").and_then(|t| rdk_core::nbt::path(t, &["name"]).cloned());
        assert_eq!(stored, name.map(|n| Nbt::String(n.into())));
        command(&mut s, "setblock 0 1 0 air destroy");
        let dropped = s.entities().iter().find_map(|e| match &e.kind {
            EntityKind::Item { stack, .. } => Some(stack.clone()),
            _ => None,
        });
        let components = dropped.expect("the statue").components.unwrap_or_default();
        assert_eq!(components.contains("Rusty"), name.is_some(), "{components}");
    }
}

/// `Parrot.checkFallDamage` does nothing: its fall counts, but is not forgotten where it lands, as
/// a chicken's is.
#[test]
fn a_parrot_keeps_its_fall_on_the_ground() {
    for (id, keeps) in [("parrot", true), ("chicken", false)] {
        let mut s = sim();
        let m = mob(&mut s, id, [0.5, 8.0, 0.5], false);
        let e = |s: &Sim| s.entities().iter().find(|e| e.uid == m).unwrap().clone();
        let landed = (0..400).any(|_| {
            s.run(1);
            e(&s).on_ground
        });
        assert!(landed, "{id}");
        assert_eq!(e(&s).fall_distance > 1.0, keeps, "{id}");
    }
}

/// `Entity.canCollideWith` leaves out what rides the same vehicle: a happy ghast rises with a
/// shulker on its back, and one above it that does not ride holds it down.
#[test]
fn a_mount_does_not_bump_into_its_rider() {
    for rides in [true, false] {
        let mut s = sim();
        let shulker = "{id:\"minecraft:shulker\",NoAI:1b}";
        let on = if rides { format!("Passengers:[{shulker}],") } else { String::new() };
        command(&mut s, &format!("summon happy_ghast 0.5 2 0.5 {{{on}Motion:[0d,0.4d,0d]}}"));
        let ghast = s.entities()[0].uid;
        if !rides {
            command(&mut s, "summon shulker 0.5 6 0.5 {NoAI:1b}");
        }
        // The rider is put on its back only after the first tick's move.
        s.run(5);
        let y = s.entities().iter().find(|e| e.uid == ghast).unwrap().pos[1];
        assert_eq!(y > 3.0, rides, "{y}");
    }
}

/// `Wolf.hurtArmor` and `Horse.hurtArmor`: what is on the body wears by a quarter of the damage if
/// it wears when hurt, which horse armor does not; other mobs' does not wear. Wolf armor takes
/// thorns so, as those get past it to the wolf.
#[test]
fn a_hurt_wolfs_and_horses_armor_wears() {
    let cases = [
        ("wolf", "wolf_armor", "thorns", 2),
        ("wolf", "wolf_armor", "magic", 0),
        ("horse", "iron_chestplate", "mob_attack", 2),
        ("horse", "diamond_horse_armor", "mob_attack", 0),
        ("donkey", "iron_chestplate", "mob_attack", 0),
    ];
    for (id, armor, kind, want) in cases {
        let mut s = sim();
        let m = mob(&mut s, id, [0.5, 1.0, 0.5], true);
        s.living_by_id_mut(m).unwrap().equipment[Slot::Body as usize] = Some(stack(armor));
        s.run(2);
        assert!(s.damage_entity(m, &format!("minecraft:{kind}"), 8.0));
        assert_eq!(wear(&s, m, Slot::Body), Some(want), "{id} {armor} {kind}");
    }
}

/// `MobEffectUtil.hasWaterBreathing` and `shouldEffectsRefillAirsupply`: breath of the nautilus
/// keeps the air as it is, and water breathing gives it back whether or not both are there.
#[test]
fn breath_of_the_nautilus_holds_the_air() {
    let effect = |id: &str| format!("{{id:\"minecraft:{id}\",duration:900}}");
    let (hold, refill) = (effect("breath_of_the_nautilus"), effect("water_breathing"));
    let cases = [(String::new(), 90), (hold.clone(), 100), (refill.clone(), 140), (format!("{hold},{refill}"), 140)];
    for (effects, air) in cases {
        let mut s = sim();
        fill(&mut s, (-3, 1, -3), (3, 7, 3), "stone");
        fill(&mut s, (-2, 1, -2), (2, 6, 2), "water");
        s.run(1);
        command(&mut s, &format!("summon pig 0.5 1 0.5 {{NoAI:1b,Air:100s,active_effects:[{effects}]}}"));
        let pig = s.entities()[0].uid;
        // In its first tick the eyes are not yet known to be in water.
        s.run(1);
        let Some(Nbt::Short(from)) = field(&s, pig, "Air") else { panic!("no air") };
        s.run(10);
        assert_eq!(field(&s, pig, "Air"), Some(Nbt::Short(from + air - 100)), "{effects}");
    }
}

/// `LivingEntity.baseTick`: a player whose abilities make it invulnerable does not lose air.
#[test]
fn a_creative_player_keeps_its_air() {
    for (creative, keeps) in [(true, true), (false, false)] {
        let mut s = sim();
        fill(&mut s, (-3, 1, -3), (3, 7, 3), "stone");
        fill(&mut s, (-2, 1, -2), (2, 6, 2), "water");
        let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative, flying: creative, ..Default::default() });
        s.run(50);
        assert_eq!(field(&s, p, "Air") == Some(Nbt::Short(300)), keeps, "{creative}");
    }
}

/// `Player.getFireImmuneTicks`: a player stands in fire for 20 ticks before it burns, a mob burns
/// at once; `Player.setRemainingFireTicks` holds a creative player's fire at 1.
#[test]
fn a_player_catches_fire_after_a_second() {
    let mut s = sim();
    let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let c = s.add_player([4.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    let pig = mob(&mut s, "pig", [-3.5, 1.0, 0.5], true);
    s.run(3);
    let fire = |s: &Sim, uid| field(s, uid, "Fire");
    assert_eq!([p, c, pig].map(|u| fire(&s, u)), [-20, -20, 0].map(|t| Some(Nbt::Short(t))));
    for x in [0, 4, -4] {
        fill(&mut s, (x, 1, 0), (x, 1, 0), "fire");
    }
    s.run(19);
    assert_eq!([p, c].map(|u| fire(&s, u)), [-1, -1].map(|t| Some(Nbt::Short(t))));
    assert!(matches!(fire(&s, pig), Some(Nbt::Short(t)) if t > 100));
    s.run(1);
    assert_eq!([p, c].map(|u| fire(&s, u)), [160, 1].map(|t| Some(Nbt::Short(t))));
}
