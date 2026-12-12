//! `MushroomCow` (and what it takes from `AbstractCow`): a cow that likes mycelium, swaps red
//! and brown when lightning strikes it, gives (suspicious) stew for a bowl, and turns into a
//! cow when sheared, dropping its mushrooms.

use super::farm_util::{mob_loot_params, one_of};
use super::cow::cow_mob_interact;
use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal, RandomStrollGoal,
    TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, to_snbt};
use std::any::Any;

/// `minecraft:mooshroom`.
#[derive(Debug)]
pub struct Mooshroom;

/// What a `MushroomCow` keeps: its variant (`red` or `brown`), `stewEffects` (each effect and
/// its duration in ticks) and `lastLightningBoltUUID`, by entity id.
#[derive(Clone, Debug)]
pub struct MooshroomExt {
    pub brown: bool,
    pub stew_effects: Option<Vec<(&'static str, i32)>>,
    pub last_lightning_bolt: Option<u64>,
}

impl MobExt for MooshroomExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &MooshroomExt {
    sim.mob_ext::<MooshroomExt>(i).expect("a mooshroom")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut MooshroomExt {
    sim.mob_ext_mut::<MooshroomExt>(i).expect("a mooshroom")
}

/// `i -> i.is(ItemTags.COW_FOOD)`.
fn cow_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:cow_food")
}

/// `SuspiciousEffectHolder.tryGet(item).getSuspiciousEffects()`: the flowers' effects
/// (`FlowerBlock`, `WitherRoseBlock`, `EyeblossomBlock`), each `Mth.floor(seconds * 20.0F)`
/// ticks long, from `Blocks`.
fn suspicious_effects(item: &str) -> Option<(&'static str, i32)> {
    Some(match item.trim_start_matches("minecraft:") {
        "dandelion" | "golden_dandelion" | "blue_orchid" => ("minecraft:saturation", 7),
        "torchflower" | "poppy" => ("minecraft:night_vision", 100),
        "allium" => ("minecraft:fire_resistance", 60),
        "azure_bluet" | "open_eyeblossom" => ("minecraft:blindness", 220),
        "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" => ("minecraft:weakness", 140),
        "oxeye_daisy" => ("minecraft:regeneration", 140),
        "cornflower" => ("minecraft:jump_boost", 100),
        "wither_rose" => ("minecraft:wither", 140),
        "lily_of_the_valley" => ("minecraft:poison", 220),
        "closed_eyeblossom" => ("minecraft:nausea", 140),
        _ => return None,
    })
}

impl MobKind for Mooshroom {
    /// `AbstractCow.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, float);
        g.add(1, PanicGoal::new(2.0));
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.25, cow_food, false));
        g.add(4, FollowParentGoal::new(1.25));
        g.add(5, RandomStrollGoal::water_avoiding(1.0));
        g.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(7, RandomLookAroundGoal::new());
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(MooshroomExt { brown: false, stew_effects: None, last_lightning_bolt: None }))
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        cow_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.7, 0.69))
    }

    /// `MushroomCow.getWalkTargetValue`: mycelium is worth 10, elsewhere the light decides.
    fn walk_target_value(&self, sim: &Sim, _i: usize, pos: Pos) -> f32 {
        if sim.id_is(sim.get(pos.below()), "minecraft:mycelium") { 10.0 } else { sim.pathfinding_cost_from_light(pos) }
    }

    /// `MushroomCow.thunderHit`: each bolt swaps red and brown once (its sound has a fixed pitch).
    fn thunder_hit(&self, sim: &mut Sim, i: usize, bolt: u64) -> bool {
        let e = ext_mut(sim, i);
        if e.last_lightning_bolt != Some(bolt) {
            e.brown = !e.brown;
            e.last_lightning_bolt = Some(bolt);
        }
        true
    }

    /// `get(DataComponents.MOOSHROOM_VARIANT)`.
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        let v = if ext(sim, i).brown { "brown" } else { "red" };
        Some(serde_json::json!({ "minecraft:components": { "minecraft:mooshroom/variant": v } }))
    }

    /// `MushroomCow.getBreedOffspring`: a new mooshroom whose variant is drawn
    /// (`getOffspringVariant`).
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:mooshroom", at, &opts)?;
        let c = sim.index_of(uid)?;
        let (mine, mate) = (ext(sim, i).brown, ext(sim, partner).brown);
        let r = &mut sim.entities[i].random;
        // RANDOM: `variant == mateVariant && this.random.nextInt(1024) == 0`, then otherwise
        // `this.random.nextBoolean() ? variant : mateVariant`.
        let baby = if mine == mate && r.next_int(1024) == 0 {
            !mine
        } else if r.next_bool() {
            mine
        } else {
            mate
        };
        ext_mut(sim, c).brown = baby;
        Some(c)
    }

    /// `MushroomCow.mobInteract`: a bowl on an adult takes its stew; shears on an adult shear it
    /// (the shears wearing down is not simulated); a brown adult eats a flower it has no effects
    /// from yet (and only puffs smoke when it has); otherwise `AbstractCow`'s.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        let item = held.as_ref().map_or("", |s| s.item.as_str());
        let adult = !sim.living(i).is_baby();
        let uid = sim.entities[i].uid;
        if item == "minecraft:bowl" && adult {
            if let Some(stew) = sim.milk_mooshroom(uid) {
                sim.player_fill_held(player, hand, stew);
            }
            return true;
        }
        if item == "minecraft:shears" && adult {
            let p = sim.entities[player].uid;
            sim.shear_mob(uid, Some(p), held.as_ref());
            return true;
        }
        if ext(sim, i).brown
            && adult
            && let Some(effect) = suspicious_effects(item)
        {
            if ext(sim, i).stew_effects.is_none() {
                // `itemStack.consume(1, player)`; the eating sound has a fixed pitch.
                sim.use_player_item(player, hand);
                ext_mut(sim, i).stew_effects = Some(vec![effect]);
            }
            return true;
        }
        cow_mob_interact(sim, i, player, hand)
    }

    /// `MushroomCow.shear` (`readyForShearing`: not a baby): it becomes a cow
    /// (`convertTo(COW, single(this, false, false))`), and in the callback its `shearing/mooshroom`
    /// mushrooms drop one by one, a block up, with no pickup delay; the cow joins the level after
    /// them.
    fn shear(&self, sim: &mut Sim, i: usize, _tool: Option<&Stack>) -> bool {
        if sim.living(i).is_baby() {
            return false;
        }
        let Some(j) = sim.mob_convert_to(i, "minecraft:cow", false, false) else { return false };
        let cow = sim.entities[j].uid;
        let params = mob_loot_params(sim, i);
        let drops = sim.loot_table("minecraft:shearing/mooshroom", &params);
        let (p, height) = (sim.entities[i].pos, sim.entities[i].size().1 as f64);
        for drop in drops {
            for _ in 0..drop.count {
                // `new ItemEntity(level, getX(), getY(1.0), getZ(), drop.copyWithCount(1))`.
                sim.spawn_item([p[0], p[1] + height, p[2]], one_of(&drop), 0);
            }
        }
        let me = sim.entities[i].uid;
        sim.mob_finish_conversion(me, cow);
        true
    }
}

