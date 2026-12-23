//! `Sheep`: a goal-driven animal that wanders, panics, follows wheat, breeds, follows its
//! parents and eats grass, which regrows its wool. Its colour is drawn at spawn, mixed from its
//! parents when bred, and changed by dye; shears take its wool.

use super::farm_util::{age_up, can_age_up, mob_loot_params, one_of};
use crate::Sim;
use crate::living::Slot;
use crate::mob::goals::{
    BreedGoal, EatBlockGoal, FloatGoal, FollowParentGoal, LookAtPlayerGoal, PanicGoal, RandomLookAroundGoal,
    RandomStrollGoal, TemptGoal, item_in_tag,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:sheep`.
#[derive(Debug)]
pub struct Sheep;

/// `DyeColor`, by id: `white` is 0, `black` 15.
pub const DYE_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

const WHITE: u8 = 0;
const PINK: u8 = 6;
const GRAY: u8 = 7;
const LIGHT_GRAY: u8 = 8;
const BROWN: u8 = 12;
const BLACK: u8 = 15;

/// The crafting recipes of two dyes that make a dye, which `DyeColor.findColorMixInRecipes`
/// looks for: (one, other, result), by dye id. From the game's recipes (`cyan_dye`,
/// `gray_dye`, `light_blue_dye_from_blue_white_dye`, `light_gray_dye_from_gray_white_dye`,
/// `lime_dye`, `magenta_dye_from_purple_and_pink`, `orange_dye_from_red_yellow`,
/// `pink_dye_from_red_white_dye`, `purple_dye`), all shapeless, so either order matches.
const DYE_MIXES: [(u8, u8, u8); 9] = [
    (11, 13, 9),  // blue + green: cyan
    (15, 0, 7),   // black + white: gray
    (11, 0, 3),   // blue + white: light blue
    (7, 0, 8),    // gray + white: light gray
    (13, 0, 5),   // green + white: lime
    (10, 6, 2),   // purple + pink: magenta
    (14, 4, 1),   // red + yellow: orange
    (14, 0, 6),   // red + white: pink
    (11, 14, 10), // blue + red: purple
];

/// What a `Sheep` keeps: `DATA_WOOL_ID`'s colour and sheared bit.
#[derive(Clone, Debug)]
pub struct SheepExt {
    /// The `DyeColor` id.
    pub color: u8,
    pub sheared: bool,
}

impl MobExt for SheepExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &SheepExt {
    sim.mob_ext::<SheepExt>(i).expect("a sheep")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut SheepExt {
    sim.mob_ext_mut::<SheepExt>(i).expect("a sheep")
}

/// `i -> i.is(ItemTags.SHEEP_FOOD)`.
fn sheep_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:sheep_food")
}

/// `SheepColorSpawnRules.getSheepColor` for the biome at `pos`: three colours of 5 each, one of
/// 3, and 82 of `commonColors` (499 of the usual colour to 1 of pink).
fn random_sheep_color(sim: &mut Sim, pos: Pos) -> u8 {
    let what = "a sheep's colour";
    let [a, b, c, d, common] = if sim.biome_is(pos, "minecraft:spawns_warm_variant_farm_animals", what) {
        [GRAY, LIGHT_GRAY, WHITE, BLACK, BROWN]
    } else if sim.biome_is(pos, "minecraft:spawns_cold_variant_farm_animals", what) {
        [LIGHT_GRAY, GRAY, WHITE, BROWN, BLACK]
    } else {
        [BLACK, GRAY, LIGHT_GRAY, BROWN, WHITE]
    };
    // RANDOM: `elements.getRandomOrThrow(random)`: `random.nextInt(100)` (the total weight) on
    // `level.getRandom()`.
    let sel = sim.random.next_int(100);
    match sel {
        0..5 => a,
        5..10 => b,
        10..15 => c,
        15..18 => d,
        _ => {
            // RANDOM: `commonColors`' own `getRandomOrThrow(random)`: `random.nextInt(500)`.
            if sim.random.next_int(500) < 499 { common } else { PINK }
        }
    }
}

/// `DyeColor.getMixedColor(level, a, b)`: the dye a recipe of the two makes, else one of the two
/// drawn from the level's generator.
fn mixed_color(sim: &mut Sim, a: u8, b: u8) -> u8 {
    if let Some(&(_, _, c)) = DYE_MIXES.iter().find(|(x, y, _)| (*x, *y) == (a, b) || (*x, *y) == (b, a)) {
        return c;
    }
    // RANDOM: `level.getRandom().nextBoolean() ? dyeColor1 : dyeColor2`.
    if sim.random.next_bool() { a } else { b }
}

impl MobKind for Sheep {
    /// `Sheep.getColor`.
    fn sheep_color(&self, sim: &Sim, i: usize) -> Option<i32> {
        Some(ext(sim, i).color as i32)
    }

    /// `Sheep.setColor`.
    fn set_sheep_color(&self, sim: &mut Sim, i: usize, color: i32) {
        ext_mut(sim, i).color = color as u8;
    }

    /// `Sheep.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, float);
        g.add(1, PanicGoal::new(1.25));
        g.add(2, BreedGoal::new(1.0));
        g.add(3, TemptGoal::new(1.1, sheep_food, false));
        g.add(4, FollowParentGoal::new(1.1));
        g.add(5, EatBlockGoal::new());
        g.add(6, RandomStrollGoal::water_avoiding(1.0));
        g.add(7, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        g.add(8, RandomLookAroundGoal::new());
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(SheepExt { color: WHITE, sheared: false }))
    }

    /// `Sheep.finalizeSpawn`: the colour, from the level's generator, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        let c = random_sheep_color(sim, p);
        ext_mut(sim, i).color = c;
        sim.chance(p, "a spawned sheep's colour is drawn by chance");
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        sheep_food(sim, stack)
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.45, 0.65, 0.65625))
    }

    /// `Sheep.ate`: `Mob.ate`'s vibration, the wool grows back, and a baby grows a minute.
    fn ate(&self, sim: &mut Sim, i: usize) {
        sim.mob_game_event(i, GameEvent::Eat);
        ext_mut(sim, i).sheared = false;
        if can_age_up(sim, i) {
            age_up(sim, i, 60);
        }
    }

    /// `get(DataComponents.SHEEP_COLOR)` and the `sheep` type-specific predicate (`sheared`).
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        let e = ext(sim, i);
        Some(serde_json::json!({
            "minecraft:components": { "minecraft:sheep/color": DYE_COLORS[e.color as usize] },
            "minecraft:type_specific/sheep": { "sheared": e.sheared },
        }))
    }

    /// `Sheep.getBreedOffspring`: a new sheep, its colour mixed from its parents'.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:sheep", at, &opts)?;
        let c = sim.index_of(uid)?;
        let (a, b) = (ext(sim, i).color, ext(sim, partner).color);
        let mixed = mixed_color(sim, a, b);
        ext_mut(sim, c).color = mixed;
        Some(c)
    }

    /// `Sheep.mobInteract`: shears take its wool, and do nothing else to one with none. A dye
    /// colours one with its wool and is used up, in creative too; the click counts even when the
    /// sheep has that colour already.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        if sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:shears") {
            sim.player_shears_mob(i, player, hand);
            return true;
        }
        let held = sim.living(player).item(hand).filter(|s| item_in_tag(sim, s, "minecraft:sheep_wool_dyes"));
        if let Some(color) = held.map(crate::sign::dye)
            && sim.is_alive(i)
            && !ext(sim, i).sheared
        {
            let uid = sim.entities[i].uid;
            if color.is_some_and(|c| sim.dye_sheep(uid, &c)) {
                // `itemStack.shrink(1)`.
                let held = &mut sim.living_mut(player).equipment[hand as usize];
                if let Some(s) = held {
                    s.count -= 1;
                }
                if held.as_ref().is_some_and(|s| s.count == 0) {
                    *held = None;
                }
            }
            return true;
        }
        sim.animal_mob_interact(i, player, hand)
    }

    /// `Sheep.shear` of a sheep `readyForShearing` (not sheared, not a baby): the `shearing/sheep`
    /// table for its colour, each wool its own item a block up, thrown a little by the sheep's
    /// generator; then it is sheared.
    fn shear(&self, sim: &mut Sim, i: usize, _tool: Option<&Stack>) -> bool {
        if ext(sim, i).sheared || sim.living(i).is_baby() {
            return false;
        }
        // `dropFromShearingLootTable(SHEAR_SHEEP, tool, ...)`: origin and `THIS_ENTITY` (the
        // shears, the tool, are not asked for).
        let params = mob_loot_params(sim, i);
        let drops = sim.loot_table("minecraft:shearing/sheep", &params);
        for drop in drops {
            for _ in 0..drop.count {
                // `spawnAtLocation(level, drop.copyWithCount(1), 1.0F)`.
                let p = sim.entities[i].pos;
                let j = sim.spawn_item([p[0], p[1] + 1.0, p[2]], one_of(&drop), 10);
                let r = &mut sim.entities[i].random;
                // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.1F`,
                // `this.random.nextFloat() * 0.05F`, `(this.random.nextFloat() -
                // this.random.nextFloat()) * 0.1F`, in that order, on the sheep's generator.
                let dx = (r.next_float() - r.next_float()) * 0.1;
                let dy = r.next_float() * 0.05;
                let dz = (r.next_float() - r.next_float()) * 0.1;
                let v = &mut sim.entities[j].vel;
                v[0] += dx as f64;
                v[1] += dy as f64;
                v[2] += dz as f64;
            }
        }
        ext_mut(sim, i).sheared = true;
        true
    }
}

