//! `AgeableMob`, `Animal`, `TamableAnimal`, `Monster` and `NeutralMob`: what each class adds to
//! `Mob`, for the kinds whose classes include them.

use crate::Sim;
use crate::dimension::LightTest;
use crate::entity::EntityKind;
use crate::living::Slot;

use rdk_core::Pos;

/// The types implementing `NeutralMob`.
const NEUTRAL: &[&str] = &[
    "minecraft:bee",
    "minecraft:enderman",
    "minecraft:iron_golem",
    "minecraft:polar_bear",
    "minecraft:wolf",
    "minecraft:zombified_piglin",
];

/// Whether type `id` implements `NeutralMob`.
pub fn is_neutral_mob(id: &str) -> bool {
    NEUTRAL.contains(&id)
}

impl Sim {
    /// `ServerLevel.getCurrentDifficultyAt(pos).getEffectiveDifficulty()`.
    pub fn effective_difficulty(&self, pos: Pos) -> f32 {
        self.current_difficulty_at(pos).effective
    }

    /// `DifficultyInstance.getSpecialMultiplier` at `pos`.
    pub fn special_multiplier(&self, pos: Pos) -> f32 {
        self.current_difficulty_at(pos).special_multiplier()
    }

    /// `AgeableMob.aiStep` after `Mob.aiStep`: the particles of forced growth and of a locked
    /// age, whose places are drawn, and growing up (or the breeding cooldown running out).
    pub(crate) fn ageable_ai_step(&mut self, i: usize) {
        let m = self.mob(i);
        if m.forced_age_timer > 0 {
            if m.forced_age_timer % 4 == 0 {
                // RANDOM: `getRandomX(1.0)`, `getRandomY()`, `getRandomZ(1.0)` for the particle.
                self.random_xyz(i, 1.0);
            }
            self.mob_mut(i).forced_age_timer -= 1;
        }
        if self.is_alive(i) {
            let m = self.mob(i);
            let age = m.age;
            if m.is_baby() && !m.age_locked {
                self.mob_set_age(i, age + 1);
            } else if age > 0 {
                self.mob_set_age(i, age - 1);
            }
        }
        // `makeAgeLockedParticle`.
        let t = self.mob(i).age_lock_particle_timer;
        if t > 0 {
            if t % 2 == 0 {
                // RANDOM: `getRandomX(1.0)`, `getRandomY(0.2)`, `getRandomZ(1.0)`.
                self.random_xyz(i, 1.0);
            }
            self.mob_mut(i).age_lock_particle_timer -= 1;
        }
    }

    /// `AgeableMob.setAge`: crossing zero turns a baby into an adult or back, which changes its
    /// size.
    pub fn mob_set_age(&mut self, i: usize, age: i32) {
        let old = self.mob(i).age;
        let size = self.entities[i].size();
        self.mob_mut(i).age = age;
        if (old < 0) != (age < 0) {
            // `onSyncedDataUpdated` of the baby flag.
            super::kinds::fish::refresh_dimensions(self, i, size);
            // `ageBoundaryReached`: a grown mob too big for its boat gets off.
            let boat = self.entities[i].vehicle.and_then(|v| self.index_of(v));
            let kind = self.mob_kind(i);
            if age >= 0
                && kind.leaves_boat_when_grown()
                && let Some(b) = boat
                && matches!(self.entities[b].kind, EntityKind::Boat(_))
                && self.entities[i].size().0 >= self.entities[b].size().0
            {
                self.entity_stop_riding(i);
            }
            // The type's own `ageBoundaryReached`.
            kind.age_boundary_reached(self, i);
        }
    }

    /// `AgeableMob.setBaby`.
    pub fn mob_set_baby(&mut self, i: usize, baby: bool) {
        if !self.mob_kind(i).can_be_a_baby() {
            return;
        }
        let start = self.mob_kind(i).baby_start_age();
        self.mob_set_age(i, if baby { start } else { 0 });
    }

