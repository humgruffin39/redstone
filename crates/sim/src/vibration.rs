//! Game events and the vibration system: `GameEvent`, `GameEventDispatcher.post`, and
//! `VibrationSystem` with its `Listener`, `VibrationSelector` and `Ticker`, for the sculk sensors and
//! shriekers that hear them. The game's tags of game events are copied here as the game's data
//! generator writes them, since the game data does not hold them.

use crate::Sim;
use crate::world::Data;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// A game event, as `GameEvent` registers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameEvent {
    BlockActivate,
    BlockAttach,
    BlockChange,
    BlockClose,
    BlockDeactivate,
    BlockDestroy,
    BlockDetach,
    BlockOpen,
    BlockPlace,
    Bounce,
    ContainerClose,
    ContainerOpen,
    Drink,
    Eat,
    ElytraGlide,
    EntityDamage,
    EntityDie,
    EntityDismount,
    EntityInteract,
    EntityMount,
    EntityPlace,
    EntityAction,
    Equip,
    Explode,
    Flap,
    FluidPickup,
    FluidPlace,
    HitGround,
    InstrumentPlay,
    ItemInteractFinish,
    ItemInteractStart,
    JukeboxPlay,
    JukeboxStopPlay,
    LightningStrike,
    NoteBlockPlay,
    PrimeFuse,
    ProjectileLand,
    ProjectileShoot,
    SculkSensorTendrilsClicking,
    Shear,
    Shriek,
    Splash,
    Step,
    Swim,
    Teleport,
    Unequip,
    /// `RESONATE_1` to `RESONATE_15`.
    Resonate(u8),
}

use GameEvent as E;

/// The events by name, but for the resonances.
const NAMES: &[(GameEvent, &str)] = &[
    (E::BlockActivate, "block_activate"),
    (E::BlockAttach, "block_attach"),
    (E::BlockChange, "block_change"),
    (E::BlockClose, "block_close"),
    (E::BlockDeactivate, "block_deactivate"),
    (E::BlockDestroy, "block_destroy"),
    (E::BlockDetach, "block_detach"),
    (E::BlockOpen, "block_open"),
    (E::BlockPlace, "block_place"),
    (E::Bounce, "bounce"),
    (E::ContainerClose, "container_close"),
    (E::ContainerOpen, "container_open"),
    (E::Drink, "drink"),
    (E::Eat, "eat"),
    (E::ElytraGlide, "elytra_glide"),
    (E::EntityDamage, "entity_damage"),
    (E::EntityDie, "entity_die"),
    (E::EntityDismount, "entity_dismount"),
    (E::EntityInteract, "entity_interact"),
    (E::EntityMount, "entity_mount"),
    (E::EntityPlace, "entity_place"),
    (E::EntityAction, "entity_action"),
    (E::Equip, "equip"),
    (E::Explode, "explode"),
    (E::Flap, "flap"),
    (E::FluidPickup, "fluid_pickup"),
    (E::FluidPlace, "fluid_place"),
    (E::HitGround, "hit_ground"),
    (E::InstrumentPlay, "instrument_play"),
    (E::ItemInteractFinish, "item_interact_finish"),
    (E::ItemInteractStart, "item_interact_start"),
    (E::JukeboxPlay, "jukebox_play"),
    (E::JukeboxStopPlay, "jukebox_stop_play"),
    (E::LightningStrike, "lightning_strike"),
    (E::NoteBlockPlay, "note_block_play"),
    (E::PrimeFuse, "prime_fuse"),
    (E::ProjectileLand, "projectile_land"),
    (E::ProjectileShoot, "projectile_shoot"),
    (E::SculkSensorTendrilsClicking, "sculk_sensor_tendrils_clicking"),
    (E::Shear, "shear"),
    (E::Shriek, "shriek"),
    (E::Splash, "splash"),
    (E::Step, "step"),
    (E::Swim, "swim"),
    (E::Teleport, "teleport"),
    (E::Unequip, "unequip"),
];

impl GameEvent {
    /// The event a game event's id names.
    pub fn from_id(id: &str) -> Option<GameEvent> {
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        if let Some(n) = name.strip_prefix("resonate_") {
            return n.parse().ok().filter(|n| (1..=15).contains(n)).map(E::Resonate);
        }
        NAMES.iter().find(|(_, n)| *n == name).map(|(e, _)| *e)
    }

