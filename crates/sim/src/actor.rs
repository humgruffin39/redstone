//! What a player entity does with its hands: `ServerGamePacketListenerImpl.handleUseItemOn` and
//! `ServerPlayerGameMode.useItemOn`, and the player the block and item code acts for meanwhile.
//! That code also serves the bench player, which is no entity and keeps no inventory, so what it
//! uses up or is given goes nowhere.

use crate::Sim;
use crate::living::Slot;
use crate::vibration::Source;
use crate::world::Stack;
use rdk_core::{Dir, Pos};

/// The player entity whose click or break is being handled, and the hand it uses.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Acting {
    pub(crate) uid: u64,
    pub(crate) hand: Slot,
}

/// An `InteractionResult`, without the item it may carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseResult {
    /// `SUCCESS` or `SUCCESS_SERVER`: used, and the player swings its arm.
    Success,
    /// `CONSUME`: used, without a swing.
    Consume,
    /// `FAIL`.
    Fail,
    /// `PASS`.
    Pass,
}

impl UseResult {
    /// `InteractionResult.consumesAction`.
    pub fn consumes_action(self) -> bool {
        matches!(self, UseResult::Success | UseResult::Consume)
    }
}

/// True is `SUCCESS`, false is `PASS`.
impl From<bool> for UseResult {
    fn from(used: bool) -> UseResult {
        if used { UseResult::Success } else { UseResult::Pass }
    }
}

impl Sim {
    /// Runs `f` as the player entity `uid` using `hand`.
    pub(crate) fn acting_as<T>(&mut self, uid: u64, hand: Slot, f: impl FnOnce(&mut Sim) -> T) -> T {
        let before = self.acting.replace(Acting { uid, hand });
        let out = f(self);
        self.acting = before;
        out
    }

    /// The index of the player entity that acts; `None` for the bench player.
    pub(crate) fn actor(&self) -> Option<usize> {
        self.acting.and_then(|a| self.index_of(a.uid)).filter(|&i| self.is_player(i))
    }

    /// The acting player as a game event's source.
    pub(crate) fn actor_source(&self) -> Source {
        self.acting.map_or(Source::Player, |a| Source::Entity(a.uid))
    }

    /// `Player.hasInfiniteMaterials` and `preventsBlockDrops` of the acting player.
    pub(crate) fn actor_creative(&self) -> bool {
        match self.acting {
            None => self.player.creative,
            Some(_) => self.actor().is_some_and(|i| self.is_creative(i)),
        }
    }

    /// `Player.mayBuild` of the acting player; the bench player always may.
    pub(crate) fn actor_may_build(&self) -> bool {
        self.actor().is_none_or(|i| self.may_build(i))
    }

    /// `Player.canUseGameMasterBlocks` of the acting player.
    pub(crate) fn actor_game_master(&self) -> bool {
        match self.acting {
            None => self.player.game_master,
            Some(_) => self.actor().and_then(|i| self.player_state(i)).is_some_and(|p| p.creative && p.operator),
        }
    }

    /// `PlayerList.isOp` of the acting player, false with none.
    pub(crate) fn actor_operator(&self) -> bool {
        match self.acting {
            None => self.phase == crate::Phase::Action && self.player.game_master,
            Some(_) => self.actor().and_then(|i| self.player_state(i)).is_some_and(|p| p.operator),
        }
    }

    /// `Player.canEat(false)` of the acting player.
    pub(crate) fn actor_hungry(&self) -> bool {
        match self.acting {
            None => self.player.hungry,
            Some(_) => {
                self.actor().and_then(|i| self.player_state(i)).is_some_and(|p| p.creative || p.food.food_level < 20)
            }
        }
    }

    /// `isSecondaryUseActive` of the acting player.
    pub(crate) fn actor_sneaks(&self) -> bool {
        self.actor().and_then(|i| self.player_state(i)).is_some_and(|p| p.crouching)
    }

    /// Whether the acting player uses its off hand.
    pub(crate) fn actor_off_hand(&self) -> bool {
        self.acting.is_some_and(|a| a.hand == Slot::OffHand)
    }

