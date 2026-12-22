//! A player entity breaking blocks with its left hand: `ServerPlayerGameMode.handleBlockBreakAction`
//! and its tick, how fast a block gives (`Player.getDestroySpeed` with the held item's `Tool`), and
//! the wear on the tool.

use crate::Sim;
use crate::breaking::material_of;
use crate::living::Slot;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::StateId;

/// What `ServerPlayerGameMode` keeps of a block being broken.
#[derive(Clone, Copy, Debug, Default)]
pub struct Digging {
    /// `gameTicks`.
    ticks: i32,
    /// `isDestroyingBlock` and `destroyPos`, which stays set once the breaking stops.
    destroying: bool,
    pos: Option<Pos>,
    /// `destroyProgressStart`.
    start: i32,
    /// `delayedDestroyPos` and `delayedTickStart` while `hasDelayedDestroy`: a block let go of too
    /// early, which breaks by itself if `delayedTickStart` is large enough.
    delayed: Option<(Pos, i32)>,
}

/// `Tool.damagePerBlock` and `canDestroyBlocksInCreative` of the vanilla items with a `Tool`.
fn tool_of(item: &str) -> Option<(i32, bool)> {
    let id = item.trim_start_matches("minecraft:");
    let ends = |l: &[&str]| l.iter().any(|e| id.ends_with(e));
    if ends(&["_pickaxe", "_axe", "_shovel", "_hoe"]) || id == "shears" {
        Some((1, true))
    } else if id.ends_with("_sword") || id == "mace" || id == "trident" {
        Some((2, false))
    } else {
        None
    }
}

impl Sim {
    /// `ItemStack.canDestroyBlock`: swords, tridents and maces break nothing in creative.
    fn can_destroy_block(&self, tool: Option<&Stack>) -> bool {
        !self.actor_creative() || tool.and_then(|t| tool_of(&t.item)).is_none_or(|t| t.1)
    }

    /// `ItemStack.getDestroySpeed`: the first rule of the vanilla item's `Tool` that names the
    /// block and a speed.
    fn tool_speed(&self, s: StateId, tool: Option<&Stack>) -> f32 {
        let Some(t) = tool else { return 1.0 };
        let info = self.p.info(s);
        let tagged = |tag: &str| info.has_tag(&format!("minecraft:{tag}"));
        let id = t.item.trim_start_matches("minecraft:");
        let cobweb = info.id == "minecraft:cobweb";
        if id == "shears" {
            return match () {
                _ if cobweb || tagged("shears_extreme_breaking_speed") => 15.0,
                _ if tagged("shears_major_breaking_speed") => 5.0,
                _ if tagged("shears_minor_breaking_speed") => 2.0,
                _ => 1.0,
            };
        }
        if id.ends_with("_sword") {
            return match () {
                _ if cobweb => 15.0,
                _ if tagged("sword_instantly_mines") => f32::MAX,
                _ if tagged("sword_efficient") => 1.5,
                _ => 1.0,
            };
        }
        let Some(kind) = ["pickaxe", "axe", "shovel", "hoe"].iter().find(|k| id.ends_with(&format!("_{k}"))) else {
            return 1.0;
        };
        if !tagged(&format!("mineable/{kind}")) {
            return 1.0;
        }
        // `ToolMaterial.speed`.
        match material_of(id) {
            "wooden" => 2.0,
            "stone" => 4.0,
            "copper" => 5.0,
            "iron" => 6.0,
            "diamond" => 8.0,
            "gold" => 12.0,
            "netherite" => 9.0,
            _ => 1.0,
        }
    }

    /// `Player.getDestroySpeed`.
    fn player_destroy_speed(&self, i: usize, s: StateId) -> f32 {
        let l = self.living(i);
        let mut speed = self.tool_speed(s, l.item(Slot::MainHand));
        if speed > 1.0 {
            speed += l.attributes.value("minecraft:mining_efficiency") as f32;
        }
        let level = |id: &str| l.effects.iter().find(|e| e.id == id).map(|e| e.amplifier);
        if let Some(a) = level("minecraft:haste").max(level("minecraft:conduit_power")) {
            speed *= 1.0 + (a + 1) as f32 * 0.2;
        }
        if let Some(a) = level("minecraft:mining_fatigue") {
            speed *= 0.3f64.powi(a + 1) as f32;
        }
        speed *= l.attributes.value("minecraft:block_break_speed") as f32;
        if self.entities[i].eye_in_water {
            speed *= l.attributes.value("minecraft:submerged_mining_speed") as f32;
        }
        if !self.entities[i].on_ground {
            speed /= 5.0;
        }
        speed
    }

    /// `BlockState.getDestroyProgress`: how much of the block goes each tick.
    pub(crate) fn destroy_progress(&self, i: usize, s: StateId) -> f32 {
        // A hardness of -1 never breaks.
        let hardness = self.p.info(s).hardness;
        if hardness == -1.0 {
            return 0.0;
        }
        let correct = self.correct_tool_for_drops(s, self.living(i).item(Slot::MainHand));
        self.player_destroy_speed(i, s) / hardness / if correct { 30.0 } else { 100.0 }
    }