    /// The event's id, without its namespace.
    pub(crate) fn name(self) -> String {
        match self {
            E::Resonate(n) => format!("resonate_{n}"),
            e => NAMES.iter().find(|(k, _)| *k == e).map_or(String::new(), |(_, n)| n.to_string()),
        }
    }

    /// `notificationRadius`.
    pub fn radius(self) -> i32 {
        match self {
            E::JukeboxPlay | E::JukeboxStopPlay => 10,
            E::Shriek => 32,
            _ => 16,
        }
    }

    /// `VibrationSystem.getGameEventFrequency`, from `VIBRATION_FREQUENCY_FOR_EVENT`.
    pub fn frequency(self) -> i32 {
        match self {
            E::Step | E::Swim | E::Flap => 1,
            E::ProjectileLand | E::HitGround | E::Splash | E::Bounce => 2,
            E::ItemInteractFinish | E::ProjectileShoot | E::InstrumentPlay => 3,
            E::EntityAction | E::ElytraGlide | E::Unequip => 4,
            E::EntityDismount | E::Equip => 5,
            E::EntityInteract | E::Shear | E::EntityMount => 6,
            E::EntityDamage => 7,
            E::Drink | E::Eat => 8,
            E::ContainerClose | E::BlockClose | E::BlockDeactivate | E::BlockDetach => 9,
            E::ContainerOpen | E::BlockOpen | E::BlockActivate | E::BlockAttach | E::PrimeFuse | E::NoteBlockPlay => 10,
            E::BlockChange => 11,
            E::BlockDestroy | E::FluidPickup => 12,
            E::BlockPlace | E::FluidPlace => 13,
            E::EntityPlace | E::LightningStrike | E::Teleport => 14,
            E::EntityDie | E::Explode => 15,
            E::Resonate(n) => n as i32,
            _ => 0,
        }
    }

    /// In `#minecraft:vibrations`: every event but these.
    pub(crate) fn is_vibration(self) -> bool {
        !matches!(
            self,
            E::ItemInteractStart | E::JukeboxPlay | E::JukeboxStopPlay | E::SculkSensorTendrilsClicking | E::Shriek
        )
    }

    /// `VibrationSystem.getResonanceEventByFrequency`.
    pub fn resonance(frequency: i32) -> GameEvent {
        E::Resonate(frequency as u8)
    }
}

/// What made a game event: the player acting, or an entity by its id. `Other` is an entity a
/// loaded vibration names that the simulator does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Player,
    Entity(u64),
    /// The item or projectile that `VibrationInfo` holds even after it leaves the level.
    Retained { uid: u64, owner: Option<u64>, projectile: bool, dampens: bool },
    /// A broken block-attached entity, or an armour stand (`stand`), with the entity of its
    /// `getLastDamageSource()`: `by`, or with `by_hand` the player acting.
    Broken { uid: u64, stand: bool, by: Option<u64>, by_hand: bool },
    Other,
}

impl Source {
    /// The entity `uid` that the damage of `by` broke.
    pub(crate) fn broken(uid: u64, stand: bool, by: Option<Source>) -> Source {
        let entity = match by {
            Some(Source::Entity(u)) => Some(u),
            _ => None,
        };
        Source::Broken { uid, stand, by: entity, by_hand: by == Some(Source::Player) }
    }
}

/// `GameEvent.Context`: the entity that made the event and the block state it affected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub source: Option<Source>,
    pub state: Option<StateId>,
}

impl Context {
    pub fn of(source: Option<Source>, state: Option<StateId>) -> Context {
        Context { source, state }
    }

    pub fn state(state: StateId) -> Context {
        Context { source: None, state: Some(state) }
    }

    pub fn source(source: Option<Source>) -> Context {
        Context { source, state: None }
    }
}

/// `VibrationInfo`: the event, its distance to the listener, where it came from and what made it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VibrationInfo {
    pub event: GameEvent,
    pub distance: f32,
    pub pos: [f64; 3],
    pub source: Option<Source>,
    /// `projectileOwnerUuid`: when what made it is a projectile, its owner then.
    pub owner: Option<u64>,
}

