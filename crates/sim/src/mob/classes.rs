//! `AgeableMob`, `Animal`, `TamableAnimal`, `Monster` and `NeutralMob`: what each class adds to
//! `Mob`, for the kinds whose classes include them.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::Slot;
use crate::world::Stack;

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

/// `DimensionType.MOON_BRIGHTNESS_PER_PHASE`.
const MOON_BRIGHTNESS_PER_PHASE: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];

impl Sim {
    /// `ServerLevel.getCurrentDifficultyAt(pos).getEffectiveDifficulty()`: `DifficultyInstance`
    /// from the overworld clock and the moon phase the `moon` timeline holds (phase `n` from tick
    /// `24000 * n` of an eight-day period). The chunk's inhabited time is not kept, so it counts
    /// as zero.
    pub fn effective_difficulty(&mut self, pos: Pos) -> f32 {
        let base = self.difficulty_id();
        if base == 0 {
            return 0.0;
        }
        self.note(pos, "the chunk's inhabited time, which raises the local difficulty, is taken as zero");
        let clock = self.clock();
        let hard = base == 3;
        let mut scale = 0.75f32;
        let global = ((clock as f32 + -72000.0) / 1440000.0).clamp(0.0, 1.0) * 0.25;
        scale += global;
        let mut local = 0.0f32;
        local += (0.0f32 / 3600000.0).clamp(0.0, 1.0) * if hard { 1.0 } else { 0.75 };
        let phase = (clock.rem_euclid(24000 * 8) / 24000) as usize;
        let moon = MOON_BRIGHTNESS_PER_PHASE[phase];
        local += (moon * 0.25).clamp(0.0, global);
        if base == 1 {
            local *= 0.5;
        }
        scale += local;
        base as f32 * scale
    }

    /// `DifficultyInstance.getSpecialMultiplier` at `pos`.
    pub fn special_multiplier(&mut self, pos: Pos) -> f32 {
        let e = self.effective_difficulty(pos);
        if e < 2.0 {
            0.0
        } else if e > 4.0 {
            1.0
        } else {
            (e - 2.0) / 2.0
        }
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

    /// `Animal.finalizeSpawnChildFromBreeding`: both parents wait 6000 ticks and forget their
    /// love, and an experience orb worth a drawn amount drops where this parent stands.
    pub fn animal_finalize_spawn_child_from_breeding(&mut self, i: usize, partner: usize) {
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
    /// Leads, name tags and spawn eggs are not checked first. Returns whether the click was
    /// used.
    pub fn interact_mob(&mut self, uid: u64, player: u64, hand: Slot) -> bool {
        let (Some(i), Some(p)) = (self.index_of(uid), self.index_of(player)) else { return false };
        if !self.is_mob(i) || !self.is_alive(i) || self.player_state(p).is_none_or(|s| s.spectator) {
            return false;
        }
        let at = self.entities[i].pos;
        let kind = self.mob_kind(i);
        let used = kind.mob_interact(self, i, p, hand);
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
    /// is creative. Use remainders (a bowl, a bottle) are not given back.
    pub fn use_player_item(&mut self, player: usize, hand: Slot) {
        if self.player_state(player).is_some_and(|s| s.creative) {
            return;
        }
        let l = self.living_mut(player);
        if let Some(st) = l.equipment[hand as usize].as_mut() {
            st.count = st.count.saturating_sub(1);
            if st.count == 0 {
                l.equipment[hand as usize] = None;
            }
        }
    }

    /// `player.setItemInHand(hand, ItemUtils.createFilledResult(held, player, filled))`: a
    /// creative player keeps what it holds; otherwise one is used up, and the filled item takes
    /// its place when it was the last. (Into the inventory otherwise, which is not simulated.)
    pub fn player_fill_held(&mut self, player: usize, hand: Slot, filled: Stack) {
        if self.player_state(player).is_some_and(|s| s.creative) {
            return;
        }
        let l = self.living_mut(player);
        let Some(st) = l.equipment[hand as usize].as_mut() else { return };
        st.count = st.count.saturating_sub(1);
        if st.count == 0 {
            l.equipment[hand as usize] = Some(filled);
        } else {
            let p = self.entities[player].block_pos();
            self.note(p, "a filled item goes into the player's inventory, which is not simulated");
        }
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
        if let Some(j) = anger_target.and_then(|u| self.index_of(u))
            && self.is_player(j)
            && (self.is_creative(j) || self.is_spectator(j) || self.difficulty_id() == 0)
        {
            self.neutral_stop_being_angry(i);
        }
    }

    /// `Monster.isDarkEnoughToSpawn`: sky light under a draw, block light, then the raw
    /// brightness under the dimension's monster spawn light test (overworld: uniform 0 to 7).
    pub fn monster_dark_enough_to_spawn(&mut self, pos: Pos) -> bool {
        // RANDOM: `level.getBrightness(LightLayer.SKY, pos) > random.nextInt(32)`.
        if self.sky_light(pos) > self.random.next_int(32) {
            return false;
        }
        // The overworld's `monsterSpawnBlockLightLimit` is 0.
        if self.block_light(pos) > 0 {
            return false;
        }
        // `isThundering() ? getMaxLocalRawBrightness(pos, 10) : getMaxLocalRawBrightness(pos)`.
        let br = if self.is_thundering() { self.raw_brightness(pos, 10) } else { self.light_magic_brightness(pos) };
        // RANDOM: `dimensionType.monsterSpawnLightTest().sample(random)`: `UniformInt.of(0, 7)`.
        br <= self.random.next_int_between(0, 7)
    }

    fn light_magic_brightness(&self, pos: Pos) -> i32 {
        self.raw_brightness(pos, self.sky_darken())
    }
}