    /// `Animal.aiStep` after `AgeableMob.aiStep`: love runs out, with a heart now and then whose
    /// speed and place are drawn.
    pub(crate) fn animal_ai_step(&mut self, i: usize) {
        if self.mob(i).age != 0 {
            self.mob_mut(i).in_love = 0;
        }
        if self.mob(i).in_love > 0 {
            self.mob_mut(i).in_love -= 1;
            if self.mob(i).in_love % 10 == 0 {
                let r = &mut self.entities[i].random;
                // RANDOM: `this.random.nextGaussian() * 0.02` three times, then
                // `getRandomX(1.0)`, `getRandomY()`, `getRandomZ(1.0)`.
                r.next_gaussian();
                r.next_gaussian();
                r.next_gaussian();
                self.random_xyz(i, 1.0);
            }
        }
    }

    /// `Animal.isInLove`.
    pub fn animal_in_love(&self, i: usize) -> bool {
        self.mob(i).in_love > 0
    }

    /// `Animal.setInLove(player)`.
    pub fn animal_set_in_love(&mut self, i: usize, player: Option<usize>) {
        let cause = player.map(|j| self.entities[j].uid);
        let m = self.mob_mut(i);
        m.in_love = 600;
        if cause.is_some() {
            m.love_cause = cause;
        }
    }

    /// `canMate` of animal `i`, by its type.
    pub fn animal_can_mate(&self, i: usize, partner: usize) -> bool {
        self.mob_kind(i).can_mate(self, i, partner)
    }

    /// `Animal.canMate`.
    pub fn animal_can_mate_default(&self, i: usize, partner: usize) -> bool {
        partner != i && self.same_class(i, partner) && self.animal_in_love(i) && self.animal_in_love(partner)
    }

    /// `Animal.spawnChildFromBreeding`: the type's offspring as a baby where this parent stands,
    /// then `finalizeSpawnChildFromBreeding`: both parents wait 6000 ticks, and an experience orb
    /// worth a drawn amount drops.
    pub fn animal_spawn_child(&mut self, i: usize, partner: usize) {
        let kind = self.mob_kind(i);
        if kind.spawn_child_from_breeding(self, i, partner) {
            return;
        }
        let Some(c) = kind.breed_offspring(self, i, partner) else { return };
        self.mob_set_baby(c, true);
        // `snapTo(x, y, z, 0, 0)`.
        let at = self.entities[i].pos;
        self.set_entity_pos(c, at);
        self.entities[c].old_pos = at;
        let l = self.living_mut(c);
        l.y_rot = 0.0;
        l.x_rot = 0.0;
        l.y_rot_o = 0.0;
        l.x_rot_o = 0.0;
        let child_uid = self.entities[c].uid;
        self.animal_finalize_spawn_child_from_breeding(i, partner);
        // `addFreshEntityWithPassengers(offspring)` comes after the orb: the child goes last.
        if let Some(k) = self.index_of(child_uid) {
            let e = self.entities.remove(k);
            self.entities.push(e);
        }
    }

    /// `ANIMALS_BRED` of the player that fed one of the parents.
    pub(crate) fn award_animals_bred(&mut self, i: usize, partner: usize) {
        let here = |sim: &Sim, k: usize| sim.mob(k).love_cause.and_then(|u| sim.index_of(u));
        if let Some(k) = here(self, i).or_else(|| here(self, partner)) {
            self.award_custom(k, "animals_bred", 1);
        }
    }

    /// `Animal.finalizeSpawnChildFromBreeding`: both parents wait 6000 ticks and forget their
    /// love, and an experience orb worth a drawn amount drops where this parent stands.
    pub fn animal_finalize_spawn_child_from_breeding(&mut self, i: usize, partner: usize) {
        self.award_animals_bred(i, partner);
        self.mob_set_age(i, 6000);
        self.mob_set_age(partner, 6000);
        self.mob_mut(i).in_love = 0;
        self.mob_mut(partner).in_love = 0;
        if self.rule_on("mob_drops", true) {
            // RANDOM: `this.getRandom().nextInt(7) + 1` for the orb.
            let xp = self.entities[i].random.next_int(7) + 1;
            let at = self.entities[i].pos;
            self.new_orb(at, [0.0; 3], xp);
        }
        let p = self.entities[i].block_pos();
        self.chance(p, "breeding drops experience worth an amount drawn by chance");
    }