/// A sculk sensor's or shrieker's `VibrationSystem.Data`, with the field its block entity keeps
/// beside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listening {
    /// `currentVibration`.
    pub current: Option<VibrationInfo>,
    /// `travelTimeInTicks`.
    pub travel: i32,
    /// `VibrationSelector.currentVibrationData`: the chosen candidate and the game time it came.
    pub candidate: Option<(VibrationInfo, i64)>,
    /// A sensor's `lastVibrationFrequency`, or a shrieker's `warningLevel`.
    pub level: i32,
}

/// Which `VibrationSystem.User` a block entity has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum User {
    Sensor,
    Calibrated,
    Shrieker,
}

impl User {
    /// `getListenerRadius`.
    fn radius(self) -> i32 {
        match self {
            User::Calibrated => 16,
            User::Sensor | User::Shrieker => 8,
        }
    }
}

/// `BlockPos.containing`.
pub(crate) fn containing(v: [f64; 3]) -> Pos {
    Pos::new(v[0].floor() as i32, v[1].floor() as i32, v[2].floor() as i32)
}

/// `Vec3.atCenterOf`.
pub(crate) fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

/// `BlockPos.distSqr`.
fn dist_sqr(a: Pos, b: Pos) -> f64 {
    let (dx, dy, dz) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
    dx * dx + dy * dy + dz * dz
}

/// `VibrationSelector.addCandidate`: the nearest event of a game time wins, and of two as near
/// the one of higher frequency.
fn select_candidate(l: &mut Listening, info: VibrationInfo, time: i64) {
    let replace = match &l.candidate {
        None => true,
        Some((old, tick)) => {
            *tick == time
                && (info.distance < old.distance
                    || info.distance <= old.distance && info.event.frequency() > old.event.frequency())
        }
    };
    if replace {
        l.candidate = Some((info, time));
    }
}

/// `VibrationSystem.getRedstoneStrengthForDistance`.
pub(crate) fn strength_for_distance(distance: f32, radius: i32) -> i32 {
    let scale = 15.0 / radius as f64;
    1.max(15 - (scale * distance as f64).floor() as i32)
}

impl Sim {
    /// `ServerLevel.gameEvent` at the centre of a block.
    pub(crate) fn game_event_at(&mut self, event: GameEvent, pos: Pos, ctx: Context) {
        self.game_event(event, center(pos), ctx);
    }

    /// `ServerLevel.gameEvent` at a position for the player acting.
    pub(crate) fn player_event(&mut self, event: GameEvent, pos: Pos, state: Option<StateId>) {
        self.game_event(event, center(pos), Context::of(Some(self.actor_source()), state));
    }

    /// `GameEventDispatcher.post`: every listener in the sections the event's radius reaches and
    /// within its own radius hears it. Sculk sensors and shriekers handle it at once and in no
    /// order that matters, as each only chooses among what it hears; sculk catalysts, which
    /// hear only living entities dying, are told after them, nearest first
    /// (`DeliveryMode.BY_DISTANCE`).
    pub(crate) fn game_event(&mut self, event: GameEvent, at: [f64; 3], ctx: Context) {
        self.post_to_listeners(event, at, ctx);
        if event == E::EntityDie
            && let Some(Source::Entity(uid) | Source::Broken { uid, stand: true, .. }) = ctx.source
        {
            self.catalysts_hear_death(uid, at);
        }
    }

