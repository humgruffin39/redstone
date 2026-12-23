//! A `Player`: a living entity of type `minecraft:player` that stands where it is put, holds
//! items, and can be creative, a spectator or crouching, so that mobs can see, follow, be
//! tempted by and attack it. It ticks after the level as a server player does, but goes back
//! where it was each tick: a server moves players only as their clients say, and the simulator
//! has no client. What it keeps and touches is in [`crate::mob::inventory`].

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Living, Slot};
use crate::portal::Transition;
use crate::world::Stack;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// What a player entity keeps beyond `LivingEntity`.
#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    /// `abilities.instabuild` and `invulnerable`: creative mode.
    pub creative: bool,
    /// Whether nothing hurts it, though mobs go after it.
    pub(crate) unharmed: bool,
    /// Whether it has the operator permission `Player.canUseGameMasterBlocks` asks for.
    pub operator: bool,
    /// Spectator mode.
    pub spectator: bool,
    /// Adventure mode, in which it builds and breaks only what its item says.
    pub adventure: bool,
    /// `abilities.flying` in creative mode; a spectator always flies.
    pub(crate) flying: bool,
    /// `isCrouching` (`isShiftKeyDown`).
    pub crouching: bool,
    /// `ServerPlayer.lastClientInput`.
    pub input: PlayerInput,
    /// `getPose`, among those a player takes by itself: `updatePlayerPose` sets it each tick.
    pub pose: PlayerPose,
    /// `ServerPlayer.lastKnownClientMovement`: how far the client moved it in its last tick.
    pub known_movement: [f64; 3],
    /// `receivedMovementThisTick`: whether its client has reported a step since the last tick.
    pub(crate) received_movement: bool,
    /// `lastVehicle` when the player steers it, by entity id, with `vehicleFirstGood` and
    /// `vehicleLastGood`.
    pub(crate) steered: Option<(u64, [f64; 3], [f64; 3])>,
    /// `isSwimming`, as its client would set it (sprinting under water).
    pub swimming: bool,
    /// `ServerPlayer.wardenSpawnTracker`.
    pub warden_tracker: crate::sculk::WardenSpawnTracker,
    /// `Player.cooldowns`.
    pub cooldowns: crate::living::ItemCooldowns,
    /// `Player.inventory`: see [`crate::mob::inventory`].
    pub inventory: crate::mob::inventory::Inventory,
    /// `Player.containerMenu`, while a block's menu is open.
    pub container_menu: Option<crate::menu::Menu>,
    /// `Player.inventoryMenu`: the inventory screen, with its two by two crafting grid.
    pub inventory_menu: crate::menu::Menu,
    /// What an enchanting table's offers are drawn from, 0 until the player first enchants.
    pub enchantment_seed: i32,
    /// `PlayerEnderChestContainer`: the same private inventory at every ender chest.
    pub ender_chest: Box<[Option<Stack>; 27]>,
    /// `Player.foodData`.
    pub food: crate::mob::inventory::FoodData,
    /// `experienceLevel`, `experienceProgress`, `totalExperience` and the score.
    pub experience: crate::mob::inventory::Experience,
    /// `takeXpDelay`: ticks before it takes another experience orb.
    pub take_xp_delay: i32,
    /// `isSprinting`, as its client would set it.
    pub sprinting: bool,
    /// `attackStrengthTicker` and `lastItemInMainHand`.
    pub attack_strength_ticker: i32,
    pub last_item_in_main_hand: Option<crate::world::Stack>,
    /// `LivingEntity.lastHurtMob` and `lastHurtMobTimestamp`, by entity id and tick count.
    pub last_hurt_mob: Option<u64>,
    pub last_hurt_mob_timestamp: u32,
    /// `ServerPlayer.raidOmenPosition`: where its raid omen will start a raid.
    pub raid_omen_position: Option<rdk_core::Pos>,
    /// `LivingEntity.swingState`: how long the current swing takes, and its ticks so far.
    pub swing: Option<i32>,
    pub swing_ticks: i32,
    /// `sleepCounter`: up to 100 ticks asleep, then 10 more after it wakes.
    pub sleep_counter: i32,
    /// `autoSpinAttackTicks`, `autoSpinAttackDmg` and `autoSpinAttackItemStack`, while a riptide
    /// trident carries it.
    pub(crate) spin_attack: Option<(i32, f32, Stack)>,
    /// `fallFlyTicks` while it glides (`isFallFlying`).
    pub(crate) gliding: Option<i32>,
    /// `ServerPlayer.respawnConfig`, set by a bed.
    pub respawn: Option<super::player_sleep::Respawn>,
    /// `ServerPlayer.seenCredits`: whether it goes from the End to the overworld like anything else.
    pub seen_credits: bool,
    /// Whether the server put it elsewhere this tick, which its client follows.
    pub(crate) teleported: bool,
    /// The statistic `time_since_rest`: ticks since it last slept or died.
    pub time_since_rest: i32,
    /// `ServerPlayerGameMode`'s block being broken.
    pub digging: crate::mining::Digging,
    /// `ServerPlayer.shoulderEntityLeft`, `shoulderEntityRight` and `timeEntitySatOnShoulder`.
    pub shoulders: [Option<Box<crate::mob::kinds::ShoulderParrot>>; 2],
    pub time_entity_sat_on_shoulder: u64,
    /// `ServerPlayer.stats`, by `Stat.buildName`, and the scores last told to the objectives
    /// that show them.
    pub(crate) stats: std::collections::BTreeMap<String, i32>,
    pub(crate) recorded: crate::statistics::Recorded,
    /// `ServerRecipeBook.known`, but for what advancements unlock, which are not simulated.
    pub(crate) recipes: std::collections::BTreeSet<String>,
    /// `ServerPlayer.postEffects`.
    pub post_effects: Vec<String>,
    /// `ServerPlayer.camera`: the entity a spectator looks through, unless it is the player.
    pub camera: Option<u64>,
}