    /// A player (`player`, an entity id) uses (right-clicks) the mob `uid` with the item in
    /// `hand`, as `Player.interactOn` runs `Mob.interact` and then the type's `mobInteract`.
    /// Name tags, a spawn egg of its type, leads and shears come first. Returns whether the
    /// click was used.
    pub fn interact_mob(&mut self, uid: u64, player: u64, hand: Slot) -> bool {
        let (Some(i), Some(p)) = (self.index_of(uid), self.index_of(player)) else { return false };
        if !self.is_mob(i) || !self.is_alive(i) || self.player_state(p).is_none_or(|s| s.spectator) {
            return false;
        }
        if matches!(self.living(i).type_id(), "minecraft:zombie_horse" | "minecraft:camel_husk") {
            // `ZombieHorse.interact` and `CamelHusk.interact`: any click keeps it.
            self.mob_mut(i).persistent = true;
        }
        let at = self.entities[i].pos;
        // `checkAndHandleImportantInteractions`, then `Entity.interact`.
        let mut used = self.name_tag_click(i, p, hand) || self.spawn_offspring_from_egg(i, p, hand);
        if !used {
            if self.leash_interact(i, p, hand) {
                return true;
            }
            let kind = self.mob_kind(i);
            used = kind.mob_interact(self, i, p, hand);
        }
        if used {
            // `gameEvent(GameEvent.ENTITY_INTERACT, player)` where the mob is (or was, if the
            // click took it away).
            let at = self.index_of(uid).map_or(at, |i| self.entities[i].pos);
            let ctx = crate::vibration::Context::of(Some(crate::vibration::Source::Entity(player)), None);
            self.game_event(crate::vibration::GameEvent::EntityInteract, at, ctx);
        }
        used
    }

    /// `Animal.mobInteract`: food makes an adult fall in love or a baby grow; otherwise
    /// `Mob.mobInteract`, which passes.
    pub fn animal_mob_interact(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        let Some(st) = self.living(player).item(hand).cloned() else { return false };
        if !self.entity_is_class(i, "Animal") || !self.animal_is_food(i, &st) {
            return false;
        }
        let age = self.mob(i).age;
        if age == 0 && self.mob_kind(i).can_fall_in_love(self, i) {
            self.mob_kind(i).use_player_item(self, i, player, hand);
            self.animal_set_in_love(i, Some(player));
            self.mob_kind(i).play_eating_sound(self, i);
            return true;
        }
        if self.mob(i).is_baby() && !self.mob(i).age_locked {
            self.mob_kind(i).use_player_item(self, i, player, hand);
            // `getSpeedUpSecondsWhenFeeding(-age)`.
            let secs = ((-age / 20) as f32 * 0.1) as i32;
            self.mob_age_up(i, secs, true);
            self.mob_kind(i).play_eating_sound(self, i);
            return true;
        }
        self.ageable_mob_interact(i, player, hand)
    }

    /// `AgeableMob.mobInteract`: a golden dandelion on a baby that may be age locked (and has
    /// not just been) locks its age, or unlocks it, from the start of babyhood.
    pub fn ageable_mob_interact(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        let golden = self.living(player).item(hand).is_some_and(|s| s.item == "minecraft:golden_dandelion");
        let m = self.mob(i);
        if !golden
            || !m.is_baby()
            || m.age_lock_particle_timer != 0
            || self.entity_type_is(i, "minecraft:cannot_be_age_locked")
        {
            return false;
        }
        // `setAgeLockedData`: flip, back to `getBabyStartAge`, and the particles' timer.
        let locked = !m.age_locked;
        self.mob_mut(i).age_locked = locked;
        let start = self.mob_kind(i).baby_start_age();
        self.mob_set_age(i, start);
        self.mob_mut(i).age_lock_particle_timer = 40;
        // `itemInHand.consume(1, player)`.
        self.mob_kind(i).use_player_item(self, i, player, hand);
        if locked {
            self.mob_mut(i).persistent = true;
        }
        true
    }