impl Sim {
    /// A mooshroom's variant (`red` or `brown`) and whether it holds stew effects.
    pub fn mooshroom_state(&self, uid: u64) -> Option<(&'static str, bool)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<MooshroomExt>(i)?;
        Some((if e.brown { "brown" } else { "red" }, e.stew_effects.is_some()))
    }

    /// Sets a mooshroom's variant, `red` or `brown`.
    pub fn set_mooshroom_variant(&mut self, uid: u64, variant: &str) -> bool {
        let brown = match variant.trim_start_matches("minecraft:") {
            "red" => false,
            "brown" => true,
            _ => return false,
        };
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        match self.mob_ext_mut::<MooshroomExt>(i) {
            Some(e) => {
                e.brown = brown;
                true
            }
            None => false,
        }
    }

    /// A player feeds a flower to brown adult mooshroom `uid` (`mobInteract`): with no stew
    /// effects yet it takes the flower's (its sound has a fixed pitch); a mooshroom that already
    /// has some only puffs smoke. Returns whether the flower was eaten.
    pub fn feed_mooshroom_flower(&mut self, uid: u64, flower: &str) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        let Some(e) = self.mob_ext::<MooshroomExt>(i) else { return false };
        if !e.brown || self.living(i).is_baby() || e.stew_effects.is_some() {
            return false;
        }
        let Some(effect) = suspicious_effects(flower) else { return false };
        ext_mut(self, i).stew_effects = Some(vec![effect]);
        true
    }

    /// A player milks adult mooshroom `uid` with a bowl (`mobInteract`): suspicious stew with its
    /// stored effects, which it forgets, or else mushroom stew. Returns the stew.
    pub fn milk_mooshroom(&mut self, uid: u64) -> Option<Stack> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        self.mob_ext::<MooshroomExt>(i)?;
        if self.living(i).is_baby() {
            return None;
        }
        match ext_mut(self, i).stew_effects.take() {
            Some(effects) => {
                let mut st = self.stack_of("minecraft:suspicious_stew");
                let list = effects
                    .into_iter()
                    .map(|(id, duration)| {
                        Nbt::Compound(
                            [("id".to_string(), Nbt::String(id.to_string())), ("duration".to_string(), Nbt::Int(duration))]
                                .into_iter()
                                .collect(),
                        )
                    })
                    .collect();
                let comps = [("minecraft:suspicious_stew_effects".to_string(), Nbt::List(list))].into_iter().collect();
                st.components = Some(to_snbt(&Nbt::Compound(comps)));
                Some(st)
            }
            None => Some(self.stack_of("minecraft:mushroom_stew")),
        }
    }
}