/// The poses of `Player.getDismountPoses`, in its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerPose {
    #[default]
    Standing,
    Crouching,
    Swimming,
}

impl PlayerPose {
    pub(crate) const ALL: [PlayerPose; 3] = [PlayerPose::Standing, PlayerPose::Crouching, PlayerPose::Swimming];

    /// `Avatar.POSES`: the width, height and eye height.
    pub(crate) fn dimensions(self) -> (f32, f32, f32) {
        match self {
            PlayerPose::Standing => (0.6, 1.8, 1.62),
            PlayerPose::Crouching => (0.6, 1.5, 1.27),
            PlayerPose::Swimming => (0.6, 0.6, 0.4),
        }
    }
}

/// `Input`: the movement keys a player holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerInput {
    pub forward: bool,
    pub backward: bool,
    pub left: bool,
    pub right: bool,
}

impl PlayerState {
    /// `GameType.getName` of its game mode.
    pub(crate) fn game_mode(&self) -> &'static str {
        if self.spectator {
            "spectator"
        } else if self.creative {
            "creative"
        } else if self.adventure {
            "adventure"
        } else {
            "survival"
        }
    }
}

/// Options for [`Sim::add_player`].
#[derive(Clone, Debug, Default)]
pub struct PlayerOptions {
    pub creative: bool,
    /// Whether nothing hurts it, though mobs go after it, as with the bench's player in the game.
    pub unharmed: bool,
    pub spectator: bool,
    pub adventure: bool,
    /// Whether a creative player flies.
    pub flying: bool,
    pub crouching: bool,
    /// `isSprinting`.
    pub sprinting: bool,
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
            unharmed: opts.unharmed,
            operator: false,
            spectator: opts.spectator,
            adventure: opts.adventure,
            flying: opts.flying,
            crouching: opts.crouching,
            input: PlayerInput::default(),
            known_movement: [0.0; 3],
            received_movement: false,
            steered: None,
            pose: if opts.crouching { PlayerPose::Crouching } else { PlayerPose::Standing },
            swimming: false,
            warden_tracker: Default::default(),
            cooldowns: Default::default(),
            inventory: Default::default(),
            container_menu: None,
            inventory_menu: Default::default(),
            enchantment_seed: 0,
            ender_chest: Default::default(),
            food: Default::default(),
            experience: Default::default(),
            take_xp_delay: 0,
            sprinting: opts.sprinting,
            attack_strength_ticker: 0,
            last_item_in_main_hand: None,
            last_hurt_mob: None,
            last_hurt_mob_timestamp: 0,
            raid_omen_position: None,
            swing: None,
            swing_ticks: 0,
            sleep_counter: 0,
            spin_attack: None,
            gliding: None,
            respawn: None,
            seen_credits: false,
            teleported: false,
            time_since_rest: 0,
            digging: Default::default(),
            shoulders: [None, None],
            time_entity_sat_on_shoulder: 0,
            stats: Default::default(),
            recorded: Default::default(),
            recipes: Default::default(),
            post_effects: Vec::new(),
            camera: None,
        });
        l.equipment[Slot::MainHand as usize] = opts.main_hand.clone();
        l.equipment[Slot::OffHand as usize] = opts.off_hand.clone();
        l.y_rot = opts.y_rot;
        l.y_head_rot = opts.y_rot;
        l.y_body_rot = opts.y_rot;
        let i = self.add_entity(EntityKind::Living(Box::new(l)), at, [0.0; 3]);
        self.player_rests(i);
        self.entities[i].uid
    }

    /// `ServerPlayer.setLastClientInput`: the keys the player holds from now on.
    pub fn set_player_input(&mut self, uid: u64, input: PlayerInput) -> bool {
        let Some(p) = self.player_by_id_mut(uid) else { return false };
        p.input = input;
        true
    }

    /// `ServerPlayer.getLastClientMoveIntent`: which way the keys held would move the player.
    pub(crate) fn move_intent(&self, i: usize) -> [f64; 3] {
        let Some(k) = self.player_state(i).map(|p| p.input) else { return [0.0; 3] };
        let way = |on: bool, off: bool| on as i32 as f64 - off as i32 as f64;
        crate::living::input_vector([way(k.left, k.right), 0.0, way(k.forward, k.backward)], 1.0, self.living(i).y_rot)
    }

    /// Puts a player at `at`, however far that is. [`Sim::walk_player`] moves it there as its
    /// client would.
    pub fn move_player(&mut self, uid: u64, at: [f64; 3]) {
        if let Some(i) = self.index_of(uid) {
            let was = self.entities[i].pos;
            self.set_entity_pos(i, at);
            if let Some(p) = self.player_by_id_mut(uid) {
                if !std::mem::replace(&mut p.received_movement, true) {
                    p.known_movement = [0.0; 3];
                }
                for k in 0..3 {
                    p.known_movement[k] += at[k] - was[k];
                }
            }
            self.player_rests(i);
        }
    }

    /// `handlePlayerAbilities`: player `uid` starts or stops flying, which only one in creative
    /// or spectator mode may. Whether it flies now.
    pub fn set_player_flying(&mut self, uid: u64, flying: bool) -> bool {
        let Some(p) = self.player_by_id_mut(uid) else { return false };
        p.flying = flying;
        self.index_of(uid).is_some_and(|i| self.is_flying(i))
    }

    /// `abilities.mayfly`: creative and spectator mode.
    pub(crate) fn may_fly(&self, i: usize) -> bool {
        self.is_creative(i) || self.is_spectator(i)
    }

    /// `abilities.mayBuild`: neither adventure nor spectator mode.
    pub(crate) fn may_build(&self, i: usize) -> bool {
        self.player_state(i).is_none_or(|p| !p.adventure && !p.spectator)
    }

    /// `ItemStack.canPlaceOnBlockInAdventureMode` or `canBreakBlockInAdventureMode`, by the
    /// component `key`: whether any of its predicates takes the block at `pos`.
    pub(crate) fn adventure_allows(&mut self, st: &Stack, key: &str, pos: Pos) -> bool {
        let list = match crate::loot::component(st, key) {
            Some(Nbt::List(l)) => l,
            Some(one) => vec![one],
            None => return false,
        };
        list.iter().any(|p| {
            let Nbt::Compound(m) = p else { return false };
            // `BlockPredicate.matches(BlockInWorld)` looks at no components.
            let mut test = serde_json::Map::new();
            for (k, v) in m {
                match k.as_str() {
                    "blocks" | "state" => test.insert(k.clone(), crate::living::blocking::nbt_json(v)),
                    "nbt" => test.insert(k.clone(), rdk_core::nbt::to_snbt(v).into()),
                    _ => None,
                };
            }
            self.block_predicate_at(&test.into(), pos)
        })
    }

    /// `Player.mayUseItemAt` for a player that looks at the side `face` of the block next to `pos`.
    pub(crate) fn may_use_item_at(&mut self, i: usize, pos: Pos, face: Dir, st: &Stack) -> bool {
        self.may_build(i) || self.adventure_allows(st, "minecraft:can_place_on", pos.offset(face.opposite()))
    }

    /// `Player.blockActionRestricted`: whether its game mode keeps player `i` from breaking the
    /// block at `pos` with what it holds.
    pub(crate) fn block_action_restricted(&mut self, i: usize, pos: Pos) -> bool {
        if self.may_build(i) {
            return false;
        }
        let held = self.living(i).item(Slot::MainHand).filter(|s| s.count > 0).cloned();
        self.is_spectator(i) || !held.is_some_and(|st| self.adventure_allows(&st, "minecraft:can_break", pos))
    }

    /// `abilities.flying` of a player.
    pub fn is_flying(&self, i: usize) -> bool {
        self.is_spectator(i) || self.player_state(i).is_some_and(|p| p.flying && p.creative)
    }

    /// `Entity.isSwimming`, with `Player`'s: not one that flies.
    pub(crate) fn is_swimming(&self, i: usize) -> bool {
        match self.player_state(i) {
            Some(p) => p.swimming && !self.is_flying(i),
            None => self.is_mob(i) && self.mob_kind(i).is_swimming(self, i),
        }
    }

    /// `Entity.isSprinting`: only players, cats and ocelots sprint.
    pub(crate) fn is_sprinting(&self, i: usize) -> bool {
        match self.player_state(i) {
            Some(p) => p.sprinting,
            None => self.feline_sprinting(i),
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

    /// `ServerPlayer.tick`, in the level's entity pass: the block it breaks, its warden warnings
    /// and open menu.
    pub(crate) fn server_player_tick(&mut self, i: usize) {
        let uid = self.entities[i].uid;
        self.digging_tick(i);
        let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return };
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.warden_tracker.tick();
        }
        self.check_container_menu(i);
        self.follow_camera(i);
    }

    /// `ServerPlayer.setCamera`: a new one is where the player goes, and `None` is itself.
    pub(crate) fn set_camera(&mut self, i: usize, camera: Option<u64>) {
        let camera = camera.filter(|&u| u != self.entities[i].uid);
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        if std::mem::replace(&mut p.camera, camera) == camera {
            return;
        }
        let seen = camera.and_then(|u| {
            let level = self.level_of(u)?;
            let pos = self.in_level(level, |s| s.index_of(u).map(|k| s.entities[k].pos)).flatten()?;
            Some((level, pos))
        });
        let (level, pos) = seen.unwrap_or((self.dimension(), self.entities[i].pos));
        let to = Transition {
            pos,
            y_rot: self.entity_y_rot(i),
            x_rot: self.entity_rot(i).1,
            keeps: [false; 3],
            keeps_y_rot: false,
            keeps_x_rot: false,
            keeps_delta: [false; 3],
            turns_delta: false,
            ticket: crate::portal::Ticket::None,
        };
        self.teleport_to(i, level, &to, false);
    }

    /// `ServerPlayer.tick`: a spectator goes where its camera is, until that is gone or the
    /// player sneaks.
    fn follow_camera(&mut self, i: usize) {
        let Some(camera) = self.player_state(i).and_then(|p| p.camera) else { return };
        let look = |s: &Sim, k: usize| s.is_alive(k).then(|| (s.entities[k].pos, s.entity_y_rot(k), s.entity_rot(k).1));
        let there = match self.index_of(camera) {
            Some(k) => look(self, k),
            // Only a player is still the same entity in another level.
            None => self.level_of(camera).and_then(|d| {
                self.in_level(d, |s| s.index_of(camera).filter(|&k| s.is_player(k)).and_then(|k| look(s, k))).flatten()
            }),
        };
        if let Some((pos, y_rot, x_rot)) = there {
            self.set_entity_pos(i, pos);
            self.entities[i].old_pos = self.entities[i].pos;
            let l = self.living_mut(i);
            (l.y_rot, l.y_rot_o, l.x_rot, l.x_rot_o) = (y_rot, y_rot, x_rot.clamp(-90.0, 90.0), x_rot.clamp(-90.0, 90.0));
        }
        if there.is_none() || self.player_state(i).is_some_and(|p| p.crouching) {
            self.set_camera(i, None);
        }
    }

    /// `ServerGamePacketListenerImpl.tickPlayer` of each player, once the level has ticked:
    /// `ServerPlayer.doTick` runs `Player.tick` (the living tick, a turtle shell's water
    /// breathing, then `cooldowns.tick()`), and
    /// then the player goes back where its client last put it (`absSnapTo`), with the client's
    /// rotations: the simulator has no client to move it.
    pub(crate) fn tick_players(&mut self) {
        if self.has_other_levels() {
            return self.tick_players_of_all_levels();
        }
        for i in 0..self.entities.len() {
            if self.entities[i].alive && self.is_player(i) {
                self.tick_player(i);
            }
        }
    }

    /// The same over every level, in the order the players joined (`ServerConnectionListener`'s
    /// connections); each ticks in the level it is in by then.
    fn tick_players_of_all_levels(&mut self) {
        let home = self.dimension();
        let mut players = Vec::new();
        self.each_level(|s| {
            players.extend((0..s.entities.len()).filter(|&i| s.entities[i].alive && s.is_player(i)).map(|i| s.entities[i].uid));
        });
        players.sort_unstable();
        for uid in players {
            for d in self.all_levels() {
                self.enter_level(d);
                if let Some(i) = self.index_of(uid) {
                    self.tick_player(i);
                    break;
                }
            }
        }
        self.enter_level(home);
    }

    /// One player's tick for [`Sim::tick_players`].
    fn tick_player(&mut self, i: usize) {
        let what = crate::causes::What::Work { name: "a player's tick" };
        let pos = self.entities[i].block_pos();
        self.as_step(crate::causes::UNKNOWN, crate::causes::Via::Work, pos, what, |s| s.tick_player_itself(i));
    }

    fn tick_player_itself(&mut self, i: usize) {
        self.entities[i].old_pos = self.entities[i].pos;
        let l = self.living(i);
        let (y_rot, x_rot, head) = (l.y_rot, l.x_rot, l.y_head_rot);
        let uid = self.entities[i].uid;
        // `Player.tick`: a spectator passes through everything, and neither it nor a rider
        // stands on the ground.
        let spectator = self.is_spectator(i);
        self.entities[i].no_physics = spectator;
        if spectator || self.entities[i].vehicle.is_some() {
            self.entities[i].on_ground = false;
        }
        // `Player.tick` counts down `takeXpDelay` next, then the sleep goes on.
        if let Some(p) = self.living_mut(i).player.as_mut()
            && p.take_xp_delay > 0
        {
            p.take_xp_delay -= 1;
        }
        self.player_sleep_tick(i);
        // `LivingEntity.tick` runs `swingState.tick()`.
        if let Some(p) = self.living_mut(i).player.as_mut()
            && let Some(duration) = p.swing
        {
            if p.swing_ticks > duration {
                p.swing = None;
            }
            p.swing_ticks += 1;
        }
        self.living_tick(i);
        let Some(i) = self.index_of(uid) else { return };
        if !self.is_living(i) {
            return;
        }
        self.player_attack_strength_tick(i);
        // `turtleHelmetTick`: out of water, a turtle shell gives 10 seconds of water
        // breathing, without particles but with its icon.
        if !self.entities[i].eye_in_water
            && self.living(i).item(Slot::Head).is_some_and(|h| h.item == "minecraft:turtle_helmet")
        {
            let mut e = crate::living::EffectInstance::new("minecraft:water_breathing", 200, 0);
            e.visible = false;
            e.show_icon = true;
            self.living_add_effect(i, e);
        }
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.cooldowns.tick();
        }
        self.update_player_pose(i);
        // `ServerPlayer.doTick` checks the menu again after `Player.tick`.
        self.check_container_menu(i);
        self.player_food_tick(i);
        self.award_time_stats(i);
        self.update_player_criteria(i);
        let Some(i) = self.index_of(uid) else { return };
        if !self.is_living(i) {
            return;
        }
        // `ServerPlayer.teleport` resets the snap position if a gateway moves the player, and
        // getting out of bed does as well.
        let l = self.living_mut(i);
        let teleported = l.player.as_mut().is_some_and(|p| std::mem::take(&mut p.teleported));
        if !teleported {
            l.y_rot = y_rot;
            l.x_rot = x_rot;
            l.y_head_rot = head;
            self.set_entity_pos(i, self.entities[i].old_pos);
        }
        self.note_steered_vehicle(i);
        self.player_rests(i);
    }

    /// `Player.updatePlayerPose`: the pose it wants if there is room, else the tallest that fits;
    /// none changes while not even swimming fits.
    fn update_player_pose(&mut self, i: usize) {
        let fits = |sim: &Sim, pose: PlayerPose| {
            let b = sim.box_for_pose(i, pose, sim.entities[i].pos);
            let b = crate::mob::sensing::inflate(&b, -1.0e-7, -1.0e-7, -1.0e-7);
            sim.no_collision(&b, &sim.coll_ctx(i))
        };
        if !fits(self, PlayerPose::Swimming) {
            return;
        }
        let (swims, flies) = (self.is_swimming(i), self.is_flying(i));
        let Some(p) = self.player_state(i) else { return };
        // `Pose.FALL_FLYING` and `SPIN_ATTACK` are as big as swimming.
        let wanted = if swims || p.gliding.is_some() || p.spin_attack.is_some() {
            PlayerPose::Swimming
        } else if p.crouching && !flies {
            PlayerPose::Crouching
        } else {
            PlayerPose::Standing
        };
        let free = p.spectator || self.living(i).sleeping.is_some() || self.entities[i].vehicle.is_some();
        let pose = if free || fits(self, wanted) {
            wanted
        } else if fits(self, PlayerPose::Crouching) {
            PlayerPose::Crouching
        } else {
            PlayerPose::Swimming
        };
        self.set_player_pose(i, pose);
    }

    /// `setPose` of a player; nothing for another entity.
    pub(crate) fn set_player_pose(&mut self, i: usize, pose: PlayerPose) {
        if let EntityKind::Living(l) = &mut self.entities[i].kind
            && let Some(p) = &mut l.player
        {
            p.pose = pose;
        }
    }

    /// `Player.hurtServer`: nothing in creative, and damage from a living non-player scaled by
    /// the difficulty. Without any damage only a snowball has an effect.
    pub(crate) fn player_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) -> bool {
        if self.living_invulnerable_to(i, src) {
            return false;
        }
        // `ServerPlayer.hurtServer`: `canHarmPlayer` of the player behind it.
        if src.causing.and_then(|u| self.met(u)).is_some_and(|j| !self.player_may_harm(j, i)) {
            return false;
        }
        if self.is_creative(i) && !src.is("minecraft:bypasses_invulnerability") {
            return false;
        }
        self.living_mut(i).no_action_time = 0;
        if self.living(i).dead_or_dying() {
            return false;
        }
        self.player_remove_shoulder_entities(i);
        let by_mob =
            src.causing.and_then(|u| self.met(u)).is_some_and(|j| self.is_living(j) && !self.is_player(j));
        let mut damage = damage;
        if ALWAYS_SCALES.contains(&src.kind) || by_mob {
            match self.difficulty_id() {
                0 => damage = 0.0,
                1 => damage = (damage / 2.0 + 1.0).min(damage),
                3 => damage = damage * 3.0 / 2.0,
                _ => {}
            }
        }
        if damage == 0.0 && !self.pushes_players_without_damage(src) {
            return false;
        }
        self.living_hurt_server(i, src, damage)
    }
}