    /// `Mob.usePlayerItem`: one of the item in the player's hand is used up, unless the player
    /// is creative, and leaves its use remainder.
    pub fn use_player_item(&mut self, player: usize, hand: Slot) {
        if self.player_state(player).is_some_and(|s| s.creative) {
            return;
        }
        let l = self.living_mut(player);
        let Some(st) = l.equipment[hand as usize].as_mut() else { return };
        let used = st.clone();
        st.count = st.count.saturating_sub(1);
        if st.count == 0 {
            l.equipment[hand as usize] = None;
        }
        self.convert_into_remainder(player, hand, &used);
    }

    /// A click with shears on `Shearable` mob `i` (its `mobInteract`): one that is ready is
    /// sheared, with a `shear` game event, and the shears wear by one. Returns whether it was.
    pub(crate) fn player_shears_mob(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        let shears = self.living(player).item(hand).filter(|s| s.item == "minecraft:shears").cloned();
        if shears.is_none() {
            return false;
        }
        let (uid, by) = (self.entities[i].uid, self.entities[player].uid);
        if !self.shear_mob(uid, Some(by), shears.as_ref()) {
            return false;
        }
        if let Some(p) = self.index_of(by) {
            self.player_hurt_held(p, hand, 1);
        }
        true
    }

    /// `itemStack.hurtAndBreak(amount, player, hand)`, which a creative player's items ignore.
    pub(crate) fn player_hurt_held(&mut self, player: usize, hand: Slot, amount: i32) {
        if !self.is_creative(player) {
            self.mob_hurt_equipment(player, hand, amount);
        }
    }

    /// `NameTagItem.interactLivingEntity`: a tag with a name on it names the mob, which then never
    /// despawns, and is used up.
    fn name_tag_click(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        let Some(tag) = self.living(player).item(hand).filter(|s| s.item == "minecraft:name_tag") else { return false };
        let Some(name) = super::equipment::components(tag).remove("minecraft:custom_name") else { return false };
        self.mob_set_custom_name(i, &name);
        self.mob_mut(i).persistent = true;
        self.player_consume(player, hand, 1);
        true
    }

    /// `SpawnEggItem.spawnOffspringFromSpawnEgg`: an egg of the mob's own type makes a baby of
    /// it (`getBreedOffspring` with itself) where it stands, and is used up.
    fn spawn_offspring_from_egg(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        let Some(egg) = self.living(player).item(hand).cloned() else { return false };
        let id = self.living(i).type_id();
        if self.spawn_egg_type(&egg).as_deref() != Some(id) {
            return false;
        }
        let (uid, by) = (self.entities[i].uid, self.entities[player].uid);
        let at = self.entities[i].pos;
        let made = if self.entity_is_class(i, "AgeableMob") {
            self.mob_kind(i).breed_offspring(self, i, i).map(|c| self.entities[c].uid)
        } else {
            self.summon_mob(id, at, &super::MobOptions { reason: None, ..Default::default() })
        };
        let Some(baby) = made else { return false };
        let Some(c) = self.index_of(baby) else { return false };
        self.mob_kind(c).set_baby(self, c, true);
        if !self.living(c).is_baby() {
            self.remove_entity(c);
            return false;
        }
        self.set_entity_pos(c, at);
        self.entities[c].old_pos = at;
        let l = self.living_mut(c);
        l.y_rot = 0.0;
        l.x_rot = 0.0;
        l.y_rot_o = 0.0;
        l.x_rot_o = 0.0;
        self.apply_item_components(c, &egg);
        if let Some(p) = self.index_of(by) {
            self.player_consume(p, hand, 1);
        }
        if let (Some(i), Some(c), Some(p)) = (self.index_of(uid), self.index_of(baby), self.index_of(by)) {
            self.mob_kind(i).offspring_from_egg(self, i, p, c);
        }
        true
    }