    /// A player entity breaks the block at `pos` at once with what its main hand holds, as
    /// `ServerPlayerGameMode.destroyBlock`. Returns false when it may not.
    pub fn player_destroy_block(&mut self, player: u64, pos: Pos) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        if self.is_spectator(i) {
            return false;
        }
        let tool = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        self.acting_as(player, Slot::MainHand, |sim| {
            if let Some(stick) = tool.as_ref().filter(|t| t.item == "minecraft:debug_stick") {
                sim.debug_stick_choose(pos, stick);
                return false;
            }
            sim.can_destroy_block(tool.as_ref())
                && !sim.block_action_restricted(i, pos)
                && sim.mine_with(pos, tool.as_ref())
        })
    }

    /// `ItemStack.mineBlock`: the tool in use wears, but for most not on a block of no
    /// hardness.
    pub(crate) fn hand_mine_block(&mut self, s: StateId, tool: Option<&Stack>) {
        let Some(t) = tool else { return };
        let info = self.p.info(s);
        // `ShearsItem.mineBlock` wears on anything but fire.
        let wears = if t.item == "minecraft:shears" { !info.has_tag("minecraft:fire") } else { info.hardness != 0.0 };
        if let Some((damage, _)) = tool_of(&t.item) {
            if wears {
                self.hand_hurt(damage);
            }
            // `Item.mineBlock` says a tool was used, worn or not.
            if let Some(i) = self.actor() {
                self.award_used(i, &t.item);
            }
        }
    }

    /// Whether `handleBlockBreakAction` acts on the block at all: within a block more than the
    /// player's reach and not above the world.
    fn may_dig(&self, i: usize, pos: Pos) -> bool {
        self.in_container_range(i, pos, 1.0) && pos.y <= self.max_y()
    }

    /// A player entity starts to break the block at `pos` (`START_DESTROY_BLOCK`): a creative
    /// player, or one fast enough, breaks it now. [`Sim::player_stop_digging`] finishes it.
    /// Returns whether it broke.
    pub fn player_start_digging(&mut self, player: u64, pos: Pos) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        // `may_dig`, then `Level.mayInteract`.
        if !self.may_dig(i, pos) || !self.border.contains_block(pos) {
            return false;
        }
        if self.is_creative(i) {
            return self.player_destroy_block(player, pos);
        }
        if self.block_action_restricted(i, pos) {
            return false;
        }
        if let Some(d) = self.digging_mut(player) {
            d.start = d.ticks;
        }
        let s = self.get(pos);
        if !self.is_air(s) {
            if let Some(tool) = self.living(i).item(Slot::MainHand).cloned() {
                let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
                let left = self.ench_hit_block(&tool, Some(i), i, at, s);
                if left != tool
                    && let Some(i) = self.index_of(player)
                {
                    self.living_mut(i).equipment[Slot::MainHand as usize] = Some(left).filter(|s| s.count > 0);
                }
            }
            self.acting_as(player, Slot::MainHand, |sim| sim.attack(pos));
            let Some(i) = self.index_of(player) else { return false };
            // The state clicked, not the one `attack` left.
            if self.destroy_progress(i, s) >= 1.0 {
                return self.player_destroy_block(player, pos);
            }
        }
        if let Some(d) = self.digging_mut(player) {
            d.destroying = true;
            d.pos = Some(pos);
        }
        false
    }

    /// A player entity's client says the block at `pos` is broken (`STOP_DESTROY_BLOCK`): with
    /// seven tenths of the work done it breaks; before that it breaks once all of it would be.
    /// Returns whether it broke now.
    pub fn player_stop_digging(&mut self, player: u64, pos: Pos) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        let Some(d) = self.player_state(i).map(|p| p.digging) else { return false };
        let s = self.get(pos);
        if !self.may_dig(i, pos) || d.pos != Some(pos) || self.is_air(s) {
            return false;
        }
        if self.destroy_progress(i, s) * (d.ticks - d.start + 1) as f32 >= 0.7 {
            if let Some(d) = self.digging_mut(player) {
                d.destroying = false;
            }
            return self.player_destroy_block(player, pos);
        }
        if let Some(d) = self.digging_mut(player)
            && d.delayed.is_none()
        {
            d.destroying = false;
            d.delayed = Some((pos, d.start));
        }
        false
    }

    /// A player entity lets go of the block it breaks (`ABORT_DESTROY_BLOCK`).
    pub fn player_abort_digging(&mut self, player: u64) {
        if let Some(d) = self.digging_mut(player) {
            d.destroying = false;
        }
    }

    fn digging_mut(&mut self, player: u64) -> Option<&mut Digging> {
        self.player_by_id_mut(player).map(|p| &mut p.digging)
    }

    /// `ServerPlayerGameMode.tick`: a block let go of early may still break. The cracks
    /// of the one being broken only show.
    pub(crate) fn digging_tick(&mut self, i: usize) {
        let uid = self.entities[i].uid;
        let Some(d) = self.digging_mut(uid) else { return };
        d.ticks += 1;
        let d = *d;
        if let Some((pos, start)) = d.delayed {
            let s = self.get(pos);
            let air = self.is_air(s);
            // `incrementDestroyProgress` takes `delayedTickStart` itself as the ticks spent, so the
            // block breaks by how long the player had been in the game when it started digging.
            if air || self.destroy_progress(i, s) * (start + 1) as f32 >= 1.0 {
                if let Some(d) = self.digging_mut(uid) {
                    d.delayed = None;
                }
                if !air {
                    self.player_destroy_block(uid, pos);
                }
            }
        } else if d.destroying && d.pos.is_some_and(|p| self.is_air(self.get(p))) {
            self.player_abort_digging(uid);
        }
    }
}
