use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, EffectInstance, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FloatGoal, LookAtPlayerGoal, MoveTowardsRestrictionGoal, PanicGoal, RandomStrollGoal,
    TradeWithPlayerGoal, UseItemGoal, bright_outside,
};
use crate::mob::{EntityFilter, MobExt, MobKind, SpawnReason};
use crate::path::{PathType, closer_to_center_than};
use rdk_core::Pos;
use std::any::Any;

#[derive(Debug)]
pub struct WanderingTrader;

#[derive(Clone, Debug, Default)]
pub struct TraderExt {
    pub trading_player: Option<u64>,
    /// 0 never despawns.
    pub despawn_delay: i32,
    pub wander_target: Option<Pos>,
    /// `None` until first asked for.
    pub offers: Option<Vec<crate::mob::kinds::villager::MerchantOffer>>,
    /// Only saved data fills it, as a trader picks nothing up.
    pub inventory: crate::mob::container::SimpleContainer,
}

impl MobExt for TraderExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    pub fn trader_by_id(&self, uid: u64) -> Option<&TraderExt> {
        self.mob_ext::<TraderExt>(self.index_of(uid)?)
    }

    pub fn trader_set_despawn_delay(&mut self, uid: u64, ticks: i32) {
        let Some(i) = self.index_of(uid) else { return };
        if let Some(t) = self.mob_ext_mut::<TraderExt>(i) {
            t.despawn_delay = ticks;
        }
    }

    pub fn trader_set_wander_target(&mut self, uid: u64, at: Option<Pos>) {
        let Some(i) = self.index_of(uid) else { return };
        if let Some(t) = self.mob_ext_mut::<TraderExt>(i) {
            t.wander_target = at;
        }
    }

    pub fn trader_offers(&mut self, uid: u64) -> Vec<crate::mob::kinds::villager::MerchantOffer> {
        let Some(i) = self.index_of(uid) else { return Vec::new() };
        let Some(t) = self.mob_ext::<TraderExt>(i) else { return Vec::new() };
        if t.offers.is_none() {
            self.trader_update_trades(i);
        }
        self.mob_ext::<TraderExt>(i).and_then(|t| t.offers.clone()).unwrap_or_default()
    }

    fn trader_update_trades(&mut self, i: usize) {
        let mut offers = Vec::new();
        for set in ["minecraft:wandering_trader/buying", "minecraft:wandering_trader/uncommon", "minecraft:wandering_trader/common"] {
            self.add_offers_from_trade_set(&mut offers, set, i);
        }
        if let Some(t) = self.mob_ext_mut::<TraderExt>(i) {
            t.offers = Some(offers);
        }
    }

    pub fn trader_interact(&mut self, uid: u64, player: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !self.is_alive(i) || self.living(i).is_baby() {
            return false;
        }
        if self.mob_ext::<TraderExt>(i).is_none_or(|t| t.trading_player.is_some()) {
            return false;
        }
        if self.trader_offers(uid).is_empty() {
            return false;
        }
        if let Some(t) = self.mob_ext_mut::<TraderExt>(i) {
            t.trading_player = Some(player);
        }
        if let Some(p) = self.index_of(player) {
            self.merchant_open(i, p);
        }
        true
    }

    pub fn trader_stop_trading(&mut self, uid: u64) {
        let Some(i) = self.index_of(uid) else { return };
        if let Some(t) = self.mob_ext_mut::<TraderExt>(i) {
            t.trading_player = None;
        }
    }
}

#[derive(Clone, Debug)]
pub struct WanderToPositionGoal {
    pub stop_distance: f64,
    pub speed_modifier: f64,
}

impl WanderToPositionGoal {
    fn target(sim: &Sim, me: usize) -> Option<Pos> {
        sim.mob_ext::<TraderExt>(me).and_then(|t| t.wander_target)
    }
}

