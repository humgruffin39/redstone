//! Spawn rules: `SpawnPlacements.checkSpawnRules` with every predicate `SpawnPlacements`
//! registers (`Mob.checkMobSpawnRules`, `Monster.checkMonsterSpawnRules`,
//! `Animal.checkAnimalSpawnRules` and each type's own), and a mob's own `checkSpawnRules` and
//! `checkSpawnObstruction`.
//!
//! The simulator has one biome everywhere. Where a rule reads a biome tag, that biome answers
//! ([`Sim::biome_is`]); the sea level and the light monsters spawn in are the dimension's
//! ([`Sim::dimension_type`]), and slime chunks follow the simulator's world seed.

use crate::Sim;
use crate::entity::intersects;
use crate::fluids::FluidKind;
use crate::mob::SpawnReason;
use rdk_core::data::{StateId, Support};
use rdk_core::{Dir, Pos};

/// The entity types `EntityType.Builder.notInPeaceful` marks, which never spawn on peaceful.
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


/// `EntitySpawnReason.isSpawner`: a spawner or a trial spawner.
fn is_spawner(reason: SpawnReason) -> bool {
    matches!(reason, SpawnReason::Spawner | SpawnReason::TrialSpawner)
}

/// `EntitySpawnReason.ignoresLightRequirements`: only a trial spawner.
fn ignores_light_requirements(reason: SpawnReason) -> bool {
    reason == SpawnReason::TrialSpawner
}

impl Sim {
    /// Whether an entity of type `type_id` may spawn at `pos` for `reason` by its type's spawn
    /// rules, as a spawner or the natural spawner asks. Draws on the level's generator as the
    /// game does.
    pub fn spawn_rules_allow(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.check_spawn_rules(type_id, reason, pos)
    }