    /// `Mob.canShearEquipment` and `attemptToShearEquipment`: the first piece of its equipment
    /// that shears may take drops at its passenger's seat.
    pub(crate) fn shears_take_equipment(&mut self, i: usize, player: usize, hand: Slot) -> bool {
        if self.living(player).item(hand).is_none_or(|s| s.item != "minecraft:shears") {
            return false;
        }
        // `canShearEquipment`: with nobody on it; a wolf's by its owner; a villager's never.
        let can = if self.entity_is_class(i, "AbstractVillager") {
            false
        } else if self.living(i).type_id() == "minecraft:wolf" {
            self.tamable_is_owned_by(i, player)
        } else {
            self.entities[i].passengers.is_empty()
        };
        if !can || self.player_state(player).is_some_and(|p| p.crouching) {
            return false;
        }
        // Only the body and the saddle hold what `Equippable.canBeSheared` lets go, and only a
        // piece in the slot it is made for comes off.
        for slot in [Slot::Body, Slot::Saddle] {
            let Some(st) = self.living(i).item(slot).cloned() else { continue };
            let sheared = if st.item == "minecraft:wolf_armor" {
                slot == Slot::Body
            } else {
                super::kinds::mount_equippable_slot(self, &st) == Some(slot)
            };
            if !sheared || self.ench_has(&st, "minecraft:prevent_armor_change") && !self.is_creative(player) {
                continue;
            }
            self.player_hurt_held(player, hand, 1);
            let seat = self.passenger_attachment_average(i);
            self.mob_set_item_slot(i, slot, None);
            let at = self.entities[i].pos;
            let by = Some(crate::vibration::Source::Entity(self.entities[player].uid));
            self.game_event(crate::vibration::GameEvent::Shear, at, crate::vibration::Context::of(by, None));
            if !self.is_broken(&st) {
                self.spawn_item([at[0] + seat[0], at[1] + seat[1], at[2] + seat[2]], st, 10);
            }
            return true;
        }
        false
    }

    /// `AgeableMob.ageUp(seconds, forced)`.
    pub fn mob_age_up(&mut self, i: usize, seconds: i32, forced: bool) {
        let old = self.mob(i).age;
        let age = (old + seconds * 20).min(0);
        self.mob_set_age(i, age);
        if forced {
            let m = self.mob_mut(i);
            m.forced_age += age - old;
            if m.forced_age_timer == 0 {
                m.forced_age_timer = 40;
            }
        }
        if self.mob(i).age == 0 {
            let f = self.mob(i).forced_age;
            self.mob_set_age(i, f);
        }
    }

    /// `Animal.isFood` of mob `i`.
    pub fn animal_is_food(&self, i: usize, stack: &crate::world::Stack) -> bool {
        self.mob_kind(i).is_food_of(self, i, stack)
    }

    /// `TamableAnimal.isTame`.
    pub fn is_tame(&self, i: usize) -> bool {
        self.mob(i).owner.is_some()
    }

    /// `TamableAnimal.getOwner`, as an index.
    pub fn mob_owner(&self, i: usize) -> Option<usize> {
        self.mob(i).owner.and_then(|u| self.index_of(u))
    }

    /// `TamableAnimal.isOrderedToSit`.
    pub fn is_ordered_to_sit(&self, i: usize) -> bool {
        self.mob(i).ordered_to_sit
    }

    /// `TamableAnimal.setInSittingPose`.
    pub fn set_in_sitting_pose(&mut self, i: usize, sitting: bool) {
        self.mob_mut(i).sitting = sitting;
    }

    /// `NeutralMob.isAngry`.
    pub fn neutral_is_angry(&self, i: usize) -> bool {
        let end = self.mob(i).anger_end_time;
        end > 0 && end - self.time as i64 > 0
    }

    /// `NeutralMob.setTimeToRemainAngry`.
    pub fn neutral_set_time_to_remain_angry(&mut self, i: usize, ticks: i64) {
        let t = self.time as i64;
        self.mob_mut(i).anger_end_time = t + ticks;
    }

    /// `NeutralMob.stopBeingAngry`.
    pub fn neutral_stop_being_angry(&mut self, i: usize) {
        self.living_mut(i).last_hurt_by_mob = None;
        let m = self.mob_mut(i);
        m.anger_target = None;
        m.target = None;
        m.anger_end_time = -1;
    }

    /// `ServerPlayer.tellNeutralMobsThatIDied` and `NeutralMob.playerDied`: with
    /// `forgive_dead_players`, those near that were angry with player `i` calm down.
    pub(crate) fn tell_neutral_mobs_player_died(&mut self, i: usize) {
        if !self.rule_on("forgive_dead_players", true) {
            return;
        }
        let uid = self.entities[i].uid;
        let p = self.entities[i].block_pos();
        let [x, y, z] = [p.x as f64, p.y as f64, p.z as f64];
        let area = [x - 32.0, y - 10.0, z - 32.0, x + 33.0, y + 11.0, z + 33.0];
        for j in self.entities_in(&area, |_| true) {
            if self.is_mob(j) && is_neutral_mob(self.living(j).type_id()) && self.mob(j).anger_target == Some(uid) {
                self.neutral_stop_being_angry(j);
            }
        }
    }