    /// `post` for every listener but the sculk catalysts.
    fn post_to_listeners(&mut self, event: GameEvent, at: [f64; 3], ctx: Context) {
        let r = event.radius();
        let c = containing(at);
        if self.chunks.on {
            // `getChunkNow` of each, whoever listens there.
            for x in (c.x - r) >> 4..=(c.x + r) >> 4 {
                for z in (c.z - r) >> 4..=(c.z + r) >> 4 {
                    self.chunks.now((x, z));
                }
            }
        }
        let entities = self.entity_listeners();
        if self.bes.listeners.is_empty() && entities.is_empty() {
            return;
        }
        let (lo, hi) = (
            Pos::new((c.x - r) >> 4, (c.y - r) >> 4, (c.z - r) >> 4),
            Pos::new((c.x + r) >> 4, (c.y + r) >> 4, (c.z + r) >> 4),
        );
        let in_sections = |p: Pos| {
            (lo.x..=hi.x).contains(&(p.x >> 4))
                && (lo.y..=hi.y).contains(&(p.y >> 4))
                && (lo.z..=hi.z).contains(&(p.z >> 4))
        };
        // Entities' listeners, in the section of where they listen from: the ones told at once,
        // then the vibration listeners.
        for i in entities {
            if !self.entities[i].alive {
                continue;
            }
            let from = self.listener_position(i);
            let lp = containing(from);
            if !in_sections(lp) || !self.chunks.now((lp.x >> 4, lp.z >> 4)) {
                continue;
            }
            let kind = self.mob_kind(i);
            if let Some(radius) = kind.direct_listener_radius()
                && dist_sqr(lp, c) <= (radius * radius) as f64
            {
                kind.handle_game_event(self, i, event, at);
            }
            if let Some(radius) = kind.vibration_radius()
                && self.entities[i].alive
                && dist_sqr(lp, c) <= (radius * radius) as f64
            {
                self.entity_handle_vibration(i, event, ctx, at);
            }
        }
        if self.bes.listeners.is_empty() {
            return;
        }
        let near: Vec<Pos> = self
            .bes
            .listeners
            .iter()
            .copied()
            .filter(|&p| in_sections(p) && self.chunks.now((p.x >> 4, p.z >> 4)))
            .collect();
        for p in near {
            // `getPostableListenerPosition`.
            let Some(user) = self.vibration_user(p) else { continue };
            if dist_sqr(p, c) <= (user.radius() * user.radius()) as f64 {
                self.handle_game_event(p, user, event, ctx, at);
            }
        }
    }

    /// The mobs with game event listeners of their own.
    fn entity_listeners(&self) -> Vec<usize> {
        (0..self.entities.len())
            .filter(|&i| self.entities[i].alive && self.is_mob(i))
            .filter(|&i| {
                let k = self.mob_kind(i);
                k.vibration_radius().is_some() || k.direct_listener_radius().is_some()
            })
            .collect()
    }

    /// `EntityPositionSource(entity, getEyeHeight())`: where an entity listens from.
    pub(crate) fn listener_position(&self, i: usize) -> [f64; 3] {
        let p = self.entities[i].pos;
        [p[0], p[1] + self.entities[i].eye_height() as f64, p[2]]
    }

    /// `VibrationSystem.Listener.handleGameEvent` for an entity's listener.
    fn entity_handle_vibration(&mut self, i: usize, event: GameEvent, ctx: Context, from: [f64; 3]) {
        let kind = self.mob_kind(i);
        let Some(l) = self.mob(i).vibration.as_ref() else { return };
        if l.current.is_some() || !kind.listens_to(event) || !self.valid_source(event, ctx) {
            return;
        }
        let dest = self.listener_position(i);
        if !kind.can_receive_vibration(self, i, containing(from), event, ctx) || self.occluded(from, dest) {
            return;
        }
        let info = self.vibration_info(event, ctx.source, from, dest);
        let time = self.time as i64;
        if let Some(l) = self.mob_mut(i).vibration.as_mut() {
            select_candidate(l, info, time);
        }
    }

    /// `VibrationSystem.Ticker.tick` for an entity's listener: the chosen candidate of an
    /// earlier game time sets off, travels a tick a block, then is received where the entity is
    /// by then.
    pub(crate) fn entity_vibration_tick(&mut self, i: usize) {
        let time = self.time as i64;
        let Some(l) = self.mob_mut(i).vibration.as_mut() else { return };
        if l.current.is_none()
            && let Some((info, tick)) = l.candidate
            && tick < time
        {
            l.current = Some(info);
            l.travel = info.distance.floor() as i32;
            l.candidate = None;
        }
        let Some(cur) = l.current else { return };
        l.travel = (l.travel - 1).max(0);
        if l.travel <= 0 {
            let origin = containing(cur.pos);
            let dest = containing(self.listener_position(i));
            let distance = dist_sqr(origin, dest).sqrt() as f32;
            let kind = self.mob_kind(i);
            let cur = self.resolve_vibration(cur);
            kind.on_receive_vibration(self, i, origin, cur, distance);
            if self.entities[i].alive
                && let Some(l) = self.mob_mut(i).vibration.as_mut()
            {
                l.current = None;
            }
        }
    }

    /// The user of the listening block entity at `pos`.
    pub(crate) fn vibration_user(&self, pos: Pos) -> Option<User> {
        let info = self.p.info(self.get(pos));
        if info.is_a("CalibratedSculkSensorBlock") {
            Some(User::Calibrated)
        } else if info.is_a("SculkSensorBlock") {
            Some(User::Sensor)
        } else if info.is_a("SculkShriekerBlock") {
            Some(User::Shrieker)
        } else {
            None
        }
    }