    /// `SpawnPlacements.checkSpawnRules`: false on peaceful for a type not allowed there, then
    /// the type's registered predicate (no registered predicate: true).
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
            // `MagmaCube.checkMagmaCubeSpawnRules`.
            "magma_cube" => self.difficulty_id() != 0,
            // `SulfurCube.checkSulfurCubeSpawnRules`.
            "sulfur_cube" => true,
            "mooshroom" => self.on_tag_bright_enough(pos, "minecraft:mooshrooms_spawnable_on"),
            "nautilus" => self.check_nautilus_spawn_rules(pos),
            "ocelot" => self.check_ocelot_spawn_rules(pos),
            "parrot" => self.on_tag_bright_enough(pos, "minecraft:parrots_spawnable_on"),
            // `Hoglin.checkHoglinSpawnRules` and `Piglin.checkPiglinSpawnRules`.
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
            // `ZombifiedPiglin.checkZombifiedPiglinSpawnRules`.
            "zombified_piglin" => {
                self.difficulty_id() != 0 && !self.id_is(self.get(pos.below()), "minecraft:nether_wart_block")
            }
            _ => true,
        }
    }

    /// `Mob.checkSpawnRules(level, reason)` of mob `i`: for a `PathfinderMob`, whether its walk
    /// target value where it stands is not negative (`PathfinderMob.checkSpawnRules`); else
    /// true.
    pub(crate) fn mob_check_spawn_rules(&mut self, i: usize, _reason: SpawnReason) -> bool {
        if self.entity_is_class(i, "PathfinderMob") {
            let pos = self.entities[i].block_pos();
            return self.walk_target_value(i, pos) >= 0.0;
        }
        true
    }

    /// `Mob.checkSpawnObstruction(level)` of mob `i`, with the overrides of the water mobs,
    /// striders, ocelots, iron golems, ravagers and wardens.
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
            // `Ravager.checkSpawnObstruction`: only liquid stops it.
            return !self.contains_any_liquid(&b);
        }
        // `Mob.checkSpawnObstruction`, which `ZombifiedPiglin` repeats.
        let unobstructed = !self.contains_any_liquid(&b) && self.level_is_unobstructed(i);
        if is("Warden") {
            // `Warden.checkSpawnObstruction`: also no collision for the type's own box where it
            // stands.
            let id = self.entity_type_id(i);
            let Some(info) = crate::living::type_info(&id) else { return unobstructed };
            let p = self.entities[i].pos;
            let (w, h) = (info.width as f64 / 2.0, info.height as f64);
            let dims = [p[0] - w, p[1], p[2] - w, p[0] + w, p[1] + h, p[2] + w];
            return unobstructed && self.no_collision(&dims, &self.coll_ctx(i));
        }
        unobstructed
    }

    /// `CollisionGetter.isUnobstructed(entity)`: no other entity that blocks building, and does
    /// not ride with it, meets its box (`EntityGetter.isUnobstructed`).
    fn level_is_unobstructed(&self, i: usize) -> bool {
        let me = &self.entities[i];
        let b = me.aabb();
        !self.entities.iter().enumerate().any(|(k, e)| {
            k != i && e.alive && e.blocks_building() && !self.same_vehicle_e(e, me) && intersects(&b, &e.aabb())
        })
    }

    /// `Ocelot.checkSpawnObstruction`: unobstructed and dry, at or above sea level, on grass or
    /// leaves.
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

    // Shared predicates.

    /// `BlockState.isValidSpawn(level, pos, type)`: the block's `isValidSpawn` property, by
    /// default a sturdy top face and a light emission under 14.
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
            // `Blocks.ocelotOrParrot`.
            return type_id == "minecraft:ocelot" || type_id == "minecraft:parrot";
        }
        self.sturdy(s, Dir::Up, Support::Full) && self.p.data.states[s as usize].light < 14
    }

    /// `Mob.checkMobSpawnRules`: a spawner, or a block below that the type may spawn on.
    fn check_mob_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        is_spawner(reason) || self.is_valid_spawn(self.get(pos.below()), type_id)
    }

    /// `Monster.isDarkEnoughToSpawn`, noting when its draws decide it.
    fn is_dark_enough_to_spawn(&mut self, pos: Pos) -> bool {
        let brightness =
            if self.is_thundering() { self.raw_brightness(pos, 10) } else { self.max_local_raw_brightness(pos) };
        // The sky light draw decides only with some sky light, the brightness draw only within a
        // uniform test's range (1 to 7 in the overworld); block light over the limit refuses
        // outright.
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

    /// `Monster.checkMonsterSpawnRules`: dark enough (unless a trial spawner), then
    /// `checkMobSpawnRules`.
    pub(crate) fn check_monster_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        (ignores_light_requirements(reason) || self.is_dark_enough_to_spawn(pos))
            && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    /// `Monster.checkSurfaceMonstersSpawnRules`: the monster rules and, unless a spawner, the
    /// sky in sight.
    fn check_surface_monsters_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.check_monster_spawn_rules(type_id, reason, pos) && (is_spawner(reason) || self.can_see_sky(pos))
    }

    /// `Animal.isBrightEnoughToSpawn`: a raw brightness over 8, without the sky's darkness.
    fn is_bright_enough_to_spawn(&self, pos: Pos) -> bool {
        self.raw_brightness(pos, 0) > 8
    }

    /// `Animal.checkAnimalSpawnRules`: a block below in `#animals_spawnable_on`, and bright
    /// enough unless a trial spawner.
    fn check_animal_spawn_rules(&self, reason: SpawnReason, pos: Pos) -> bool {
        let bright_enough_to_spawn = ignores_light_requirements(reason) || self.is_bright_enough_to_spawn(pos);
        self.below_has_tag(pos, "minecraft:animals_spawnable_on") && bright_enough_to_spawn
    }

    /// The rule of armadillos, camels, frogs, goats, mooshrooms, parrots, rabbits, wolves and
    /// foxes (`Wolf.checkWolfSpawnRules` and the like): the block below in the type's tag, and
    /// bright enough even for a trial spawner.
    fn on_tag_bright_enough(&self, pos: Pos, tag: &str) -> bool {
        self.below_has_tag(pos, tag) && self.is_bright_enough_to_spawn(pos)
    }

    fn below_has_tag(&self, pos: Pos, tag: &str) -> bool {
        self.has_tag_of(self.get(pos.below()), tag)
    }

    /// `LevelReader.canSeeSkyFromBelowWater`: above sea level the sky in sight; below it, the sky
    /// in sight at sea level and nothing but liquid dimming light between.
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
            // `BlockState.liquid()`: water, lava and bubble columns.
            let liquid =
                ["minecraft:water", "minecraft:lava", "minecraft:bubble_column"].contains(&self.p.info(s).id.as_str());
            if self.p.data.states[s as usize].dampening > 0 && !liquid {
                return false;
            }
            p = p.below();
        }
        true
    }

    // Each type's own.

    /// `WaterAnimal.checkSurfaceWaterAnimalSpawnRules`, which
    /// `AgeableWaterCreature.checkSurfaceAgeableWaterCreatureSpawnRules` repeats: from 13 below
    /// sea level up to it, water below and a water block above.
    fn check_surface_water_animal_spawn_rules(&self, pos: Pos) -> bool {
        let min_spawn_level = self.dimension_type().sea_level - 13;
        pos.y >= min_spawn_level
            && pos.y <= self.dimension_type().sea_level
            && self.water_at(pos.below())
            && self.id_is(self.get(pos.above()), "minecraft:water")
    }

    /// `AbstractNautilus.checkNautilusSpawnRules`: from 25 to 5 below sea level, water below and
    /// a water block above.
    fn check_nautilus_spawn_rules(&self, pos: Pos) -> bool {
        pos.y >= self.dimension_type().sea_level - 25
            && pos.y <= self.dimension_type().sea_level - 5
            && self.water_at(pos.below())
            && self.id_is(self.get(pos.above()), "minecraft:water")
    }

    /// `TropicalFish.checkTropicalFishSpawnRules`: water below, a water block above, and a biome
    /// that allows them at any height or the surface water animal rule.
    fn check_tropical_fish_spawn_rules(&mut self, pos: Pos) -> bool {
        if !self.water_at(pos.below()) || !self.id_is(self.get(pos.above()), "minecraft:water") {
            return false;
        }
        self.biome_is(pos, "minecraft:allows_tropical_fish_spawns_at_any_height", "where tropical fish spawn")
            || self.check_surface_water_animal_spawn_rules(pos)
    }

    /// `GlowSquid.checkGlowSquidSpawnRules`: 33 or more below sea level, no light at all, in a
    /// water block.
    fn check_glow_squid_spawn_rules(&self, pos: Pos) -> bool {
        pos.y <= self.dimension_type().sea_level - 33 && self.raw_brightness(pos, 0) == 0 && self.id_is(self.get(pos), "minecraft:water")
    }

    /// `Drowned.checkDrownedSpawnRules`.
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
            // RANDOM: `random.nextInt(15) == 0`: the level's generator.
            let drawn = self.random.next_int(15) == 0;
            if can_monster_spawn {
                self.chance(pos, "a drowned spawns one time in 15");
            }
            return drawn && can_monster_spawn;
        }
        // RANDOM: `random.nextInt(40) == 0`: the level's generator; then `isDeepEnoughToSpawn`.
        let drawn = self.random.next_int(40) == 0;
        let deep = pos.y < self.dimension_type().sea_level - 5;
        if deep && can_monster_spawn {
            self.chance(pos, "a drowned spawns one time in 40");
        }
        drawn && deep && can_monster_spawn
    }

    /// `Guardian.checkGuardianSpawnRules`.
    fn check_guardian_spawn_rules(&mut self, reason: SpawnReason, pos: Pos) -> bool {
        // RANDOM: `random.nextInt(20) == 0`: the level's generator, drawn before the sky check.
        let drawn = self.random.next_int(20) == 0;
        let sky = self.can_see_sky_from_below_water(pos);
        let rest =
            self.difficulty_id() != 0 && (is_spawner(reason) || self.water_at(pos)) && self.water_at(pos.below());
        if sky && rest {
            self.chance(pos, "a guardian in sight of the sky spawns one time in 20");
        }
        (drawn || !sky) && rest
    }

    /// `Bat.checkBatSpawnRules`: under the world surface, half the time, dark enough against a
    /// draw, on `#bats_spawnable_on`, then `checkMobSpawnRules`.
    fn check_bat_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if pos.y >= self.heightmap_world_surface(pos.x, pos.z) {
            return false;
        }
        self.chance(pos, "a bat spawns by chance");
        // RANDOM: `random.nextBoolean()`: the level's generator.
        if self.random.next_bool() {
            return false;
        }
        let brightness = self.max_local_raw_brightness(pos);
        // RANDOM: `getMaxLocalRawBrightness(pos) > random.nextInt(4)`.
        if brightness > self.random.next_int(4) {
            return false;
        }
        self.below_has_tag(pos, "minecraft:bats_spawnable_on") && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    /// `Silverfish.checkSilverfishSpawnRules`, which `Endermite.checkEndermiteSpawnRules`
    /// repeats: `checkAnyLightMonsterSpawnRules`, then a spawner or no player in survival or
    /// adventure within 5 blocks.
    fn check_silverfish_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if !self.check_mob_spawn_rules(type_id, reason, pos) {
            return false;
        }
        if is_spawner(reason) {
            return true;
        }
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        // `EntitySelector.NO_CREATIVE_OR_SPECTATOR`.
        self.nearest_player(at, 5.0, |sim, j| !sim.is_spectator(j) && !sim.is_creative(j)).is_none()
    }

    /// `Ghast.checkGhastSpawnRules`: not peaceful, one time in 20, then `checkMobSpawnRules`.
    fn check_ghast_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if self.difficulty_id() == 0 {
            return false;
        }
        self.chance(pos, "a ghast spawns one time in 20");
        // RANDOM: `random.nextInt(20) == 0`: the level's generator.
        self.random.next_int(20) == 0 && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    /// `Ocelot.checkOcelotSpawnRules`: two times in three.
    fn check_ocelot_spawn_rules(&mut self, pos: Pos) -> bool {
        self.chance(pos, "an ocelot spawns two times in three");
        // RANDOM: `random.nextInt(3) != 0`: the level's generator.
        self.random.next_int(3) != 0
    }

    /// `PatrollingMonster.checkPatrollingMonsterSpawnRules`: a block light of 8 or less, then
    /// `checkAnyLightMonsterSpawnRules`.
    fn check_patrolling_monster_spawn_rules(&self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        self.block_light(pos) <= 8 && self.check_mob_spawn_rules(type_id, reason, pos)
    }

    /// `PolarBear.checkPolarBearSpawnRules`: `checkAnimalSpawnRules`, but in a biome of
    /// `#polar_bears_spawn_on_alternate_blocks` bright enough on
    /// `#polar_bears_spawnable_on_alternate`.
    fn check_polar_bear_spawn_rules(&mut self, reason: SpawnReason, pos: Pos) -> bool {
        if !self.biome_is(pos, "minecraft:polar_bears_spawn_on_alternate_blocks", "what polar bears spawn on") {
            return self.check_animal_spawn_rules(reason, pos);
        }
        self.is_bright_enough_to_spawn(pos) && self.below_has_tag(pos, "minecraft:polar_bears_spawnable_on_alternate")
    }

    /// `SkeletonHorse.checkSkeletonHorseSpawnRules`: `checkAnimalSpawnRules` but for a spawner,
    /// which needs only the light (none for a trial spawner).
    fn check_skeleton_horse_spawn_rules(&self, reason: SpawnReason, pos: Pos) -> bool {
        if !is_spawner(reason) {
            self.check_animal_spawn_rules(reason, pos)
        } else {
            ignores_light_requirements(reason) || self.is_bright_enough_to_spawn(pos)
        }
    }

    /// `Slime.checkSlimeSpawnRules`: not peaceful; a spawner by `checkMobSpawnRules`; else at
    /// the surface by the moon in a swamp, or low in a slime chunk one time in 10.
    fn check_slime_spawn_rules(&mut self, type_id: &str, reason: SpawnReason, pos: Pos) -> bool {
        if self.difficulty_id() == 0 {
            return false;
        }
        if is_spawner(reason) {
            return self.check_mob_spawn_rules(type_id, reason, pos);
        }
        if self.biome_is(pos, "minecraft:allows_surface_slime_spawns", "where slimes spawn") && pos.y > 50 && pos.y < 70 {
            self.chance(pos, "a slime spawns at the surface by chance");
            // `SURFACE_SLIME_SPAWN_CHANCE`: the overworld's `moon` timeline makes it half the
            // moon's brightness.
            let moon = self.dimension() == crate::Dimension::Overworld;
            let surface_slime_spawn_chance = if moon { self.moon_brightness() * 0.5 } else { 0.0 };
            // RANDOM: `random.nextFloat() < surfaceSlimeSpawnChance`, then
            // `getMaxLocalRawBrightness(pos) <= random.nextInt(8)`: the level's generator.
            if self.random.next_float() < surface_slime_spawn_chance {
                let brightness = self.max_local_raw_brightness(pos);
                if brightness <= self.random.next_int(8) {
                    return self.check_mob_spawn_rules(type_id, reason, pos);
                }
            }
        }
        let slime_chunk = self.is_slime_chunk(pos);
        // RANDOM: `random.nextInt(10) == 0`: the level's generator.
        let drawn = self.random.next_int(10) == 0;
        if slime_chunk && pos.y < 40 {
            self.chance(pos, "a slime spawns in a slime chunk one time in 10");
            if drawn {
                return self.check_mob_spawn_rules(type_id, reason, pos);
            }
        }
        false
    }

    /// Whether `pos` is in a slime chunk: `WorldgenRandom.seedSlimeChunk(x, z, seed, 987234911)`'s
    /// `nextInt(10) == 0`, by the simulator's world seed.
    fn is_slime_chunk(&self, pos: Pos) -> bool {
        let (x, z) = (pos.x >> 4, pos.z >> 4);
        // The game multiplies in `int` but for `z * z * 4392871L`.
        let seed = self
            .world_seed
            .wrapping_add(x.wrapping_mul(x).wrapping_mul(4987142) as i64)
            .wrapping_add(x.wrapping_mul(5947611) as i64)
            .wrapping_add((z.wrapping_mul(z) as i64).wrapping_mul(4392871))
            .wrapping_add(z.wrapping_mul(389711) as i64)
            ^ 987234911;
        crate::random::LegacyRandom::new(seed).next_int(10) == 0
    }

    /// `Monster.checkColdVariantSpawnRules`: the monster rules and, unless a spawner or in an ice
    /// cave, the sky in sight from the top of any powder snow above.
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

    /// `Strider.checkStriderSpawnRules`: air above the lava it is in.
    fn check_strider_spawn_rules(&self, pos: Pos) -> bool {
        let mut check_pos = pos.above();
        while self.fluid_at(check_pos).is_some_and(|f| f.kind == FluidKind::Lava) {
            check_pos = check_pos.above();
        }
        self.is_air(self.get(check_pos))
    }

    /// `Turtle.checkTurtleSpawnRules`: under 4 above sea level, on `#sand`
    /// (`TurtleEggBlock.onSand`), bright enough.
    fn check_turtle_spawn_rules(&self, pos: Pos) -> bool {
        pos.y < self.dimension_type().sea_level + 4 && self.below_has_tag(pos, "minecraft:sand") && self.is_bright_enough_to_spawn(pos)
    }
}