impl Goal for WanderToPositionGoal {
    goal_basics!("WanderToPositionGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let pos = sim.entities[me].pos;
        WanderToPositionGoal::target(sim, me).is_some_and(|p| !closer_to_center_than(p, pos, self.stop_distance))
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = sim.mob_ext_mut::<TraderExt>(me) {
            t.wander_target = None;
        }
        sim.mob_nav_stop(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(w) = WanderToPositionGoal::target(sim, me) else { return };
        if !sim.mob_nav_done(me) {
            return;
        }
        let pos = sim.entities[me].pos;
        if !closer_to_center_than(w, pos, 10.0) {
            let d = [w.x as f64 - pos[0], w.y as f64 - pos[1], w.z as f64 - pos[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
            let at = [n[0] * 10.0 + pos[0], n[1] * 10.0 + pos[1], n[2] * 10.0 + pos[2]];
            sim.mob_move_to(me, at, self.speed_modifier);
        } else {
            sim.mob_move_to(me, [w.x as f64, w.y as f64, w.z as f64], self.speed_modifier);
        }
    }
}

fn invisible(sim: &Sim, i: usize) -> bool {
    sim.living(i).has_effect("minecraft:invisibility")
}

impl MobKind for WanderingTrader {
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let mut invisibility = sim.stack_of("minecraft:potion");
        invisibility.components = Some("{\"minecraft:potion_contents\":{potion:\"minecraft:invisibility\"}}".to_string());
        let milk = sim.stack_of("minecraft:milk_bucket");
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(
            0,
            UseItemGoal::new(invisibility, true, |sim, e| {
                !sim.dimension_type().has_fixed_time && !bright_outside(sim) && !invisible(sim, e)
            }),
        );
        m.goals.add(0, UseItemGoal::new(milk, true, |sim, e| bright_outside(sim) && invisible(sim, e)));
        m.goals.add(1, TradeWithPlayerGoal::new());
        let avoid = |c: EntityFilter, d: f32| AvoidEntityGoal::new(c, d, 0.5, 0.5);
        m.goals.add(1, avoid(EntityFilter::Class("Zombie"), 8.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:evoker"), 12.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:vindicator"), 8.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:vex"), 8.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:pillager"), 15.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:illusioner"), 12.0));
        m.goals.add(1, avoid(EntityFilter::Type("minecraft:zoglin"), 10.0));
        m.goals.add(1, PanicGoal::new(0.5));
        m.goals.add(1, LookAtPlayerGoal::trading_player());
        m.goals.add(2, WanderToPositionGoal { stop_distance: 2.0, speed_modifier: 0.35 });
        m.goals.add(4, MoveTowardsRestrictionGoal::new(0.35));
        m.goals.add(8, RandomStrollGoal::water_avoiding(0.35));
        m.goals.add(9, LookAtPlayerGoal::interact_with(EntityFilter::Player, 3.0, 1.0));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::FireInNeighbor, 16.0);
        m.set_malus(PathType::Fire, -1.0);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(TraderExt::default()))
    }

    /// `AgeableMobGroupData(false)` makes no baby, so nothing is drawn before `Mob.finalizeSpawn`.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.default_group(None);
        sim.mob_finalize_spawn(i, reason);
    }

    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let Some(t) = sim.mob_ext_mut::<TraderExt>(i) else { return };
        if t.despawn_delay > 0 && t.trading_player.is_none() {
            t.despawn_delay -= 1;
            if t.despawn_delay == 0 {
                sim.entities[i].alive = false;
            }
        }
    }

    /// A click is used even when the trader has nothing to offer.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let egg = sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:villager_spawn_egg");
        if egg || sim.living(i).is_baby() || self.trading_player(sim, i).is_some() {
            return sim.animal_mob_interact(i, player, hand);
        }
        let (trader, player) = (sim.entities[i].uid, sim.entities[player].uid);
        sim.trader_interact(trader, player);
        true
    }

    fn trading_player(&self, sim: &Sim, i: usize) -> Option<u64> {
        sim.mob_ext::<TraderExt>(i).and_then(|t| t.trading_player)
    }

    fn clear_trading_player(&self, sim: &mut Sim, i: usize) {
        if let Some(t) = sim.mob_ext_mut::<TraderExt>(i) {
            t.trading_player = None;
        }
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }

    /// `AbstractVillager.die` ends the trade.
    fn on_actually_hurt(&self, sim: &mut Sim, i: usize, _src: &DamageSource, _damage: f32) {
        if sim.living(i).health <= 0.0
            && let Some(t) = sim.mob_ext_mut::<TraderExt>(i)
        {
            t.trading_player = None;
        }
    }

    fn finish_using_item(&self, sim: &mut Sim, i: usize) -> bool {
        let Some(u) = sim.living(i).using.clone() else { return false };
        if sim.living(i).item(u.hand).is_none_or(|h| h.item != u.item.item) {
            return false;
        }
        let r = &mut sim.entities[i].random;
        // `Consumable.emitParticlesAndSounds` draws the eating volume, the eating pitch (two
        // floats) and the drinking pitch, even for a drink.
        r.next_bool();
        r.next_float();
        r.next_float();
        r.next_float();
        match u.item.item.as_str() {
            "minecraft:potion" => {
                sim.living_add_effect(i, EffectInstance::new("minecraft:invisibility", 3600, 0));
            }
            "minecraft:milk_bucket" => {
                sim.living_remove_all_effects(i);
            }
            _ => {}
        }
        sim.entity_event(i, crate::vibration::GameEvent::Drink, None);
        // The game leaves an empty stack here, which `UseItemGoal.stop` clears anyway.
        sim.living_mut(i).equipment[Slot::MainHand as usize] = None;
        true
    }
}
