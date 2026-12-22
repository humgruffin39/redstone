//! `BeaconBlockEntity`: the beam it looks for ten blocks a tick, the levels of the pyramid under
//! it, and the effects it gives players; and what its menu sets.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::EffectInstance;
use crate::living::tables::EFFECTS;
use crate::menu::Kind;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// `BEACON_EFFECTS`, by the level that unlocks them.
const BY_LEVEL: [&[&str]; 4] = [
    &["minecraft:speed", "minecraft:haste"],
    &["minecraft:resistance", "minecraft:jump_boost"],
    &["minecraft:strength"],
    &["minecraft:regeneration"],
];

const PRIMARY: &str = "primary_effect";
const SECONDARY: &str = "secondary_effect";

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Beacon {
    levels: i32,
    last_check_y: i32,
    /// Whether `checkingBeamSections` and `beamSections` have any section.
    checking: bool,
    beam: bool,
}

/// `getRequiredLevelsFor`.
fn required_levels(effect: Option<&str>) -> i32 {
    let Some(effect) = effect else { return 0 };
    BY_LEVEL.iter().position(|l| l.contains(&effect)).map_or(i32::MAX, |n| n as i32 + 1)
}

/// `validateEffects`.
fn valid_effects(primary: Option<&str>, secondary: Option<&str>, levels: i32) -> bool {
    let (first, second) = (required_levels(primary), required_levels(secondary));
    !(secondary.is_some() && levels < 4)
        && first <= levels
        && second <= levels
        && first < 4
        && (second == 0 || second >= 4 || primary == secondary)
}

impl Sim {
    /// `BeaconBlockEntity.tick`.
    pub(crate) fn beacon_tick(&mut self, pos: Pos) {
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return };
        let mut b = self.beacons.get(&uid).copied().unwrap_or_default();
        if b.last_check_y < pos.y {
            b.checking = false;
            b.last_check_y = pos.y - 1;
        }
        let top = self.heightmap_world_surface(pos.x, pos.z);
        for _ in 0..10 {
            let y = b.last_check_y + 1;
            if y > top {
                break;
            }
            let s = self.get(Pos::new(pos.x, y, pos.z));
            let info = self.p.info(s);
            if ["BeaconBlock", "StainedGlassBlock", "StainedGlassPaneBlock"].iter().any(|c| info.is_a(c)) {
                b.checking = true;
            } else if !b.checking || self.p.data.state(s).dampening >= 15 && info.id != "minecraft:bedrock" {
                b.checking = false;
                b.last_check_y = top;
                break;
            }
            b.last_check_y += 1;
        }
        if self.game_time() % 80 == 0 && b.beam {
            b.levels = self.beacon_base(pos);
            if b.levels > 0 {
                self.beacon_apply(pos, b.levels);
            }
        }
        if b.last_check_y >= top {
            b.last_check_y = self.min_y() - 1;
            b.beam = b.checking;
        }
        self.beacons.insert(uid, b);
    }

    /// `updateBase`: how many whole layers of base blocks lie under it, at most four.
    fn beacon_base(&self, pos: Pos) -> i32 {
        let layer = |step: i32| {
            pos.y - step >= self.min_y()
                && (-step..=step).all(|x| {
                    (-step..=step).all(|z| {
                        let s = self.get(Pos::new(pos.x + x, pos.y - step, pos.z + z));
                        self.has_tag_of(s, "minecraft:beacon_base_blocks")
                    })
                })
        };
        (1..=4).take_while(|&step| layer(step)).count() as i32
    }

    fn beacon_effect(&self, pos: Pos, key: &str) -> Option<&'static str> {
        match self.be_tag(pos, key) {
            Some(Nbt::String(id)) => BY_LEVEL.iter().flat_map(|l| l.iter()).find(|e| **e == id).copied(),
            _ => None,
        }
    }

    /// `applyEffects`.
    fn beacon_apply(&mut self, pos: Pos, levels: i32) {
        let Some(primary) = self.beacon_effect(pos, PRIMARY) else { return };
        let secondary = self.beacon_effect(pos, SECONDARY);
        let range = f64::from(levels * 10 + 10);
        let amplifier = i32::from(levels >= 4 && secondary == Some(primary));
        let duration = (9 + levels * 2) * 20;
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        // `expandTowards(0.0, level.getHeight(), 0.0)`.
        let top = y + 1.0 + range + f64::from(self.dimension_type().height);
        let area = [x - range, y - range, z - range, x + 1.0 + range, top, z + 1.0 + range];
        let players = self.entities_in(&area, |e| matches!(&e.kind, EntityKind::Living(l) if l.player.is_some()));
        let mut give = |effect: &str, amplifier: i32| {
            let Some(id) = EFFECTS.iter().find(|e| e.id == effect).map(|e| e.id) else { return };
            for &j in &players {
                let e = EffectInstance { ambient: true, ..EffectInstance::new(id, duration, amplifier) };
                self.living_add_effect(j, e);
            }
        };
        give(primary, amplifier);
        if let Some(second) = secondary.filter(|&s| levels >= 4 && s != primary) {
            give(second, 0);
        }
    }

    /// The levels of the beacon at `pos`, as its last look at its pyramid found them.
    pub fn beacon_levels(&self, pos: Pos) -> i32 {
        self.bes.get(pos).and_then(|b| self.beacons.get(&b.uid)).map_or(0, |b| b.levels)
    }

    /// Sets the effects of the beacon player `player` has open for the item in its slot. Whether
    /// the beacon took them; the game throws out a player whose choice it does not. Mirrors
    /// `BeaconMenu.updateEffects`.
    pub fn player_set_beacon(&mut self, player: u64, primary: Option<&str>, secondary: Option<&str>) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        let Some(pos) = self.menu(i).filter(|m| m.kind == Kind::Beacon).and_then(|m| m.block) else { return false };
        if !self.menu_still_valid(i) || self.menu_item(i, 0).is_none() {
            return false;
        }
        if !valid_effects(primary, secondary, self.beacon_levels(pos)) {
            return false;
        }
        for (key, effect) in [(PRIMARY, primary), (SECONDARY, secondary)] {
            self.set_be_tag(pos, key, effect.map(|e| Nbt::String(e.to_string())));
        }
        self.slot_remove(i, 0, 1);
        self.block_entity_changed(pos);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `validateEffects`: the second effect needs four levels, and is regeneration or the first
    /// one again.
    #[test]
    fn a_beacon_checks_its_effects() {
        let (speed, strength, regeneration) = ("minecraft:speed", "minecraft:strength", "minecraft:regeneration");
        assert!(valid_effects(Some(speed), None, 1));
        assert!(!valid_effects(Some(strength), None, 2));
        assert!(!valid_effects(Some(speed), Some(speed), 3));
        assert!(valid_effects(Some(speed), Some(speed), 4));
        assert!(valid_effects(Some(strength), Some(regeneration), 4));
        assert!(!valid_effects(Some(regeneration), None, 4));
        assert!(!valid_effects(Some(speed), Some(strength), 4));
    }
}
