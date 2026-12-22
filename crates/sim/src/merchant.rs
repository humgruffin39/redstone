//! Trading with a player: `MerchantMenu`, `MerchantContainer` and `MerchantResultSlot`, and what
//! `Villager` and `WanderingTrader` do when used, when a trade is made and when it ends.

use crate::Sim;
use crate::living::Slot;
use crate::menu::{Kind, Menu};
use crate::mob::inventory::same_item_same_components;
use crate::mob::kinds::TraderExt;
use crate::mob::kinds::villager::{ItemCost, MerchantOffer, VillagerExt};
use crate::world::Stack;
use rdk_core::nbt::{Nbt, from_snbt};

/// `ItemCost.test`: the item, with each component the cost names.
fn cost_takes(cost: &ItemCost, st: &Stack) -> bool {
    if cost.item != st.item {
        return false;
    }
    match cost.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m.iter().all(|(k, v)| crate::loot::component(st, k).as_ref() == Some(v)),
        _ => true,
    }
}

impl Sim {
    /// `MerchantOffer.satisfiedBy`.
    fn offer_satisfied(&self, o: &MerchantOffer, a: Option<&Stack>, b: Option<&Stack>) -> bool {
        let Some(a) = a.filter(|a| cost_takes(&o.cost_a, a)) else { return false };
        a.count as i32 >= o.modified_cost_count(self.held(&o.cost_a.item).max as i32)
            && match &o.cost_b {
                None => b.is_none(),
                Some(cost) => b.is_some_and(|b| cost_takes(cost, b) && b.count as i32 >= cost.count),
            }
    }

    /// `getOffers` of the merchant `i`.
    fn merchant_offers(&mut self, i: usize) -> Vec<MerchantOffer> {
        if self.mob_ext::<VillagerExt>(i).is_some() {
            self.villager_offers(i)
        } else {
            self.trader_offers(self.entities[i].uid)
        }
    }

    /// `MerchantOffers.getRecipeFor`. A hint of the first offer looks through them all.
    fn offer_for(&self, offers: &[MerchantOffer], a: Option<&Stack>, b: Option<&Stack>, hint: i32) -> Option<usize> {
        match usize::try_from(hint).ok().filter(|&h| h > 0 && h < offers.len()) {
            Some(h) => self.offer_satisfied(&offers[h], a, b).then_some(h),
            None => offers.iter().position(|o| self.offer_satisfied(o, a, b)),
        }
    }

    /// `MerchantContainer.updateSellItem`.
    pub(crate) fn merchant_update(&mut self, i: usize) {
        let Some((v, hint)) = self.menu(i).and_then(|m| Some((self.index_of(m.entity?)?, m.bench.hint))) else {
            return;
        };
        let (first, second) = (self.menu_item(i, 0), self.menu_item(i, 1));
        let (a, b) = if first.is_none() { (second, None) } else { (first, second) };
        let mut active = None;
        let mut result = None;
        if a.is_some() {
            let offers = self.merchant_offers(v);
            let (a, b) = (a.as_ref(), b.as_ref());
            let in_stock = |n: &usize| !offers[*n].is_out_of_stock();
            active = self.offer_for(&offers, a, b, hint);
            let mut sells = active.filter(in_stock);
            if sells.is_none() {
                sells = self.offer_for(&offers, b, a, hint).filter(in_stock);
                active = sells.or(active);
            }
            result = sells.map(|n| offers[n].result.clone());
        }
        if let Some(m) = self.menu_mut(i) {
            m.bench.offer = active;
        }
        let sells = result.is_some();
        self.set_menu_result(i, result);
        if a.is_some() {
            self.merchant_trade_updated(v, sells);
        }
    }

    /// `AbstractVillager.notifyTradeUpdated`: yes or no, a second after it last spoke at least.
    fn merchant_trade_updated(&mut self, v: usize, _sells: bool) {
        // `getAmbientSoundInterval` is 80 ticks.
        if self.mob(v).ambient_sound_time > -80 + 20 {
            self.mob_mut(v).ambient_sound_time = -80;
            // RANDOM: `makeSound`: the voice's pitch, from the merchant's generator.
            self.voice_pitch(v);
        }
    }

    /// `MerchantResultSlot.mayPickup`.
    pub(crate) fn merchant_may_take(&self, i: usize) -> bool {
        let Some(m) = self.menu(i) else { return false };
        let Some(v) = m.entity.and_then(|v| self.index_of(v)) else { return false };
        let offers = match self.mob_ext::<VillagerExt>(v) {
            Some(e) => e.offers.as_ref(),
            None => self.mob_ext::<TraderExt>(v).and_then(|t| t.offers.as_ref()),
        };
        let Some(offer) = m.bench.offer.and_then(|n| offers?.get(n)) else { return false };
        let (a, b) = (self.menu_item(i, 0), self.menu_item(i, 1));
        self.offer_satisfied(offer, a.as_ref(), b.as_ref()) || self.offer_satisfied(offer, b.as_ref(), a.as_ref())
    }