    /// What the acting player holds in its off hand.
    pub(crate) fn actor_off_hand_item(&self) -> Option<&Stack> {
        self.actor().and_then(|i| self.living(i).item(Slot::OffHand)).filter(|s| s.count > 0)
    }

    /// `PiglinAi.angerNearbyPiglins(player, onlyIfTheySeeThePlayer)` for the acting player; the
    /// bench player stands nowhere, so it is only noted.
    pub(crate) fn actor_angers_piglins(&mut self, pos: Pos, only_if_they_see: bool) {
        match self.acting {
            Some(a) => self.piglins_anger_nearby(a.uid, only_if_they_see),
            None => self.note_piglins_would_anger(pos),
        }
    }

    /// The acting player's yaw and pitch.
    pub(crate) fn actor_rotation(&self) -> Option<(f32, f32)> {
        self.actor().map(|i| (self.living(i).y_rot, self.living(i).x_rot))
    }

    /// `ItemStack.consume(count, player)` of the stack in use: a creative player keeps it.
    pub(crate) fn hand_consume(&mut self, count: u32) {
        if let (Some(a), Some(i)) = (self.acting, self.actor()) {
            self.player_consume(i, a.hand, count);
        }
    }

    /// `ItemStack.hurtAndBreak(amount, player, hand)` of the stack in use.
    pub(crate) fn hand_hurt(&mut self, amount: i32) {
        if self.actor_creative() {
            return;
        }
        if let (Some(a), Some(i)) = (self.acting, self.actor()) {
            self.mob_hurt_equipment(i, a.hand, amount);
        }
    }

    /// `Player.setItemInHand` for the hand in use.
    pub(crate) fn hand_set(&mut self, st: Option<Stack>) {
        if let (Some(a), Some(i)) = (self.acting, self.actor()) {
            self.living_mut(i).equipment[a.hand as usize] = st.filter(|s| s.count > 0);
        }
    }

    /// The stack in the hand in use.
    pub(crate) fn hand_get(&self) -> Option<Stack> {
        let (a, i) = (self.acting?, self.actor()?);
        self.living(i).item(a.hand).cloned().filter(|s| s.count > 0)
    }

    /// `if (!player.addItem(stack)) player.drop(stack, false)` for the acting player.
    pub(crate) fn actor_give(&mut self, st: Stack) {
        if let Some(i) = self.actor() {
            self.player_add_or_drop(i, st);
        }
    }

    /// `ItemUtils.createFilledResult` put back in the hand in use.
    pub(crate) fn hand_fill(&mut self, filled: Stack, limit_creative: bool) {
        if let (Some(a), Some(i)) = (self.acting, self.actor()) {
            self.player_filled_result(i, a.hand, filled, limit_creative);
        }
    }

    /// `LivingEntity.swing` with the default six tick animation: whether it starts one, which a
    /// swing in its first half does not let it.
    pub(crate) fn player_swing(&mut self, i: usize) -> bool {
        // `getModifiedSwingDuration`.
        let l = self.living(i);
        let level = |id: &str| l.effects.iter().find(|e| e.id == id).map(|e| e.amplifier);
        // `MobEffectUtil.getDigSpeedAmplification`.
        let dig = level("minecraft:haste").max(level("minecraft:conduit_power"));
        let duration = match (dig, level("minecraft:mining_fatigue")) {
            (Some(a), _) => 6 - (1 + a),
            (None, Some(a)) => 6 + (1 + a) * 2,
            _ => 6,
        };
        let Some(p) = self.living_mut(i).player.as_mut() else { return false };
        // `SwingState.startIfAble`.
        if p.swing.is_some_and(|d| p.swing_ticks <= d / 2 && p.swing_ticks > 0) {
            return false;
        }
        p.swing = Some(duration);
        p.swing_ticks = 0;
        true
    }