    /// `NeutralMob.isAngryAtAllPlayers`.
    pub fn neutral_angry_at_all_players(&self, i: usize) -> bool {
        self.rule_on("universal_anger", false) && self.neutral_is_angry(i) && self.mob(i).anger_target.is_none()
    }

    /// `NeutralMob.isValidPlayerTarget`.
    fn valid_player_target(&self, j: usize) -> bool {
        self.is_player(j) && !self.is_creative(j) && !self.is_spectator(j) && self.difficulty_id() != 0
    }

    /// `NeutralMob.isAngryAt`.
    pub fn neutral_angry_at(&self, i: usize, j: usize) -> bool {
        if !self.can_attack(i, j) {
            return false;
        }
        if self.valid_player_target(j) && self.neutral_angry_at_all_players(i) {
            return true;
        }
        self.mob(i).anger_target == Some(self.entities[j].uid)
    }

    /// `NeutralMob.updatePersistentAnger`.
    pub fn neutral_update_persistent_anger(&mut self, i: usize, stay_angry_if_target_present: bool) {
        let previous = self.mob(i).target.and_then(|u| self.entities.iter().position(|e| e.uid == u));
        let anger_target = self.mob(i).anger_target;
        if let Some(p) = previous
            && self.is_living(p)
            && self.living(p).dead_or_dying()
            && anger_target == Some(self.entities[p].uid)
            && self.is_mob(p)
        {
            self.neutral_stop_being_angry(i);
            return;
        }
        let target = self.mob_target(i);
        if let Some(t) = target {
            let uid = self.entities[t].uid;
            let new_target = anger_target != Some(uid);
            if new_target {
                self.mob_mut(i).anger_target = Some(uid);
            }
            if new_target || stay_angry_if_target_present {
                let kind = self.mob_kind(i);
                kind.start_persistent_anger_timer(self, i);
            }
        }
        if anger_target.is_some()
            && !self.neutral_is_angry(i)
            && (target.is_none_or(|t| !self.valid_player_target(t)) || !stay_angry_if_target_present)
        {
            self.neutral_stop_being_angry(i);
        }
        if let Some(j) = anger_target.and_then(|u| self.met(u))
            && self.is_player(j)
            && (self.is_creative(j) || self.is_spectator(j) || self.difficulty_id() == 0)
        {
            self.neutral_stop_being_angry(i);
        }
    }

    /// `Monster.isDarkEnoughToSpawn`: sky light under a draw, block light within the dimension's
    /// limit, then the raw brightness under its monster spawn light test (overworld: uniform 0
    /// to 7).
    pub fn monster_dark_enough_to_spawn(&mut self, pos: Pos) -> bool {
        // RANDOM: `level.getBrightness(LightLayer.SKY, pos) > random.nextInt(32)`.
        if self.sky_light(pos) > self.random.next_int(32) {
            return false;
        }
        let limit = self.dimension_type().monster_spawn_block_light_limit;
        if limit < 15 && self.block_light(pos) > limit {
            return false;
        }
        // `isThundering() ? getMaxLocalRawBrightness(pos, 10) : getMaxLocalRawBrightness(pos)`.
        let br = if self.is_thundering() { self.raw_brightness(pos, 10) } else { self.light_magic_brightness(pos) };
        // RANDOM: `dimensionType.monsterSpawnLightTest().sample(random)`: a `UniformInt` draws, a
        // `ConstantInt` does not.
        br <= match self.dimension_type().monster_spawn_light_test {
            LightTest::Uniform(min, max) => self.random.next_int_between(min, max),
            LightTest::Constant(n) => n,
        }
    }

    fn light_magic_brightness(&self, pos: Pos) -> i32 {
        self.raw_brightness(pos, self.sky_darken())
    }
}
