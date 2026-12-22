//! Objectives the game keeps up: `ServerPlayer.doTick`'s criteria, `awardKillScore`, `die` and
//! `awardStat`.

use super::*;
use rdk_core::Dir;
use rdk_sim::Slot;
use rdk_sim::world::Stack;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

fn objective(s: &mut Sim, name: &str, criteria: &str) {
    ok(s, &format!("scoreboard objectives add {name} {criteria}"));
}

fn player(s: &mut Sim, name: &str, x: f64, hand: Option<Stack>) -> u64 {
    let uid = s.add_player([x, 1.0, 0.5], &PlayerOptions { main_hand: hand, ..Default::default() });
    s.set_player_name(uid, name);
    uid
}

#[test]
fn a_players_state_is_told_when_it_changes() {
    let mut s = sim();
    objective(&mut s, "hp", "health");
    objective(&mut s, "food", "food");
    objective(&mut s, "air", "air");
    objective(&mut s, "lvl", "level");
    player(&mut s, "Me", 0.5, None);
    assert_eq!(s.score("Me", "hp"), None);
    s.tick();
    let told = |s: &Sim| ["hp", "food", "air", "lvl"].map(|o| s.score("Me", o));
    assert_eq!(told(&s), [Some(20), Some(20), Some(300), Some(0)]);
    // One made later has no score until the health changes.
    objective(&mut s, "late", "health");
    s.tick();
    assert_eq!(s.score("Me", "late"), None);
    ok(&mut s, "damage Me 2.5 minecraft:generic");
    ok(&mut s, "experience add Me 3 levels");
    s.tick();
    // `Mth.ceil(17.5)`.
    assert_eq!((s.score("Me", "hp"), s.score("Me", "late"), s.score("Me", "lvl")), (Some(18), Some(18), Some(3)));
    assert_eq!(told(&s)[1], Some(20));
    assert_eq!(super::told(&s), 0, "{:?}", s.notes());
}

#[test]
fn kills_and_deaths_count_for_both_sides() {
    let mut s = sim();
    for (name, criteria) in [
        ("all", "totalKillCount"),
        ("players", "playerKillCount"),
        ("deaths", "deathCount"),
        ("green", "teamkill.green"),
        ("byred", "killedByTeam.red"),
        ("mobs", "minecraft.custom:minecraft.mob_kills"),
        ("pigs", "killed:pig"),
        ("slain", "minecraft.killed_by:minecraft.player"),
        ("dealt", "custom:damage_taken"),
    ] {
        objective(&mut s, name, criteria);
    }
    player(&mut s, "A", 0.5, None);
    player(&mut s, "B", 5.5, None);
    ok(&mut s, "team add r");
    ok(&mut s, "team modify r color red");
    ok(&mut s, "team add g");
    ok(&mut s, "team modify g color green");
    ok(&mut s, "team join r A");
    ok(&mut s, "team join g B");
    ok(&mut s, "summon pig 3 1 5 {Tags:['p']}");
    ok(&mut s, "damage @e[tag=p,limit=1] 100 minecraft:player_attack by A");
    let of = |s: &Sim, who: &str| ["all", "players", "mobs", "pigs", "green"].map(|o| s.score(who, o).unwrap_or(0));
    assert_eq!(of(&s, "A"), [1, 0, 1, 1, 0]);
    ok(&mut s, "damage B 100 minecraft:player_attack by A");
    // `ServerPlayer.die` does not call `killedEntity`, so no statistic `killed` counts.
    assert_eq!(of(&s, "A"), [2, 1, 1, 1, 1]);
    assert_eq!(["deaths", "byred", "slain", "dealt"].map(|o| s.score("B", o)), [Some(1), Some(1), Some(1), Some(1000)]);
    assert_eq!((s.score("A", "deaths"), s.score("A", "byred")), (None, None));
}

