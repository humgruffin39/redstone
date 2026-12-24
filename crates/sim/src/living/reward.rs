use crate::Sim;
use crate::living::Slot;
use crate::mob::kinds::ChickenExt;

/// `Mob.xpReward` as the type's constructor sets it, for an adult.
fn xp_reward(sim: &Sim, i: usize, id: &str) -> i32 {
    match id.trim_start_matches("minecraft:") {
        "wither" => 50,
        "piglin_brute" | "ravager" => 20,
        "blaze" | "breeze" | "evoker" | "guardian" | "elder_guardian" => 10,
        "endermite" | "vex" => 3,
        "creaking" => 0,
        "ghast" | "phantom" | "shulker" | "hoglin" | "piglin" | "zoglin" | "illusioner" | "warden" => 5,
        "slime" | "magma_cube" => sim.mob_kind(i).cube_size(sim, i).unwrap_or(1),
        _ if sim.entity_is_class(i, "Monster") => 5,
        _ => 0,
    }
}

impl Sim {
    pub(crate) fn experience_reward(&mut self, i: usize, killer: Option<usize>) -> i32 {
        let base = self.base_experience_reward(i);
        match killer {
            Some(k) => self.ench_mob_experience(k, i, base),
            None => base,
        }
    }

    fn base_experience_reward(&mut self, i: usize) -> i32 {
        if let Some(p) = self.player_state(i) {
            let level = p.experience.level;
            return if !self.rule_on("keep_inventory", false) && !self.is_spectator(i) {
                (level * 7).min(100)
            } else {
                0
            };
        }
        if !self.is_mob(i) {
            return 0;
        }
        let id = self.entity_type_id(i);
        let baby = self.living(i).is_baby();
        let pos = self.entities[i].block_pos();
        match id.as_str() {
            "minecraft:chicken" if self.mob_ext::<ChickenExt>(i).is_some_and(|c| c.chicken_jockey) => return 10,
            "minecraft:sulfur_cube" => {
                if baby {
                    return 0;
                }
                let n = 1 + self.entities[i].random.next_int(2);
                self.chance(pos, "how much experience a sulfur cube drops is drawn by chance");
                return n;
            }
            // The 3 of a baby hoglin comes from `Hoglin.ageBoundaryReached`.
            "minecraft:hoglin" => return if baby { 3 } else { 5 },
            "minecraft:piglin" => return 5,
            _ => {}
        }
        let is = |c: &str| self.entity_is_class(i, c);
        if is("Animal") || is("AgeableWaterCreature") || is("WaterAnimal") {
            let n = 1 + self.entities[i].random.next_int(3);
            self.chance(pos, "how much experience an animal drops is drawn by chance");
            return n;
        }
        let mut reward = xp_reward(self, i, &id);
        if baby && is("Zombie") {
            reward = (reward as f32 * 2.5) as i32;
        }
        if reward > 0 {
            for slot in Slot::ALL {
                if slot == Slot::Saddle {
                    continue;
                }
                let worn = self.living(i).item(slot).is_some_and(|s| s.count > 0);
                if worn && self.mob(i).drop_chances[slot as usize] <= 1.0 {
                    reward += 1 + self.entities[i].random.next_int(3);
                    self.chance(pos, "the experience a mob's equipment adds is drawn by chance");
                }
            }
        }
        reward
    }

    pub(crate) fn should_drop_experience(&self, i: usize) -> bool {
        let id = self.entity_type_id(i);
        if id == "minecraft:tadpole" {
            return false;
        }
        if id == "minecraft:hoglin" || self.entity_is_class(i, "Monster") {
            return true;
        }
        !self.living(i).is_baby()
    }
}