    /// `ServerPlayer.swingAndResetAttackStrength`.
    pub(crate) fn player_swing_and_reset(&mut self, i: usize) {
        if self.player_swing(i)
            && let Some(p) = self.living_mut(i).player.as_mut()
        {
            p.attack_strength_ticker = 0;
        }
    }

    /// A player entity right-clicks the block at `pos`, on its face `face` at the point `hit`,
    /// with the item in `hand`, as `ServerGamePacketListenerImpl.handleUseItemOn` runs it: within
    /// a block more than its reach, and with a point near the block. The client asks for the off
    /// hand only when the main hand gave neither a use nor a failure, so the caller does too.
    pub fn player_use_item_on(&mut self, player: u64, hand: Slot, pos: Pos, face: Dir, hit: [f64; 3]) -> UseResult {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else {
            return UseResult::Pass;
        };
        let near = |p: i32, h: f64| (h - (p as f64 + 0.5)).abs() < 1.0000001;
        if !self.in_container_range(i, pos, 1.0)
            || !(near(pos.x, hit[0]) && near(pos.y, hit[1]) && near(pos.z, hit[2]))
            || !(self.min_y()..=self.max_y()).contains(&pos.y)
            // `Level.mayInteract`.
            || !self.border.contains_block(pos)
        {
            return UseResult::Pass;
        }
        let result = self.acting_as(player, hand, |sim| sim.game_mode_use_item_on(i, pos, face, hit));
        if result == UseResult::Success
            && let Some(i) = self.index_of(player)
        {
            self.player_swing_and_reset(i);
        }
        result
    }

    /// `ServerPlayerGameMode.useItemOn` for the acting player `i`.
    fn game_mode_use_item_on(&mut self, i: usize, pos: Pos, face: Dir, hit: [f64; 3]) -> UseResult {
        let s = self.get(pos);
        if self.is_spectator(i) {
            // `getMenuProvider`: a spectator looks into containers and does nothing else.
            if self.menu_provider(pos).is_some() && !self.p.info(s).is_a("EnderChestBlock") {
                let uid = self.entities[i].uid;
                self.player_open_container(uid, pos);
                return UseResult::Consume;
            }
            let info = self.p.info(s);
            if info.is_a("NetherPortalBlock") || info.is_a("EndPortalBlock") || info.is_a("EndGatewayBlock") {
                self.note(pos, "a spectator's click on a portal takes it through, which is not simulated");
                return UseResult::Consume;
            }
            return UseResult::Pass;
        }
        let held = self.hand_get();
        let has = |h: Slot| self.living(i).item(h).is_some_and(|s| s.count > 0);
        let suppressed = self.actor_sneaks() && (has(Slot::MainHand) || has(Slot::OffHand));
        let facing = self.actor_facing();
        if !suppressed {
            let used = self.block_use(pos, s, held.as_ref(), face, hit, facing);
            if used.consumes_action() {
                return used;
            }
        }
        // The block's own reaction may have changed the stack.
        let Some(held) = self.hand_get() else { return UseResult::Pass };
        if self.player_on_cooldown(i, &held) {
            return UseResult::Pass;
        }
        // `ItemStack.useOn`.
        if !self.may_build(i) && !self.adventure_allows(&held, "minecraft:can_place_on", pos) {
            return UseResult::Pass;
        }
        let used = self.item_use_on(pos, &held, face, hit, facing);
        if used.consumes_action()
            && let Some(i) = self.actor()
        {
            self.award_used(i, &held.item);
            // `transformAfterSuccessfulInteraction`, by the stack as it was before the use.
            let hand = self.acting.map_or(Slot::MainHand, |a| a.hand);
            self.after_use_side_effects(i, hand, &held);
        }
        used
    }

    /// `Entity.getDirection` of the acting player.
    pub(crate) fn actor_facing(&self) -> Dir {
        let yaw = self.actor_rotation().map_or(0.0, |r| r.0);
        [Dir::South, Dir::West, Dir::North, Dir::East][((yaw as f64 / 90.0 + 0.5).floor() as i64 & 3) as usize]
    }
}
