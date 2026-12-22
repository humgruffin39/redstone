//! `VillagerData.CODEC`, `MerchantOffers.CODEC` and `GossipContainer.CODEC`: what villagers,
//! zombie villagers and wandering traders save.

use super::{GossipContainer, GossipType, ItemCost, MerchantOffer, Profession, VillagerData, VillagerType};
use crate::Sim;
use crate::load::{Input, Map};
use crate::mob::container::SimpleContainer;
use crate::saved::flag;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};

/// `VillagerData.CODEC` to write.
pub(crate) fn villager_data_nbt(d: &VillagerData) -> Nbt {
    Nbt::Compound(Map::from([
        ("type".to_string(), Nbt::String(format!("minecraft:{}", d.kind.name()))),
        ("profession".to_string(), Nbt::String(format!("minecraft:{}", d.profession.name()))),
        ("level".to_string(), Nbt::Int(d.level)),
    ]))
}

/// `VillagerData.CODEC` to read: plains, no profession and level 1 where a field is missing.
fn villager_data(v: &Nbt) -> Option<VillagerData> {
    let Nbt::Compound(m) = v else { return None };
    let input = Input(m);
    Some(VillagerData {
        kind: input.text("type").and_then(VillagerType::parse).unwrap_or(VillagerType::Plains),
        profession: input.text("profession").and_then(Profession::parse).unwrap_or(Profession::None),
        level: input.int_or("level", 1).max(1),
    })
}

/// `ItemCost.CODEC` to write.
fn cost_nbt(c: &ItemCost) -> Nbt {
    let mut m = Map::from([
        ("id".to_string(), Nbt::String(c.item.clone())),
        ("count".to_string(), Nbt::Int(c.count)),
    ]);
    if let Some(c) = c.components.as_deref().and_then(|c| from_snbt(c).ok()) {
        m.insert("components".into(), c);
    }
    Nbt::Compound(m)
}

/// `ItemCost.CODEC` to read.
fn cost(v: &Nbt) -> Option<ItemCost> {
    let Nbt::Compound(m) = v else { return None };
    let input = Input(m);
    let id = input.text("id")?;
    Some(ItemCost {
        item: if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") },
        count: Some(input.int_or("count", 1)).filter(|n| *n > 0)?,
        components: m.get("components").map(to_snbt),
    })
}

/// `MerchantOffers.CODEC` to write: a field at its default is left out.
pub(crate) fn offers_nbt(offers: &[MerchantOffer]) -> Nbt {
    let one = |o: &MerchantOffer| {
        let mut m = Map::from([
            ("buy".to_string(), cost_nbt(&o.cost_a)),
            ("sell".to_string(), crate::held::stack_to_nbt(&o.result)),
        ]);
        m.extend(o.cost_b.as_ref().map(|b| ("buyB".to_string(), cost_nbt(b))));
        for (k, v, or) in [
            ("uses", o.uses, 0),
            ("maxUses", o.max_uses, 4),
            ("specialPrice", o.special_price_diff, 0),
            ("demand", o.demand, 0),
            ("xp", o.xp, 1),
        ] {
            if v != or {
                m.insert(k.into(), Nbt::Int(v));
            }
        }
        if !o.reward_exp {
            m.insert("rewardExp".into(), flag(false));
        }
        if o.price_multiplier != 0.0 {
            m.insert("priceMultiplier".into(), rdk_core::nbt::float(o.price_multiplier));
        }
        Nbt::Compound(m)
    };
    let mut m = Map::new();
    if !offers.is_empty() {
        m.insert("Recipes".into(), Nbt::List(offers.iter().map(one).collect()));
    }
    Nbt::Compound(m)
}

/// `SimpleContainer.storeAsItemList`: the stacks without their slots.
pub(crate) fn inventory_nbt(inventory: &SimpleContainer) -> Nbt {
    Nbt::List(inventory.items.iter().flatten().filter(|s| s.count > 0).map(crate::held::stack_to_nbt).collect())
}

impl Sim {
    /// `MerchantOffers.CODEC` to read; an offer that does not parse is dropped.
    pub(crate) fn offers_from_nbt(&self, v: &Nbt) -> Option<Vec<MerchantOffer>> {
        let Nbt::Compound(m) = v else { return None };
        let one = |v: &Nbt| {
            let Nbt::Compound(m) = v else { return None };
            let input = Input(m);
            Some(MerchantOffer {
                cost_a: cost(m.get("buy")?)?,
                cost_b: m.get("buyB").and_then(cost),
                result: self.stack_from_nbt(m.get("sell")?)?,
                uses: input.int_or("uses", 0),
                max_uses: input.int_or("maxUses", 4),
                reward_exp: input.flag_or("rewardExp", true),
                special_price_diff: input.int_or("specialPrice", 0),
                demand: input.int_or("demand", 0),
                price_multiplier: input.float_or("priceMultiplier", 0.0),
                xp: input.int_or("xp", 1),
                trade: "",
            })
        };
        Some(match m.get("Recipes") {
            Some(Nbt::List(l)) => l.iter().filter_map(one).collect(),
            _ => Vec::new(),
        })
    }

    /// `GossipContainer.CODEC` to write.
    pub(crate) fn gossips_nbt(&self, gossips: &GossipContainer) -> Nbt {
        let one = |(target, kind, value): (u64, GossipType, i32)| {
            Nbt::Compound(Map::from([
                ("Target".to_string(), self.saved_uuid(target)),
                ("Type".to_string(), Nbt::String(kind.name().into())),
                ("Value".to_string(), Nbt::Int(value)),
            ]))
        };
        Nbt::List(gossips.entries().into_iter().map(one).collect())
    }

    /// `GossipContainer.CODEC` to read: the values as they are, whatever the type's maximum.
    pub(crate) fn gossips_from_nbt(&self, v: &Nbt) -> Option<GossipContainer> {
        let Nbt::List(l) = v else { return None };
        let mut gossips = GossipContainer::default();
        for v in l {
            let Nbt::Compound(m) = v else { continue };
            let input = Input(m);
            let target = m.get("Target").and_then(|v| self.entity_by_uuid(v));
            let kind = input.text("Type").and_then(GossipType::parse);
            if let (Some(target), Some(kind), Some(value)) = (target, kind, input.int("Value").filter(|n| *n > 0)) {
                gossips.put(target, kind, value);
            }
        }
        Some(gossips)
    }

    /// `InventoryCarrier.readInventoryFromTag` into a container of `size`: the stacks are added
    /// one by one, so those of a kind join. `None` without the key, which changes nothing.
    pub(crate) fn inventory_from_nbt(&self, input: &Input, size: usize) -> Option<SimpleContainer> {
        let Nbt::List(l) = input.0.get("Inventory")? else { return None };
        let mut inventory = SimpleContainer::new(size);
        for st in l.iter().filter_map(|v| self.stack_from_nbt(v)) {
            inventory.add_item(st);
        }
        Some(inventory)
    }

    /// The `VillagerData` that `Villager` and `ZombieVillager.readAdditionalSaveData` set, which
    /// is then final; `None` when the tag settles nothing. `or` gives it for a tag that calls it
    /// final but holds none.
    pub(crate) fn villager_data_from_nbt(
        &mut self,
        input: &Input,
        or: impl FnOnce(&mut Sim) -> VillagerData,
    ) -> Option<VillagerData> {
        match input.0.get("VillagerData").and_then(villager_data) {
            Some(d) => Some(d),
            None if input.flag("VillagerDataFinalized") => Some(or(self)),
            None => None,
        }
    }
}
