//! Trades: `MerchantOffer`, `VillagerTrade.getOffer`, `TradeSet` and
//! `AbstractVillager.addOffersFromTradeSet`. The trades and trade sets themselves are in
//! `trade_data.rs`, generated from the game's bootstrap code.
//!
//! A trade set's draws come from its random sequence (`trade_set/<profession>/level_<n>`), as
//! the game's `LootContext` takes them. Trades whose result an item function changes
//! (enchantments, dyes, maps, stew effects, tipped arrows) give the unchanged result, with a
//! note: the functions' own draws from the same sequence are not copied, so the draws after them
//! differ from the game's.

use super::profession::VillagerType;
use crate::Sim;
use crate::world::Stack;
use rdk_core::Pos;

/// A `VillagerTrade` as the bootstrap registers it.
#[derive(Clone, Copy, Debug)]
pub struct TradeDef {
    pub key: &'static str,
    /// `wants`: item and count.
    pub wants: (&'static str, i32),
    /// `additionalWants`.
    pub additional_wants: Option<(&'static str, i32)>,
    /// `gives`: item and count.
    pub gives: (&'static str, i32),
    pub max_uses: i32,
    pub xp: i32,
    /// `reputationDiscount`, the offer's price multiplier.
    pub price_multiplier: f32,
    /// `merchantPredicate`'s `villagerTypeRestriction`: the villager types it is offered to
    /// (empty for any).
    pub villager_types: &'static [&'static str],
    /// The item functions and the like the simulator does not copy, if any.
    pub unported: Option<&'static str>,
}

/// A `TradeSet`: its trades (the tag's, in order) and how many it offers (`amount`, always
/// exact); none allows duplicates.
#[derive(Clone, Copy, Debug)]
pub struct TradeSetDef {
    pub key: &'static str,
    pub trades: &'static [&'static str],
    pub amount: i32,
}

/// The trade registered as `key` (`minecraft:farmer/1/wheat_emerald`).
pub fn trade(key: &str) -> Option<&'static TradeDef> {
    super::trade_data::TRADES.iter().find(|t| t.key == key)
}

/// The trade set registered as `key` (`minecraft:farmer/level_1`).
pub fn trade_set(key: &str) -> Option<&'static TradeSetDef> {
    super::trade_data::TRADE_SETS.iter().find(|t| t.key == key)
}

/// `MerchantOffer`.
#[derive(Clone, Debug, PartialEq)]
pub struct MerchantOffer {
    /// `baseCostA`: item and count.
    pub cost_a: (String, i32),
    pub cost_b: Option<(String, i32)>,
    pub result: (String, i32),
    pub uses: i32,
    pub max_uses: i32,
    pub reward_exp: bool,
    pub special_price_diff: i32,
    pub demand: i32,
    pub price_multiplier: f32,
    pub xp: i32,
    /// The trade it came from.
    pub trade: &'static str,
}

impl MerchantOffer {
    /// `getModifiedCostCount(baseCostA)`, given the item's stack size.
    pub fn modified_cost_count(&self, max_stack: i32) -> i32 {
        let base = self.cost_a.1;
        let demand_diff = 0.max((base as f32 * self.demand as f32 * self.price_multiplier).floor() as i32);
        (base + demand_diff + self.special_price_diff).clamp(1, max_stack)
    }

    /// `updateDemand`.
    pub fn update_demand(&mut self) {
        self.demand = self.demand + self.uses - (self.max_uses - self.uses);
    }

    /// `resetUses`.
    pub fn reset_uses(&mut self) {
        self.uses = 0;
    }

    /// `increaseUses`.
    pub fn increase_uses(&mut self) {
        self.uses += 1;
    }

    /// `isOutOfStock`.
    pub fn is_out_of_stock(&self) -> bool {
        self.uses >= self.max_uses
    }

    /// `needsRestock`.
    pub fn needs_restock(&self) -> bool {
        self.uses > 0
    }
}

impl Sim {
    fn item_max_stack(&self, id: &str) -> i32 {
        self.p.data.item(id).map_or(64, |i| i.max_stack as i32)
    }

    /// `VillagerTrade.getOffer(lootContext)` for a villager of type `kind`.
    fn trade_offer(&mut self, t: &'static TradeDef, kind: VillagerType, at: Pos) -> Option<MerchantOffer> {
        if !t.villager_types.is_empty() && !t.villager_types.contains(&kind.name()) {
            return None;
        }
        if let Some(what) = t.unported {
            self.note(at, format!("the trade {} uses {what}, which the simulator does not copy", t.key));
        }
        // `TradeCost.toItemCost(lootContext, additionalCost)`.
        let count = t.wants.1.clamp(0, self.item_max_stack(t.wants.0));
        if count < 1 {
            return None;
        }
        let b = t.additional_wants.map(|(id, n)| (id.to_string(), n.clamp(0, self.item_max_stack(id))));
        if b.as_ref().is_some_and(|b| b.1 < 1) {
            return None;
        }
        Some(MerchantOffer {
            cost_a: (t.wants.0.to_string(), count),
            cost_b: b,
            result: (t.gives.0.to_string(), t.gives.1),
            uses: 0,
            max_uses: t.max_uses.max(1),
            reward_exp: true,
            special_price_diff: 0,
            demand: 0,
            price_multiplier: t.price_multiplier.max(0.0),
            xp: t.xp.max(0),
            trade: t.key,
        })
    }

    /// `AbstractVillager.addOffersFromTradeSet` with `addOffersFromItemListingsWithoutDuplicates`:
    /// draws trades from the set without putting them back until it has its amount.
    pub fn add_offers_from_trade_set(&mut self, offers: &mut Vec<MerchantOffer>, set: &str, kind: VillagerType, at: Pos) {
        let Some(def) = trade_set(set) else {
            // `LOGGER.debug("Missing expected trade set {}")`.
            return;
        };
        let sequence = format!("minecraft:trade_set/{}", set.trim_start_matches("minecraft:"));
        let mut leftover: Vec<&'static str> = def.trades.to_vec();
        let mut found = 0;
        while found < def.amount && !leftover.is_empty() {
            // RANDOM: `lootContext.getRandom().nextInt(leftoverOffers.size())`, the trade set's
            // random sequence.
            let k = self.loot_random(&sequence).next_int(leftover.len() as i32) as usize;
            let key = leftover.remove(k);
            let Some(t) = trade(key) else { continue };
            if let Some(o) = self.trade_offer(t, kind, at) {
                offers.push(o);
                found += 1;
            }
        }
    }

    /// A stack of `count` of `id`.
    pub(crate) fn villager_stack(&self, id: &str, count: i32) -> Stack {
        Stack { item: id.to_string(), count: count.max(0) as u32, max: self.item_max_stack(id) as u32, components: None }
    }
}