    /// The vibration data of the block entity at `pos`.
    pub(crate) fn listening(&self, pos: Pos) -> Option<&Listening> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Listener(l)) => Some(l),
            _ => None,
        }
    }

    fn listening_mut(&mut self, pos: Pos) -> Option<&mut Listening> {
        match self.bes.get_mut(pos).map(|b| &mut b.data) {
            Some(Data::Listener(l)) => Some(l),
            _ => None,
        }
    }

    /// `VibrationSystem.Listener.handleGameEvent`.
    fn handle_game_event(&mut self, pos: Pos, user: User, event: GameEvent, ctx: Context, from: [f64; 3]) {
        let Some(l) = self.listening(pos) else { return };
        if l.current.is_some() || !self.valid_vibration(user, event, ctx) {
            return;
        }
        let dest = center(pos);
        if !self.can_receive_vibration(pos, user, containing(from), event, ctx) || self.occluded(from, dest) {
            return;
        }
        self.schedule_vibration(pos, event, ctx, from, dest);
    }

    /// `VibrationSystem.Listener.forceScheduleVibration`.
    pub(crate) fn force_schedule_vibration(&mut self, pos: Pos, event: GameEvent, ctx: Context, from: [f64; 3]) {
        self.schedule_vibration(pos, event, ctx, from, center(pos));
    }

    /// `scheduleVibration`, with `VibrationSelector.addCandidate`: the nearest event of a game
    /// time wins, and of two as near the one of higher frequency.
    fn schedule_vibration(&mut self, pos: Pos, event: GameEvent, ctx: Context, from: [f64; 3], dest: [f64; 3]) {
        let info = self.vibration_info(event, ctx.source, from, dest);
        let time = self.time as i64;
        let Some(l) = self.listening_mut(pos) else { return };
        select_candidate(l, info, time);
    }

    /// `VibrationSystem.User.isValidVibration`, with the user's `getListenableEvents`.
    fn valid_vibration(&self, user: User, event: GameEvent, ctx: Context) -> bool {
        let listens = match user {
            User::Shrieker => event == E::SculkSensorTendrilsClicking,
            User::Sensor | User::Calibrated => event.is_vibration(),
        };
        listens && self.valid_source(event, ctx)
    }

    /// The rest of `isValidVibration`: what made the event and the state it affected. A
    /// spectator makes none. A crouching player, cat or ocelot (`isSteppingCarefully`) makes
    /// none in `#minecraft:ignore_vibrations_sneaking`.
    fn valid_source(&self, event: GameEvent, ctx: Context) -> bool {
        if matches!(ctx.source, Some(Source::Retained { dampens: true, .. })) {
            return false;
        }
        if let Some(Source::Entity(uid)) = ctx.source
            && let Some(j) = self.find_entity(uid)
        {
            let sneaking_event = matches!(
                event,
                E::HitGround | E::ProjectileShoot | E::Step | E::Swim | E::ItemInteractStart | E::ItemInteractFinish
            );
            if self.is_spectator(j)
                || sneaking_event && self.is_stepping_carefully(j)
                || self.entity_dampens(&self.entities[j])
            {
                return false;
            }
        }
        ctx.state.is_none_or(|s| !self.p.info(s).has_tag("minecraft:dampens_vibrations"))
    }

    /// `Entity.dampensVibrations`: an item whose stack is in `#minecraft:dampens_vibrations`,
    /// and a warden.
    fn entity_dampens(&self, e: &crate::entity::Entity) -> bool {
        match &e.kind {
            crate::entity::EntityKind::Item { stack, .. } => {
                self.p.data.item(&stack.item).is_some_and(|i| i.has_tag("minecraft:dampens_vibrations"))
            }
            crate::entity::EntityKind::Living(l) => l.id == "minecraft:warden",
            _ => false,
        }
    }

    /// `VibrationInfo` keeps a reference to the source, not just its id. A thrown item may be
    /// picked up or a projectile discarded before a sensor passes it on with its click.
    fn vibration_info(&self, event: GameEvent, source: Option<Source>, from: [f64; 3], dest: [f64; 3]) -> VibrationInfo {
        let d = [from[0] - dest[0], from[1] - dest[1], from[2] - dest[2]];
        let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() as f32;
        let mut source = source;
        if let Some(Source::Entity(uid)) = source
            && let Some(j) = self.find_entity(uid)
        {
            let e = &self.entities[j];
            let projectile = crate::projectile::is_projectile(e);
            if projectile || matches!(e.kind, crate::EntityKind::Item { .. }) {
                source = Some(Source::Retained { uid, owner: e.owner, projectile, dampens: self.entity_dampens(e) });
            }
        }
        // Only a projectile has a separate `projectileOwnerUuid`, never a dropped item.
        let owner = match source {
            Some(Source::Retained { projectile: true, owner, .. }) => owner.filter(|&o| self.index_of(o).is_some()),
            _ => None,
        };
        VibrationInfo { event, distance, pos: from, source, owner }
    }

    /// `VibrationInfo.getEntity` and `getProjectileOwner` at receipt: use the source as it is
    /// now, with the saved projectile owner as a fallback if the current owner cannot be found.
    fn resolve_vibration(&self, mut info: VibrationInfo) -> VibrationInfo {
        if let Some(Source::Retained { uid, projectile, .. }) = info.source
            && let Some(j) = self.index_of(uid)
        {
            info.source = Some(Source::Entity(uid));
            if projectile {
                info.owner = self.projectile_owner(j).map(|o| self.entities[o].uid).or(info.owner);
            }
        }
        info.owner = info.owner.filter(|&u| self.index_of(u).is_some());
        info
    }

    /// `VibrationSystem.User.canReceiveVibration` of each user; `at` is where the event came from.
    pub(crate) fn can_receive_vibration(&self, pos: Pos, user: User, at: Pos, event: GameEvent, ctx: Context) -> bool {
        let s = self.get(pos);
        match user {
            // `tryGetPlayer(context.sourceEntity()) != null`.
            User::Shrieker => {
                self.p.data.get(s, "shrieking") != Some("true")
                    && match ctx.source {
                        Some(Source::Player) => true,
                        Some(Source::Entity(u)) => self.shrieker_player_of(u).is_some(),
                        Some(Source::Retained { owner, .. }) => {
                            owner.and_then(|u| self.index_of(u)).is_some_and(|j| self.is_player(j))
                        }
                        // `getLastDamagingEntity`.
                        Some(Source::Broken { by, by_hand, .. }) => {
                            by_hand || by.and_then(|u| self.index_of(u)).is_some_and(|j| self.is_player(j))
                        }
                        _ => false,
                    }
            }
            User::Calibrated => {
                // `getBackSignal`.
                let d = self.p.dir(s, crate::blocks::P::Facing).opposite();
                let wanted = self.signal(pos.offset(d), d);
                (wanted == 0 || event.frequency() == wanted) && self.sensor_can_receive(s, pos, at, event)
            }
            User::Sensor => self.sensor_can_receive(s, pos, at, event),
        }
    }

    /// `SculkSensorBlockEntity.VibrationUser.canReceiveVibration`.
    fn sensor_can_receive(&self, s: StateId, pos: Pos, at: Pos, event: GameEvent) -> bool {
        if at == pos && matches!(event, E::BlockDestroy | E::BlockPlace) {
            false
        } else {
            event.frequency() != 0 && self.sensor_can_activate(s)
        }
    }

    /// `VibrationSystem.Listener.isOccluded`: whether wool lies across every line to the
    /// listener, from the source block's centre nudged toward each side.
    fn occluded(&self, origin: [f64; 3], dest: [f64; 3]) -> bool {
        let from = center(containing(origin));
        let to = center(containing(dest));
        Dir::ALL.iter().all(|&d| {
            let step = Pos::new(0, 0, 0).offset(d);
            let n = 1.0e-5f32 as f64;
            let nudged = [from[0] + step.x as f64 * n, from[1] + step.y as f64 * n, from[2] + step.z as f64 * n];
            crate::entity::traverse_blocks(nudged, to, |p| {
                self.p.info(self.get(p)).has_tag("minecraft:occludes_vibration_signals")
            })
            .is_some()
        })
    }

    /// `VibrationSystem.Ticker.tick`: the chosen candidate of an earlier game time sets off,
    /// travels a tick a block, then is received.
    pub(crate) fn vibration_tick(&mut self, pos: Pos) {
        let time = self.time as i64;
        let Some(l) = self.listening_mut(pos) else { return };
        if l.current.is_none()
            && let Some((info, tick)) = l.candidate
            && tick < time
        {
            // `trySelectAndScheduleVibration`, with `calculateTravelTimeInTicks`.
            l.current = Some(info);
            l.travel = info.distance.floor() as i32;
            l.candidate = None;
            self.block_entity_changed(pos);
        }
        let Some(l) = self.listening_mut(pos) else { return };
        let Some(cur) = l.current else { return };
        l.travel = (l.travel - 1).max(0);
        if l.travel > 0 {
            self.block_entity_changed(pos);
        } else {
            // `receiveVibration` waits until the chunks around the listener tick.
            if !self.adjacent_chunks_ticking(pos) {
                return;
            }
            let origin = containing(cur.pos);
            let distance = dist_sqr(origin, pos).sqrt() as f32;
            let cur = self.resolve_vibration(cur);
            self.receive_vibration(pos, origin, cur, distance);
            if let Some(l) = self.listening_mut(pos) {
                l.current = None;
                self.block_entity_changed(pos);
            }
        }
    }

    /// `VibrationSystem.User.onReceiveVibration` of each user.
    fn receive_vibration(&mut self, pos: Pos, _origin: Pos, info: VibrationInfo, distance: f32) {
        let (event, source) = (info.event, info.source);
        let s = self.get(pos);
        match self.vibration_user(pos) {
            Some(user @ (User::Sensor | User::Calibrated)) => {
                if self.sensor_can_activate(s) {
                    let frequency = event.frequency();
                    if let Some(l) = self.listening_mut(pos) {
                        l.level = frequency;
                    }
                    let power = strength_for_distance(distance, user.radius());
                    self.sensor_activate(source, s, pos, power, frequency);
                }
            }
            Some(User::Shrieker) => self.shrieker_hear(pos, source, info.owner),
            None => {}
        }
    }

    /// Reads a listener's saved `listener` and `last_vibration_frequency` or `warning_level`.
    pub(crate) fn load_listening(&self, tag: &Nbt) -> Listening {
        let Nbt::Compound(m) = tag else { return Listening::default() };
        let int = |v: Option<&Nbt>| match v {
            Some(Nbt::Byte(n)) => Some(*n as i64),
            Some(Nbt::Short(n)) => Some(*n as i64),
            Some(Nbt::Int(n)) => Some(*n as i64),
            Some(Nbt::Long(n)) => Some(*n),
            _ => None,
        };
        let info = |v: Option<&Nbt>| {
            let Some(Nbt::Compound(e)) = v else { return None };
            let Some(Nbt::String(id)) = e.get("game_event") else { return None };
            let event = GameEvent::from_id(id)?;
            let distance = match e.get("distance") {
                Some(Nbt::Float(f)) => *f,
                Some(Nbt::Double(f)) => *f as f32,
                _ => return None,
            };
            let pos = match e.get("pos") {
                Some(Nbt::List(l)) if l.len() == 3 => {
                    let d = |n: &Nbt| match n {
                        Nbt::Double(f) => *f,
                        Nbt::Float(f) => *f as f64,
                        _ => 0.0,
                    };
                    [d(&l[0]), d(&l[1]), d(&l[2])]
                }
                _ => return None,
            };
            // Found by its UUID when the vibration arrives, as one that left the level is.
            let source = e.get("source").map(|v| match self.entity_by_uuid(v) {
                Some(uid) => {
                    let projectile = self.index_of(uid).is_some_and(|j| crate::projectile::is_projectile(&self.entities[j]));
                    Source::Retained { uid, owner: None, projectile, dampens: false }
                }
                None => Source::Other,
            });
            let owner = e.get("projectile_owner").and_then(|v| self.entity_by_uuid(v));
            Some(VibrationInfo { event, distance, pos, source, owner })
        };
        let level = int(m.get("last_vibration_frequency").or(m.get("warning_level"))).unwrap_or(0) as i32;
        let Some(Nbt::Compound(l)) = m.get("listener") else { return Listening { level, ..Default::default() } };
        let candidate = match l.get("selector") {
            Some(Nbt::Compound(sel)) => info(sel.get("event")).map(|i| (i, int(sel.get("tick")).unwrap_or(-1))),
            _ => None,
        };
        Listening {
            current: info(l.get("event")),
            travel: int(l.get("event_delay")).unwrap_or(0) as i32,
            candidate,
            level,
        }
    }
}