    /// `MerchantResultSlot.onTake`: the price is paid and the merchant told (`notifyTrade`).
    pub(crate) fn merchant_taken(&mut self, i: usize) {
        let Some((v, n)) = self.menu(i).and_then(|m| Some((self.index_of(m.entity?)?, m.bench.offer?))) else { return };
        let Some(offer) = self.merchant_offers(v).get(n).cloned() else { return };
        let (a, b) = (self.menu_item(i, 0), self.menu_item(i, 1));
        let first = if self.offer_satisfied(&offer, a.as_ref(), b.as_ref()) {
            0
        } else if self.offer_satisfied(&offer, b.as_ref(), a.as_ref()) {
            1
        } else {
            return;
        };
        let price = offer.modified_cost_count(self.held(&offer.cost_a.item).max as i32) as u32;
        let second = offer.cost_b.as_ref().map_or(0, |c| c.count as u32);
        let left = |st: Option<Stack>, k: usize| {
            let paid = if k == first { price } else { second };
            st.map(|s| Stack { count: s.count.saturating_sub(paid), ..s })
        };
        let left = [left(a, 0), left(b, 1)];
        if let Some(e) = self.mob_ext_mut::<VillagerExt>(v) {
            e.last_traded_player = e.trading_player;
            if let Some(o) = e.offers.as_mut().and_then(|o| o.get_mut(n)) {
                o.increase_uses();
            }
        } else if let Some(o) = self.mob_ext_mut::<TraderExt>(v).and_then(|t| t.offers.as_mut()?.get_mut(n)) {
            o.increase_uses();
        }
        self.mob_mut(v).ambient_sound_time = -80;
        if self.mob_ext::<VillagerExt>(v).is_some() {
            self.villager_reward_trade_xp(v, &offer);
        } else if offer.reward_exp {
            // RANDOM: `3 + this.random.nextInt(4)` experience, from the trader's generator.
            let experience = 3 + self.entities[v].random.next_int(4);
            let [x, y, z] = self.entities[v].pos;
            self.new_orb([x, y + 0.5, z], [x, y + 0.5, z], experience);
        }
        let [a, b] = left;
        self.slot_put(i, 0, a);
        self.slot_put(i, 1, b);
        self.merchant_update(i);
    }