#[test]
fn statistics_of_what_a_player_does_are_counted() {
    let mut s = sim();
    for (name, criteria) in [
        ("mined", "minecraft.mined:minecraft.stone"),
        ("used", "minecraft.used:minecraft.wooden_pickaxe"),
        ("broken", "minecraft.broken:minecraft.wooden_pickaxe"),
        ("got", "minecraft.picked_up:minecraft.cobblestone"),
        ("threw", "minecraft.dropped:minecraft.cobblestone"),
        ("drops", "minecraft.custom:minecraft.drop"),
        ("barrel", "minecraft.custom:minecraft.open_barrel"),
        ("time", "minecraft.custom:minecraft.play_time"),
        ("sneak", "minecraft.custom:minecraft.sneak_time"),
    ] {
        objective(&mut s, name, criteria);
    }
    ok(&mut s, "fill -3 0 -3 6 0 3 stone");
    put(&mut s, (1, 1, 0), "stone");
    put(&mut s, (0, 1, 2), "barrel");
    // One use is left: a wooden pickaxe takes 59.
    let worn = Some("{\"minecraft:damage\":58}".to_string());
    let pick = Stack { item: "minecraft:wooden_pickaxe".into(), count: 1, max: 1, components: worn };
    let me = player(&mut s, "Me", 0.5, Some(pick));
    let barrel = Pos::new(0, 1, 2);
    s.player_use_item_on(me, Slot::MainHand, barrel, Dir::North, [0.5, 1.5, 2.0]);
    s.player_close_container(me);
    assert!(s.player_destroy_block(me, Pos::new(1, 1, 0)));
    let all = |s: &Sim, names: &[&str]| names.iter().map(|o| s.score("Me", o).unwrap_or(0)).collect::<Vec<_>>();
    assert_eq!(all(&s, &["mined", "used", "broken", "barrel"]), [1, 1, 1, 1]);
    // The cobblestone can be taken after 10 ticks.
    for _ in 0..30 {
        s.tick();
    }
    assert_eq!(all(&s, &["got", "time", "sneak"]), [1, 30, 0]);
    assert_eq!(s.player_stat(me, "minecraft.custom:minecraft.play_time"), 30);
    assert!(s.player_drop_selected(me, true));
    assert_eq!(all(&s, &["threw", "drops"]), [1, 1]);
}

#[test]
fn a_predicate_asks_for_a_players_statistics() {
    let mut s = sim();
    player(&mut s, "Me", 0.5, None);
    for _ in 0..5 {
        s.tick();
    }
    let test = |s: &mut Sim, least: i32| {
        let stats = format!("[{{type:'custom',stat:'play_time',value:{{min:{least}}}}}]");
        let of = format!("{{type:'entity_properties',entity:'this',predicate:{{'minecraft:type_specific/player':{{stats:{stats}}}}}}}");
        result(s, &format!("execute as Me if predicate {of}"))
    };
    assert_eq!((test(&mut s, 5), test(&mut s, 6)), (1, 0));
    assert_eq!(told(&s), 0, "{:?}", s.notes());
}

#[test]
fn a_statistic_nothing_counts_is_noted() {
    let mut s = sim();
    objective(&mut s, "a", "minecraft.custom:minecraft.jump");
    assert_eq!(told(&s), 0);
    objective(&mut s, "b", "minecraft.crafted:minecraft.stick");
    objective(&mut s, "c", "custom:raid_win");
    assert_eq!(told(&s), 2);
    assert_eq!(syntax(&mut s, "scoreboard objectives add d custom:nothing"), "argument.criteria.invalid: custom:nothing");
}

/// Armour that thorns wears out breaks as any other does (`onEquippedItemBroken`).
#[test]
fn an_item_an_enchantment_breaks_is_counted() {
    let mut s = sim();
    ok(&mut s, "fill -3 0 -3 6 0 6 stone");
    let me = player(&mut s, "Me", 0.5, None);
    let other = player(&mut s, "Other", 2.5, None);
    // 528 uses: the blow takes one and thorns two.
    ok(&mut s, "item replace entity Me armor.chest with diamond_chestplate[damage=525,enchantments={thorns:7}]");
    s.tick();
    assert!(s.player_attack(other, me));
    assert_eq!(count(&mut s, "Me if items entity Me armor.chest *"), 0);
    assert_eq!(s.player_stat(me, "minecraft.broken:minecraft.diamond_chestplate"), 1);
}

/// `ServerPlayer.die`: only a spectator keeps what it has.
#[test]
fn a_dead_spectator_drops_nothing() {
    for (mode, dropped) in [("survival", 1), ("spectator", 0)] {
        let mut s = sim();
        let dirt = Stack { count: 1, ..s.held("dirt") };
        let me = player(&mut s, "Me", 0.5, Some(dirt));
        ok(&mut s, &format!("gamemode {mode} Me"));
        ok(&mut s, "kill Me");
        assert_eq!(s.player_stat(me, "minecraft.custom:minecraft.deaths"), 1, "{mode}");
        assert_eq!(count(&mut s, "@e[type=item]"), dropped, "{mode}");
    }
}
