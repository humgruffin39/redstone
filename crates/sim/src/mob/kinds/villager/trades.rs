//! Trades: `MerchantOffer`, `VillagerTrade.getOffer`, `TradeSet` and
//! `AbstractVillager.addOffersFromTradeSet`, read from the game's `villager_trade` and
//! `trade_set` registries as the bench mod dumps them.
//!
//! A trade set's draws come from its random sequence (`trade_set/<profession>/level_<n>`) through
//! the loot context the game builds, with the merchant as `THIS_ENTITY`: the amount, the trades
//! drawn, their conditions, the item functions on what they give (enchantments, dyes, potions,
//! stew effects, exploration maps) and their numbers, in the game's order.

use crate::Sim;
use crate::loot::LootParams;
use crate::world::Stack;
use serde_json::Value;

/// `ItemCost`: the item a trade wants, how many, and the components it must have exactly (as
/// SNBT).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemCost {
    pub item: String,
    pub count: i32,
    pub components: Option<String>,
}

/// `MerchantOffer`.
#[derive(Clone, Debug, PartialEq)]
pub struct MerchantOffer {
    /// `baseCostA`.
    pub cost_a: ItemCost,
    pub cost_b: Option<ItemCost>,
    pub result: Stack,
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
        let base = self.cost_a.count;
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

    /// `TradeCost.toItemCost(lootContext, additionalCost)`: the count drawn, plus the extra cost,
    /// within nothing and the item's stack size.
    fn trade_cost(&mut self, v: &Value, add: i32, cx: &mut crate::loot::Ctx) -> ItemCost {
        let item = v.get("id").and_then(Value::as_str).unwrap_or("minecraft:air").to_string();
        let n = v.get("count").map_or(1, |c| self.context_int(c, cx));
        let count = n.wrapping_add(add).clamp(0, self.item_max_stack(&item));
        let components = v
            .get("components")
            .filter(|c| c.as_object().is_some_and(|m| !m.is_empty()))
            .map(|c| rdk_core::nbt::to_snbt(&rdk_core::brewing::json_to_nbt(c)));
        ItemCost { item, count, components }
    }

    /// `VillagerTrade.getOffer(lootContext)`.
    fn trade_offer(&mut self, key: &str, t: &Value, cx: &mut crate::loot::Ctx) -> Option<MerchantOffer> {
        if let Some(c) = t.get("merchant_predicate")
            && !self.context_test(c, cx)
        {
            return None;
        }
        let mut result = self.stack_from_template(t.get("gives")?);
        if let Some(f) = t.get("given_item_modifier") {
            self.context_apply(f, &mut result, cx);
            if result.count == 0 || result.item == "minecraft:air" {
                return None;
            }
        }
        let mut additional = 0i32;
        if let Some(rdk_core::nbt::Nbt::Int(n)) = crate::loot::component(&result, "minecraft:additional_trade_cost") {
            crate::loot::remove_component(&mut result, "minecraft:additional_trade_cost");
            additional = additional.wrapping_add(n);
        }
        if let Some(d) = t.get("double_trade_price_enchantments") {
            let doubled = self.holder_list(Some(d), "minecraft:enchantment");
            let stored = crate::loot::component(&result, "minecraft:stored_enchantments");
            let has = |id: &String| match &stored {
                Some(rdk_core::nbt::Nbt::Compound(m)) => {
                    let levels = match m.get("levels") {
                        Some(rdk_core::nbt::Nbt::Compound(l)) => l,
                        _ => m,
                    };
                    levels.contains_key(id)
                }
                _ => false,
            };
            if doubled.iter().any(has) {
                additional = additional.wrapping_mul(2);
            }
        }
        let cost_a = self.trade_cost(t.get("wants")?, additional, cx);
        if cost_a.count < 1 {
            return None;
        }
        let cost_b = match t.get("additional_wants") {
            Some(w) => {
                let b = self.trade_cost(w, 0, cx);
                if b.count < 1 {
                    return None;
                }
                Some(b)
            }
            None => None,
        };
        let max_uses = t.get("max_uses").map_or(4, |v| self.context_int(v, cx)).max(1);
        let xp = t.get("xp").map_or(1, |v| self.context_int(v, cx)).max(0);
        let price_multiplier = t.get("reputation_discount").map_or(0.0, |v| self.context_float(v, cx)).max(0.0);
        Some(MerchantOffer {
            cost_a,
            cost_b,
            result,
            uses: 0,
            max_uses,
            reward_exp: true,
            special_price_diff: 0,
            demand: 0,
            price_multiplier,
            xp,
            trade: crate::enchant::intern(key),
        })
    }

    /// `AbstractVillager.addOffersFromTradeSet` for merchant `i`: the set's amount, then trades
    /// drawn from it (`addOffersFromItemListings`, or `...WithoutDuplicates`, which takes each
    /// drawn trade out) until it has that many or runs out.
    pub fn add_offers_from_trade_set(&mut self, offers: &mut Vec<MerchantOffer>, set: &str, i: usize) {
        let p = self.p.clone();
        let Some(def) = p.data.trade_sets.get(set) else {
            // `LOGGER.debug("Missing expected trade set {}")`.
            return;
        };
        let pos = self.entities[i].pos;
        let at = self.entities[i].block_pos();
        let params = LootParams { entity: true, this: Some(i), at: Some(pos), additional_cost: true, ..LootParams::origin(at) };
        let sequence = def.get("random_sequence").and_then(Value::as_str);
        let mut cx = Sim::loot_context(&params, sequence);
        let amount = def.get("amount").map_or(0, |v| self.context_int(v, &mut cx));
        let mut potential = self.holder_list(def.get("trades"), "minecraft:villager_trade");
        let duplicates = def.get("allow_duplicates").and_then(Value::as_bool).unwrap_or(false);
        let mut found = 0;
        while found < amount && !potential.is_empty() {
            // RANDOM: `lootContext.getRandom().nextInt(size)`.
            let k = self.context_next_int(&mut cx, potential.len() as i32) as usize;
            let key = if duplicates { potential[k].clone() } else { potential.remove(k) };
            let offer = match p.data.villager_trades.get(&key) {
                Some(t) => self.trade_offer(&key, t, &mut cx),
                None => {
                    cx.unknown.push(format!("the trade {key}, which the game data does not have"));
                    None
                }
            };
            match offer {
                Some(o) => {
                    offers.push(o);
                    found += 1;
                }
                None if duplicates => {
                    potential.remove(k);
                }
                None => {}
            }
        }
        let what = format!("what the trade set {} offers", set.trim_start_matches("minecraft:"));
        self.loot_context_done(cx, at, &what);
    }

    /// A stack of `count` of `id`.
    pub(crate) fn villager_stack(&self, id: &str, count: i32) -> Stack {
        Stack { item: id.to_string(), count: count.max(0) as u32, max: self.item_max_stack(id) as u32, components: None }
    }
}
