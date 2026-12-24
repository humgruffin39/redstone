//! The simulator has one biome everywhere, which answers where a rule reads a biome tag
//! ([`Sim::biome_is`]).

use crate::Sim;
use crate::entity::intersects;
use crate::fluids::FluidKind;
use crate::mob::SpawnReason;
use rdk_core::data::{StateId, Support};
use rdk_core::{Dir, Pos};

/// The types `EntityType.Builder.notInPeaceful` marks.
const NOT_IN_PEACEFUL: [&str; 39] = [
    "minecraft:blaze",
    "minecraft:bogged",
    "minecraft:breeze",
    "minecraft:cave_spider",
    "minecraft:creaking",
    "minecraft:creeper",
    "minecraft:drowned",
    "minecraft:elder_guardian",
    "minecraft:enderman",
    "minecraft:endermite",
    "minecraft:evoker",
    "minecraft:frostbite",
    "minecraft:ghast",
    "minecraft:giant",
    "minecraft:guardian",
    "minecraft:hoglin",
    "minecraft:husk",
    "minecraft:illusioner",
    "minecraft:magma_cube",
    "minecraft:parched",
    "minecraft:phantom",
    "minecraft:piglin_brute",
    "minecraft:pillager",
    "minecraft:ravager",
    "minecraft:silverfish",
    "minecraft:skeleton",
    "minecraft:slime",
    "minecraft:spider",
    "minecraft:stray",
    "minecraft:vex",
    "minecraft:vindicator",
    "minecraft:warden",
    "minecraft:witch",
    "minecraft:wither",
    "minecraft:wither_skeleton",
    "minecraft:zoglin",
    "minecraft:zombie",
    "minecraft:zombie_villager",
    "minecraft:zombified_piglin",
];

/// Blocks whose `isValidSpawn` is `Blocks::never`, besides trapdoors, stained glass and copper
/// grates.
const NEVER_VALID_SPAWN: [&str; 8] = [
    "minecraft:bedrock",
    "minecraft:glass",
    "minecraft:moving_piston",
    "minecraft:barrier",
    "minecraft:chorus_flower",
    "minecraft:scaffolding",
    "minecraft:tinted_glass",
    "minecraft:honey_block",
];

/// Blocks whose `isValidSpawn` is `Blocks::always`.
const ALWAYS_VALID_SPAWN: [&str; 5] = [
    "minecraft:soul_sand",
    "minecraft:carved_pumpkin",
    "minecraft:jack_o_lantern",
    "minecraft:redstone_lamp",
    "minecraft:mud",
];


fn is_spawner(reason: SpawnReason) -> bool {
    matches!(reason, SpawnReason::Spawner | SpawnReason::TrialSpawner)
}

fn ignores_light_requirements(reason: SpawnReason) -> bool {
    reason == SpawnReason::TrialSpawner
}

impl Sim {
    /// Draws on the level's generator.
    pub fn spawn_rules_allow(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.check_spawn_rules(type_id, reason, pos)
    }