    /// Player `player` chooses offer `offer` of the merchant it trades with: what was paid goes
    /// back and the offer's price comes out of the inventory. Mirrors
    /// `ServerGamePacketListenerImpl.handleSelectTrade`.
    pub fn player_select_trade(&mut self, player: u64, offer: i32) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        let Some(v) = self.menu(i).filter(|m| m.kind == Kind::Merchant).and_then(|m| m.entity) else { return false };
        if !self.menu_still_valid(i) {
            return false;
        }
        if let Some(m) = self.menu_mut(i) {
            m.bench.hint = offer;
        }
        self.merchant_update(i);
        let Some(v) = self.index_of(v) else { return false };
        // `MerchantMenu.tryMoveItems`.
        let offers = self.merchant_offers(v);
        let Some(offer) = usize::try_from(offer).ok().and_then(|n| offers.get(n)) else { return true };
        for n in 0..2 {
            if self.menu_item(i, n).is_some() {
                if !self.move_item_stack_to(i, n, 3, 39, true) {
                    return true;
                }
                self.merchant_update(i);
            }
        }
        if self.menu_item(i, 0).is_none() && self.menu_item(i, 1).is_none() {
            self.merchant_pay(i, 0, &offer.cost_a);
            if let Some(cost) = &offer.cost_b {
                self.merchant_pay(i, 1, cost);
            }
        }
        true
    }

    /// `moveFromInventoryToPaymentSlot`.
    fn merchant_pay(&mut self, i: usize, slot: usize, cost: &ItemCost) {
        for n in 3..39 {
            let Some(st) = self.menu_item(i, n).filter(|st| cost_takes(cost, st)) else { continue };
            let paid = self.menu_item(i, slot);
            if paid.as_ref().is_some_and(|p| !same_item_same_components(&st, p)) {
                continue;
            }
            let there = paid.map_or(0, |p| p.count);
            let moved = st.max.saturating_sub(there).min(st.count);
            self.slot_put(i, n, Some(Stack { count: st.count - moved, ..st.clone() }));
            self.slot_put(i, slot, Some(Stack { count: there + moved, ..st.clone() }));
            self.merchant_update(i);
            if there + moved >= st.max {
                break;
            }
        }
    }

    /// `Merchant.getTradingPlayer() == player`, for the merchant whose menu player `i` has open.
    pub(crate) fn merchant_trades_with(&self, i: usize) -> bool {
        let merchant = self.menu(i).and_then(|m| self.index_of(m.entity?));
        merchant.is_some_and(|v| self.mob_kind(v).trading_player(self, v) == Some(self.entities[i].uid))
    }

    /// The `setTradingPlayer(null)` of `MerchantMenu.removed`.
    pub(crate) fn merchant_closed(&mut self, menu: &Menu) {
        if let Some(v) = menu.entity.and_then(|v| self.index_of(v)) {
            let kind = self.mob_kind(v);
            kind.clear_trading_player(self, v);
        }
    }

    /// `Merchant.openTradingScreen`, once the merchant has its trading player.
    pub(crate) fn merchant_open(&mut self, v: usize, player: usize) {
        let (merchant, uid) = (self.entities[v].uid, self.entities[player].uid);
        self.player_close_container(uid);
        if let Some(p) = self.player_by_id_mut(uid) {
            p.container_menu = Some(Menu::of_entity(Kind::Merchant, merchant));
        }
    }

    /// `Villager.mobInteract`.
    pub(crate) fn villager_mob_interact(&mut self, v: usize, player: usize, hand: Slot) -> bool {
        let egg = self.living(player).item(hand).is_some_and(|s| s.item == "minecraft:villager_spawn_egg");
        let trading = self.mob_ext::<VillagerExt>(v).is_none_or(|e| e.trading_player.is_some());
        if egg || trading || self.is_sleeping(v) {
            return self.animal_mob_interact(v, player, hand);
        }
        if self.living(v).is_baby() {
            self.villager_set_unhappy(v);
            return true;
        }
        if self.villager_offers(v).is_empty() {
            if hand == Slot::MainHand {
                self.villager_set_unhappy(v);
            }
            return true;
        }
        // `startTrading`.
        let uid = self.entities[player].uid;
        self.villager_special_prices(v, player);
        self.villager_ext_mut(v).trading_player = Some(uid);
        self.merchant_open(v, player);
        true
    }

    /// `setUnhappy`: it shakes its head for two seconds.
    fn villager_set_unhappy(&mut self, v: usize) {
        self.villager_ext_mut(v).unhappy_counter = 40;
        // RANDOM: `makeSound`: the voice's pitch, from the villager's generator.
        self.voice_pitch(v);
    }

    /// `updateSpecialPrices`: what the player's reputation and `HERO_OF_THE_VILLAGE` take off.
    fn villager_special_prices(&mut self, v: usize, player: usize) {
        let uid = self.entities[player].uid;
        let reputation = self.villager_reputation(v, uid);
        let hero = self.living(player).effect("minecraft:hero_of_the_village").map(|e| e.amplifier);
        let hero = hero.map(|a| f64::from(0.3f32 + 0.0625f32 * a as f32));
        self.villager_offers(v);
        for o in self.villager_ext_mut(v).offers.iter_mut().flatten() {
            o.special_price_diff = -((reputation as f32 * o.price_multiplier).floor() as i32);
            if let Some(hero) = hero {
                o.special_price_diff -= ((hero * f64::from(o.cost_a.count)).floor() as i32).max(1);
            }
        }
    }

    /// Reckons the prices again for the player trading with villager `v`, if there is one and it is
    /// `by` or that is none.
    pub(crate) fn villager_prices_changed(&mut self, v: usize, by: Option<u64>) {
        let Some(uid) = self.mob_ext::<VillagerExt>(v).and_then(|e| e.trading_player) else { return };
        let Some(player) = self.index_of(uid).filter(|_| by.is_none_or(|by| by == uid)) else { return };
        self.villager_special_prices(v, player);
        let merchant = self.entities[v].uid;
        if self.menu(player).is_some_and(|m| m.kind == Kind::Merchant && m.entity == Some(merchant)) {
            self.merchant_update(player);
        }
    }

    /// `Villager.setTradingPlayer(null)`: the special prices end with the trade.
    pub(crate) fn villager_stop_trading(&mut self, v: usize) {
        let Some(e) = self.mob_ext_mut::<VillagerExt>(v) else { return };
        if e.trading_player.take().is_some() {
            for o in e.offers.iter_mut().flatten() {
                o.special_price_diff = 0;
            }
        }
    }
}
