//! A minimal `Player`: a living entity of type `minecraft:player` that stands where it is put,
//! holds items, and can be creative, a spectator or crouching, so that mobs can see, follow,
//! be tempted by and attack it. It does not tick: a server moves players only as their clients
//! say, and the simulator has no client.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Living, Slot};
use crate::world::Stack;

/// What a player entity keeps beyond `LivingEntity`.
#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    /// `abilities.instabuild` and `invulnerable`: creative mode.
    pub creative: bool,
    /// Spectator mode.
    pub spectator: bool,
    /// `isCrouching` (`isShiftKeyDown`).
    pub crouching: bool,
    /// `isSwimming`, as its client would set it (sprinting under water).
    pub swimming: bool,
    /// `ServerPlayer.wardenSpawnTracker`.
    pub warden_tracker: crate::sculk::WardenSpawnTracker,
}

/// Options for [`Sim::add_player`].
#[derive(Clone, Debug, Default)]
pub struct PlayerOptions {
    pub creative: bool,
    pub spectator: bool,
    pub crouching: bool,
    /// The item in the main hand and the off hand.
    pub main_hand: Option<Stack>,
    pub off_hand: Option<Stack>,
    /// `yRot`.
    pub y_rot: f32,
}

/// `DamageType.scaling`: `ALWAYS` for these, `WHEN_CAUSED_BY_LIVING_NON_PLAYER` for the rest
/// that the simulator deals (`DamageTypes`).
const ALWAYS_SCALES: &[&str] =
    &["minecraft:explosion", "minecraft:player_explosion", "minecraft:sonic_boom", "minecraft:bad_respawn_point"];

impl Sim {
    /// Turns the player entity `uid` to face `y_rot` (its head and body too) and `x_rot`, as the
    /// player moving its mouse would.
    pub fn set_player_rotation(&mut self, uid: u64, y_rot: f32, x_rot: f32) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i)) else { return false };
        let l = self.living_mut(i);
        l.y_rot = y_rot;
        l.y_head_rot = y_rot;
        l.y_body_rot = y_rot;
        l.x_rot = x_rot;
        true
    }

    /// Puts a player at `at`, as one joining the server; returns its entity id.
    pub fn add_player(&mut self, at: [f64; 3], opts: &PlayerOptions) -> u64 {
        let info = crate::living::type_info("minecraft:player").expect("player type");
        let mut l = Living::new(info, &[]);
        l.player = Some(PlayerState {
            creative: opts.creative,
            spectator: opts.spectator,
            crouching: opts.crouching,
            swimming: false,
            warden_tracker: Default::default(),
        });
        l.equipment[Slot::MainHand as usize] = opts.main_hand.clone();
        l.equipment[Slot::OffHand as usize] = opts.off_hand.clone();
        l.y_rot = opts.y_rot;
        l.y_head_rot = opts.y_rot;
        l.y_body_rot = opts.y_rot;
        let i = self.add_entity(EntityKind::Living(Box::new(l)), at, [0.0; 3]);
        self.entities[i].uid
    }

    /// Moves a player to `at`, as its client would.
    pub fn move_player(&mut self, uid: u64, at: [f64; 3]) {
        if let Some(i) = self.index_of(uid) {
            self.set_entity_pos(i, at);
        }
    }

    /// The player state of a player entity to change, by its id.
    pub fn player_by_id_mut(&mut self, uid: u64) -> Option<&mut PlayerState> {
        self.living_by_id_mut(uid).and_then(|l| l.player.as_mut())
    }

    /// Whether entity `j` is a player.
    pub fn is_player(&self, j: usize) -> bool {
        matches!(&self.entities[j].kind, EntityKind::Living(l) if l.player.is_some())
    }

    /// The player state of entity `j`, if it is a player.
    pub fn player_state(&self, j: usize) -> Option<&PlayerState> {
        match &self.entities[j].kind {
            EntityKind::Living(l) => l.player.as_ref(),
            _ => None,
        }
    }

    /// `Player.hurtServer`: nothing in creative, and damage from a living non-player scaled by
    /// the difficulty.
    pub(crate) fn player_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) -> bool {
        if self.living_invulnerable_to(i, src) {
            return false;
        }
        if self.is_creative(i) && !src.is("minecraft:bypasses_invulnerability") {
            return false;
        }
        self.living_mut(i).no_action_time = 0;
        if self.living(i).dead_or_dying() {
            return false;
        }
        let by_mob =
            src.causing.and_then(|u| self.index_of(u)).is_some_and(|j| self.is_living(j) && !self.is_player(j));
        let mut damage = damage;
        if ALWAYS_SCALES.contains(&src.kind) || by_mob {
            match self.difficulty_id() {
                0 => damage = 0.0,
                1 => damage = (damage / 2.0 + 1.0).min(damage),
                3 => damage = damage * 3.0 / 2.0,
                _ => {}
            }
        }
        if damage == 0.0 {
            return false;
        }
        self.living_hurt_server(i, src, damage)
    }
}