    pub(crate) fn check_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if NOT_IN_PEACEFUL.contains(&type_id) && self.difficulty_id() == 0 {
            return false;
        }
        let t = type_id;
        match t.trim_start_matches("minecraft:") {
            "axolotl" => self.below_has_tag(pos, "minecraft:axolotls_spawnable_on"),
            "cod" | "pufferfish" | "salmon" | "dolphin" | "squid" => self.check_surface_water_animal_spawn_rules(pos),
            "drowned" => self.check_drowned_spawn_rules(reason, pos),
            "guardian" | "elder_guardian" => self.check_guardian_spawn_rules(reason, pos),
            "tropical_fish" => self.check_tropical_fish_spawn_rules(pos),
            "armadillo" => self.on_tag_bright_enough(pos, "minecraft:armadillo_spawnable_on"),
            "bat" => self.check_bat_spawn_rules(t, reason, pos),
            "blaze" | "breeze" | "zoglin" => self.check_mob_spawn_rules(t, reason, pos),
            "bogged" | "cave_spider" | "creeper" | "enderman" | "giant" | "skeleton" | "spider" | "witch"
            | "wither" | "wither_skeleton" | "creaking" | "zombie" | "zombie_horse" | "zombie_villager" | "evoker"
            | "illusioner" | "ravager" | "vex" | "vindicator" | "warden" => {
                self.check_monster_spawn_rules(t, reason, pos)
            }
            "camel" => self.on_tag_bright_enough(pos, "minecraft:camels_spawnable_on"),
            "camel_husk" | "husk" | "parched" => self.check_surface_monsters_spawn_rules(t, reason, pos),
            "chicken" | "cow" | "donkey" | "happy_ghast" | "horse" | "llama" | "mule" | "pig" | "sheep" | "cat"
            | "panda" | "trader_llama" => self.check_animal_spawn_rules(reason, pos),
            "endermite" | "silverfish" => self.check_silverfish_spawn_rules(t, reason, pos),
            "ender_dragon" | "iron_golem" | "snow_golem" | "villager" | "phantom" | "shulker" | "wandering_trader" => {
                self.check_mob_spawn_rules(t, reason, pos)
            }
            "frog" => self.on_tag_bright_enough(pos, "minecraft:frogs_spawnable_on"),
            "ghast" => self.check_ghast_spawn_rules(t, reason, pos),
            "glow_squid" => self.check_glow_squid_spawn_rules(pos),
            "goat" => self.on_tag_bright_enough(pos, "minecraft:goats_spawnable_on"),
            "magma_cube" => self.difficulty_id() != 0,
            "sulfur_cube" => true,
            "mooshroom" => self.on_tag_bright_enough(pos, "minecraft:mooshrooms_spawnable_on"),
            "nautilus" => self.check_nautilus_spawn_rules(pos),
            "ocelot" => self.check_ocelot_spawn_rules(pos),
            "parrot" => self.on_tag_bright_enough(pos, "minecraft:parrots_spawnable_on"),
            "hoglin" | "piglin" => !self.id_is(self.get(pos.below()), "minecraft:nether_wart_block"),
            "pillager" => self.check_patrolling_monster_spawn_rules(t, reason, pos),
            "polar_bear" => self.check_polar_bear_spawn_rules(reason, pos),
            "rabbit" => self.on_tag_bright_enough(pos, "minecraft:rabbits_spawnable_on"),
            "skeleton_horse" => self.check_skeleton_horse_spawn_rules(reason, pos),
            "slime" => self.check_slime_spawn_rules(t, reason, pos),
            "frostbite" | "stray" => self.check_cold_variant_spawn_rules(t, reason, pos),
            "strider" => self.check_strider_spawn_rules(pos),
            "turtle" => self.check_turtle_spawn_rules(pos),
            "wolf" => self.on_tag_bright_enough(pos, "minecraft:wolves_spawnable_on"),
            "fox" => self.on_tag_bright_enough(pos, "minecraft:foxes_spawnable_on"),
            "zombified_piglin" => {
                self.difficulty_id() != 0 && !self.id_is(self.get(pos.below()), "minecraft:nether_wart_block")
            }
            _ => true,
        }
    }

    pub(crate) fn mob_check_spawn_rules(&mut self, i: usize, _reason: SpawnReason) -> bool {
        if self.entity_is_class(i, "PathfinderMob") {
            let pos = self.entities[i].block_pos();
            return self.walk_target_value(i, pos) >= 0.0;
        }
        true
    }

    pub(crate) fn mob_check_spawn_obstruction(&self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let is = |class: &str| self.entity_is_class(i, class);
        if is("WaterAnimal")
            || is("AgeableWaterCreature")
            || is("AbstractNautilus")
            || is("Axolotl")
            || is("Guardian")
            || is("Strider")
            || is("Drowned")
        {
            return self.level_is_unobstructed(i);
        }
        if is("Ocelot") {
            return self.ocelot_check_spawn_obstruction(i);
        }
        if is("IronGolem") {
            return self.iron_golem_spawn_unobstructed(i);
        }
        if is("Ravager") {
            return !self.contains_any_liquid(&b);
        }
        let unobstructed = !self.contains_any_liquid(&b) && self.level_is_unobstructed(i);
        if is("Warden") {
            // A warden also needs its type's own box free of collisions.
            let id = self.entity_type_id(i);
            let Some(info) = crate::living::type_info(&id) else { return unobstructed };
            let p = self.entities[i].pos;
            let (w, h) = (info.width as f64 / 2.0, info.height as f64);
            let dims = [p[0] - w, p[1], p[2] - w, p[0] + w, p[1] + h, p[2] + w];
            return unobstructed && self.no_collision(&dims, &self.coll_ctx(i));
        }
        unobstructed
    }

    pub(crate) fn level_is_unobstructed(&self, i: usize) -> bool {
        let me = &self.entities[i];
        let b = me.aabb();
        !self.entities.iter().enumerate().any(|(k, e)| {
            k != i && e.alive && e.blocks_building() && !self.same_vehicle_e(e, me) && intersects(&b, &e.aabb())
        })
    }

    fn ocelot_check_spawn_obstruction(&self, i: usize) -> bool {
        if self.level_is_unobstructed(i) && !self.contains_any_liquid(&self.entities[i].aabb()) {
            let pos = self.entities[i].block_pos();
            if pos.y < self.dimension_type().sea_level {
                return false;
            }
            let s = self.get(pos.below());
            if self.id_is(s, "minecraft:grass_block") || self.has_tag_of(s, "minecraft:leaves") {
                return true;
            }
        }
        false
    }

    pub(crate) fn is_valid_spawn(&self, s: StateId, type_id: &str) -> bool {
        let info = self.p.info(s);
        let id = info.id.as_str();
        if NEVER_VALID_SPAWN.contains(&id)
            || id.ends_with("_trapdoor")
            || id.ends_with("_stained_glass")
            || id.ends_with("copper_grate")
        {
            return false;
        }
        if ALWAYS_VALID_SPAWN.contains(&id) {
            return true;
        }
        match id {
            "minecraft:ice" | "minecraft:frosted_ice" | "minecraft:brittle_ice" => return type_id == "minecraft:polar_bear",
            "minecraft:magma_block" => return crate::living::type_info(type_id).is_some_and(|t| t.fire_immune),
            _ => {}
        }
        if info.is_a("LeavesBlock") || id == "minecraft:firefly_bush" {
            return type_id == "minecraft:ocelot" || type_id == "minecraft:parrot";
        }
        self.sturdy(s, Dir::Up, Support::Full) && self.p.data.states[s as usize].light < 14
    }

    fn check_mob_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        is_spawner(reason) || self.is_valid_spawn(self.get(pos.below()), type_id)
    }

    fn is_dark_enough_to_spawn(&mut self, pos: Pos) -> bool {
        let brightness =
            if self.is_thundering() { self.raw_brightness(pos, 10) } else { self.max_local_raw_brightness(pos) };
        // Noted only when a draw can decide: with some sky light, or a brightness within a uniform
        // test's range.
        let kind = self.dimension_type();
        let limit = kind.monster_spawn_block_light_limit;
        let (min, max) = match kind.monster_spawn_light_test {
            crate::dimension::LightTest::Uniform(min, max) => (min, max),
            crate::dimension::LightTest::Constant(n) => (n, n),
        };
        if (limit >= 15 || self.block_light(pos) <= limit)
            && brightness <= max
            && (self.sky_light(pos) > 0 || brightness > min && min < max)
        {
            self.chance(pos, "whether it is dark enough for a monster to spawn is drawn by chance");
        }
        self.monster_dark_enough_to_spawn(pos)
    }

    pub(crate) fn check_monster_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        (ignores_light_requirements(reason) || self.is_dark_enough_to_spawn(pos))
            && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    fn check_surface_monsters_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.check_monster_spawn_rules(type_id, reason, pos) && (is_spawner(reason) || self.can_see_sky(pos))
    }

    fn is_bright_enough_to_spawn(&self, pos: Pos) -> bool {
        self.raw_brightness(pos, 0) > 8
    }

    fn check_animal_spawn_rules(&self, reason: SpawnReason, pos: Pos) -> bool {
        let bright_enough_to_spawn = ignores_light_requirements(reason) || self.is_bright_enough_to_spawn(pos);
        self.below_has_tag(pos, "minecraft:animals_spawnable_on") && bright_enough_to_spawn
    }

    /// Bright enough even for a trial spawner, unlike `Animal.checkAnimalSpawnRules`.
    fn on_tag_bright_enough(&self, pos: Pos, tag: &str) -> bool {
        self.below_has_tag(pos, tag) && self.is_bright_enough_to_spawn(pos)
    }

    fn below_has_tag(&self, pos: Pos, tag: &str) -> bool {
        self.has_tag_of(self.get(pos.below()), tag)
    }

    fn can_see_sky_from_below_water(&self, pos: Pos) -> bool {
        if pos.y >= self.dimension_type().sea_level {
            return self.can_see_sky(pos);
        }
        let scan_point = Pos::new(pos.x, self.dimension_type().sea_level, pos.z);
        if !self.can_see_sky(scan_point) {
            return false;
        }
        let mut p = scan_point.below();
        while p.y > pos.y {
            let s = self.get(p);
            let liquid =
                ["minecraft:water", "minecraft:lava", "minecraft:bubble_column"].contains(&self.p.info(s).id.as_str());
            if self.p.data.states[s as usize].dampening > 0 && !liquid {
                return false;
            }
            p = p.below();
        }
        true
    }

    fn check_surface_water_animal_spawn_rules(&self, pos: Pos) -> bool {
        let min_spawn_level = self.dimension_type().sea_level - 13;
        pos.y >= min_spawn_level
            && pos.y <= self.dimension_type().sea_level
            && self.water_at(pos.below())
            && self.id_is(self.get(pos.above()), "minecraft:water")
    }

    fn check_nautilus_spawn_rules(&self, pos: Pos) -> bool {
        pos.y >= self.dimension_type().sea_level - 25
            && pos.y <= self.dimension_type().sea_level - 5
            && self.water_at(pos.below())
            && self.id_is(self.get(pos.above()), "minecraft:water")
    }

    fn check_tropical_fish_spawn_rules(&mut self, pos: Pos) -> bool {
        if !self.water_at(pos.below()) || !self.id_is(self.get(pos.above()), "minecraft:water") {
            return false;
        }
        self.biome_is(pos, "minecraft:allows_tropical_fish_spawns_at_any_height", "where tropical fish spawn")
            || self.check_surface_water_animal_spawn_rules(pos)
    }

    fn check_glow_squid_spawn_rules(&self, pos: Pos) -> bool {
        pos.y <= self.dimension_type().sea_level - 33 && self.raw_brightness(pos, 0) == 0 && self.id_is(self.get(pos), "minecraft:water")
    }

    fn check_drowned_spawn_rules(&mut self, reason: SpawnReason, pos: Pos) -> bool {
        if !self.water_at(pos.below()) && !is_spawner(reason) {
            return false;
        }
        let can_monster_spawn = self.difficulty_id() != 0
            && (ignores_light_requirements(reason) || self.is_dark_enough_to_spawn(pos))
            && (is_spawner(reason) || self.water_at(pos));
        if can_monster_spawn && (is_spawner(reason) || reason == SpawnReason::Reinforcement) {
            return true;
        }
        if self.biome_is(pos, "minecraft:more_frequent_drowned_spawns", "how often drowned spawn") {
            // Drawn even when it cannot spawn.
            let drawn = self.random.next_int(15) == 0;
            if can_monster_spawn {
                self.chance(pos, "a drowned spawns one time in 15");
            }
            return drawn && can_monster_spawn;
        }
        // Drawn before the depth is checked.
        let drawn = self.random.next_int(40) == 0;
        let deep = pos.y < self.dimension_type().sea_level - 5;
        if deep && can_monster_spawn {
            self.chance(pos, "a drowned spawns one time in 40");
        }
        drawn && deep && can_monster_spawn
    }

    fn check_guardian_spawn_rules(&mut self, reason: SpawnReason, pos: Pos) -> bool {
        // Drawn before the sky check.
        let drawn = self.random.next_int(20) == 0;
        let sky = self.can_see_sky_from_below_water(pos);
        let rest =
            self.difficulty_id() != 0 && (is_spawner(reason) || self.water_at(pos)) && self.water_at(pos.below());
        if sky && rest {
            self.chance(pos, "a guardian in sight of the sky spawns one time in 20");
        }
        (drawn || !sky) && rest
    }

    fn check_bat_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if pos.y >= self.heightmap_world_surface(pos.x, pos.z) {
            return false;
        }
        self.chance(pos, "a bat spawns by chance");
        if self.random.next_bool() {
            return false;
        }
        let brightness = self.max_local_raw_brightness(pos);
        if brightness > self.random.next_int(4) {
            return false;
        }
        self.below_has_tag(pos, "minecraft:bats_spawnable_on") && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    fn check_silverfish_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if !self.check_mob_spawn_rules(type_id, reason, pos) {
            return false;
        }
        if is_spawner(reason) {
            return true;
        }
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.nearest_player(at, 5.0, |sim, j| !sim.is_spectator(j) && !sim.is_creative(j)).is_none()
    }

    fn check_ghast_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if self.difficulty_id() == 0 {
            return false;
        }
        self.chance(pos, "a ghast spawns one time in 20");
        self.random.next_int(20) == 0 && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    fn check_ocelot_spawn_rules(&mut self, pos: Pos) -> bool {
        self.chance(pos, "an ocelot spawns two times in three");
        self.random.next_int(3) != 0
    }

    fn check_patrolling_monster_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.block_light(pos) <= 8 && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    fn check_polar_bear_spawn_rules(&mut self, reason: SpawnReason, pos: Pos) -> bool {
        if !self.biome_is(pos, "minecraft:polar_bears_spawn_on_alternate_blocks", "what polar bears spawn on") {
            return self.check_animal_spawn_rules(reason, pos);
        }
        self.is_bright_enough_to_spawn(pos) && self.below_has_tag(pos, "minecraft:polar_bears_spawnable_on_alternate")
    }

    fn check_skeleton_horse_spawn_rules(&self, reason: SpawnReason, pos: Pos) -> bool {
        if !is_spawner(reason) {
            self.check_animal_spawn_rules(reason, pos)
        } else {
            ignores_light_requirements(reason) || self.is_bright_enough_to_spawn(pos)
        }
    }

    fn check_slime_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if self.difficulty_id() == 0 {
            return false;
        }
        if is_spawner(reason) {
            return self.check_mob_spawn_rules(type_id, reason, pos);
        }
        if self.biome_is(pos, "minecraft:allows_surface_slime_spawns", "where slimes spawn") && pos.y > 50 && pos.y < 70 {
            self.chance(pos, "a slime spawns at the surface by chance");
            // The overworld's `moon` timeline makes the chance half the moon's brightness.
            let moon = self.dimension() == crate::Dimension::Overworld;
            let surface_slime_spawn_chance = if moon { self.moon_brightness() * 0.5 } else { 0.0 };
            if self.random.next_float() < surface_slime_spawn_chance {
                let brightness = self.max_local_raw_brightness(pos);
                if brightness <= self.random.next_int(8) {
                    return self.check_mob_spawn_rules(type_id, reason, pos);
                }
            }
        }
        let slime_chunk = self.is_slime_chunk(pos);
        // Drawn outside slime chunks too.
        let drawn = self.random.next_int(10) == 0;
        if slime_chunk && pos.y < 40 {
            self.chance(pos, "a slime spawns in a slime chunk one time in 10");
            if drawn {
                return self.check_mob_spawn_rules(type_id, reason, pos);
            }
        }
        false
    }

    /// `WorldgenRandom.seedSlimeChunk(x, z, seed, 987234911)`.
    fn is_slime_chunk(&self, pos: Pos) -> bool {
        let (x, z) = (pos.x >> 4, pos.z >> 4);
        // The game multiplies in `int` except for `z * z * 4392871L`.
        let seed = self
            .world_seed
            .wrapping_add(x.wrapping_mul(x).wrapping_mul(4987142) as i64)
            .wrapping_add(x.wrapping_mul(5947611) as i64)
            .wrapping_add((z.wrapping_mul(z) as i64).wrapping_mul(4392871))
            .wrapping_add(z.wrapping_mul(389711) as i64)
            ^ 987234911;
        crate::random::LegacyRandom::new(seed).next_int(10) == 0
    }

    fn check_cold_variant_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        let can_spawn = self.check_monster_spawn_rules(type_id, reason, pos);
        if self.biome_is(pos, "minecraft:spawns_cold_variants_underground", "whether it spawns underground") {
            return can_spawn;
        }
        let mut check_sky_pos = pos.above();
        while self.id_is(self.get(check_sky_pos), "minecraft:powder_snow") {
            check_sky_pos = check_sky_pos.above();
        }
        can_spawn && (is_spawner(reason) || self.can_see_sky(check_sky_pos.below()))
    }

    fn check_strider_spawn_rules(&self, pos: Pos) -> bool {
        let mut check_pos = pos.above();
        while self.fluid_at(check_pos).is_some_and(|f| f.kind == FluidKind::Lava) {
            check_pos = check_pos.above();
        }
        self.is_air(self.get(check_pos))
    }

    fn check_turtle_spawn_rules(&self, pos: Pos) -> bool {
        pos.y < self.dimension_type().sea_level + 4 && self.below_has_tag(pos, "minecraft:sand") && self.is_bright_enough_to_spawn(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `isValidSpawn` of `Blocks`.
    #[test]
    fn brittle_ice_takes_polar_bears_and_honey_nothing() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        let sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        for (floor, bear, zombie) in [("stone", true, true), ("brittle_ice", true, false), ("honey_block", false, false)] {
            let s = data.id_of(&rdk_core::BlockState::parse(floor).unwrap()).unwrap();
            let allowed = ["minecraft:polar_bear", "minecraft:zombie"].map(|id| sim.is_valid_spawn(s, id));
            assert_eq!(allowed, [bear, zombie], "{floor}");
        }
    }
}
