//! What the farm animals share: their loot context, gift loot tables, `AgeableMob.ageUp`,
//! `BlockPos.closerToCenterThan`, and the choosy `alertOthers` and target checks.

use crate::Sim;

use crate::loot::LootParams;
use crate::mob::goals::TargetGoal;
use crate::mob::sensing::inflate;
use crate::mob::util::reduced_tick_delay;
use crate::mob::EntityFilter;
use crate::world::Stack;
use rdk_core::Pos;

/// The loot context of mob `i` as `THIS_ENTITY` at its own position, with what its type says of
/// it to `entity_properties` conditions.
pub(crate) fn mob_loot_params(sim: &Sim, i: usize) -> LootParams {
    let kind = sim.mob_kind(i);
    let params = LootParams {
        entity: true,
        on_fire: sim.entities[i].fire > 0 && !sim.living(i).info.fire_immune,
        entity_data: kind.loot_entity_data(sim, i),
        ..LootParams::block(sim.entities[i].block_pos(), sim.air())
    };
    LootParams { state: None, ..params }
}

/// `LivingEntity.dropFromGiftLootTable(level, key, this::spawnAtLocation)`: each stack an item
/// where the mob stands, with the default pickup delay. Returns whether the table gave anything.
pub(crate) fn drop_gift(sim: &mut Sim, i: usize, table: &str) -> bool {
    let params = mob_loot_params(sim, i);
    let drops = sim.loot_table(table, &params);
    let at = sim.entities[i].pos;
    let dropped = !drops.is_empty();
    for st in drops {
        // `spawnAtLocation`: no item for an empty stack.
        if st.count > 0 {
            sim.spawn_item(at, st, 10);
        }
    }
    dropped
}

/// `stack.copyWithCount(1)`.
pub(crate) fn one_of(st: &Stack) -> Stack {
    Stack { count: 1, ..st.clone() }
}

/// `AgeableMob.ageUp(seconds, false)`.
pub(crate) fn age_up(sim: &mut Sim, i: usize, seconds: i32) {
    let age = (sim.mob(i).age + seconds * 20).min(0);
    sim.mob_set_age(i, age);
    if sim.mob(i).age == 0 {
        let forced = sim.mob(i).forced_age;
        sim.mob_set_age(i, forced);
    }
}

/// `AgeableMob.canAgeUp`.
pub(crate) fn can_age_up(sim: &Sim, i: usize) -> bool {
    let m = sim.mob(i);
    m.is_baby() && !m.age_locked
}

/// `BlockPos.closerToCenterThan(position, distance)`.
pub(crate) fn closer_to_center_than(p: Pos, at: [f64; 3], distance: f64) -> bool {
    let d = [p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < distance * distance
}

/// `HurtByTargetGoal.alertOthers` of a type whose `alertOther` is choosy: the mobs of its own
/// type within its follow range (and 10 up and down) that have no target, and that `alert`
/// accepts, target whoever hurt it.
pub(crate) fn alert_others(sim: &mut Sim, me: usize, alert: fn(&Sim, usize) -> bool) {
    let within = TargetGoal::follow_distance(sim, me);
    let p = sim.entities[me].pos;
    let unit = [p[0], p[1], p[2], p[0] + 1.0, p[1] + 1.0, p[2] + 1.0];
    let area = inflate(&unit, within, 10.0, within);
    let own = sim.living(me).info.id;
    let nearby = sim.living_in(&area, EntityFilter::Type(own));
    let hurt_by = sim.living(me).last_hurt_by_mob;
    for other in nearby {
        if other == me || sim.is_spectator(other) || sim.mob(other).target.is_some() {
            continue;
        }
        // `alertOther`.
        if alert(sim, other) {
            let t = hurt_by.and_then(|u| sim.index_of(u));
            sim.mob_set_target(other, t);
        }
    }
}

/// `TargetGoal.canContinueToUse` with the type's own `getFollowDistance` and its own count of
/// unseen ticks (`unseenMemoryTicks` 60).
pub(crate) fn target_can_continue(
    sim: &mut Sim,
    me: usize,
    target_mob: Option<u64>,
    follow: f64,
    must_see: bool,
    unseen_ticks: &mut i32,
) -> bool {
    let target = sim.mob_target(me).or_else(|| target_mob.and_then(|u| sim.index_of(u)));
    let Some(t) = target else { return false };
    if !sim.can_attack(me, t) {
        return false;
    }
    if sim.dist_sqr_between(me, t) > follow * follow {
        return false;
    }
    if must_see {
        if sim.mob_has_line_of_sight(me, t) {
            *unseen_ticks = 0;
        } else {
            *unseen_ticks += 1;
            if *unseen_ticks > reduced_tick_delay(60) {
                return false;
            }
        }
    }
    sim.mob_set_target(me, Some(t));
    true
}