impl Sim {
    /// A sheep's colour (its `DyeColor` name, `white`...) and whether it is sheared.
    pub fn sheep_wool(&self, uid: u64) -> Option<(&'static str, bool)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<SheepExt>(i)?;
        Some((DYE_COLORS[e.color as usize], e.sheared))
    }

    /// A player dyes sheep `uid` (`Sheep.mobInteract`): a living sheep that is not
    /// sheared and not already of that colour takes it. Returns whether it did.
    pub fn dye_sheep(&mut self, uid: u64, color: &str) -> bool {
        let Some(c) = DYE_COLORS.iter().position(|d| *d == color.trim_start_matches("minecraft:")) else { return false };
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        let Some(e) = self.mob_ext::<SheepExt>(i) else { return false };
        if !self.is_alive(i) || e.sheared || e.color == c as u8 {
            return false;
        }
        ext_mut(self, i).color = c as u8;
        true
    }

    /// Sets a sheep's colour and sheared bit outright, as its NBT would.
    pub fn set_sheep_wool(&mut self, uid: u64, color: &str, sheared: bool) -> bool {
        let Some(c) = DYE_COLORS.iter().position(|d| *d == color.trim_start_matches("minecraft:")) else { return false };
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        match self.mob_ext_mut::<SheepExt>(i) {
            Some(e) => {
                e.color = c as u8;
                e.sheared = sheared;
                true
            }
            None => false,
        }
    }
}
