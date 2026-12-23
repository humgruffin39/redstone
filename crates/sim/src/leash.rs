//! `Leashable`: mobs and boats on a lead, held by a player, a knot on a fence or another entity.
//! `tickLeash` pulls what strays from its holder with springs and snaps the lead at the end, and
//! players tie, untie and cut leads (`Entity.interact`, `LeashFenceKnotEntity.interact`,
//! `LeadItem.bindPlayerMobs`). A saved leash finds its holder in the first ticks.

use crate::Sim;
use crate::actor::UseResult;
use crate::attached::AttachedKind;
use crate::entity::EntityKind;
use crate::living::{Slot, y_rot_vec};
use crate::mob::goal::Flags;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

type V = [f64; 3];

/// What `LeashData.CODEC` reads: the holder's entity id, or the fence of its knot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SavedLeash {
    Holder(u64),
    Knot(Pos),
}

/// `Leashable.ENTITY_ATTACHMENT_POINT` and `LEASHER_ATTACHMENT_POINT`, in parts of the size.
const LEASHED_POINT: [V; 1] = [[0.0, 0.5, 0.5]];
const HOLDER_POINT: [V; 1] = [[0.0, 0.5, 0.0]];
/// `SHARED_QUAD_ATTACHMENT_POINTS`.
const QUAD_POINTS: [V; 4] = [[-0.5, 0.5, 0.5], [-0.5, 0.5, -0.5], [0.5, 0.5, -0.5], [0.5, 0.5, 0.5]];
/// `AXIS_SPECIFIC_ELASTICITY`.
const ELASTICITY: V = [0.8, 0.2, 0.8];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `Vec3.normalize`.
fn normalize(v: V) -> V {
    let d = dot(v, v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { v.map(|c| c / d) }
}

fn center(b: [f64; 6]) -> V {
    [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0]
}

/// `computeDampenedSpringInteraction`: the force and torque of one lead longer than `slack`.
fn spring(pivot: V, at: V, slack: f64, motion: V, lever: V) -> Option<(V, f64)> {
    let d = sub(at, pivot);
    let distance = dot(d, d).sqrt();
    if distance < slack {
        return None;
    }
    let mut force = normalize(sub(pivot, at)).map(|c| c * (distance - slack));
    let torque = lever[2] * force[0] - lever[0] * force[2];
    if dot(motion, force) >= 0.0 {
        force = force.map(|c| c * 0.3f32 as f64);
    }
    Some((force, torque))
}

impl Sim {
    /// `getLeashHolder`, by entity id.
    pub(crate) fn leash_holder(&self, i: usize) -> Option<u64> {
        match &self.entities[i].kind {
            EntityKind::Living(l) => l.mob.as_ref().and_then(|m| m.leash_holder),
            EntityKind::Boat(b) => b.leash_holder,
            _ => None,
        }
    }

    /// `readLeashData`: the leash takes hold in `tickLeash`.
    pub(crate) fn read_leash(&mut self, i: usize, tag: Option<&Nbt>) {
        self.remove_leash(i);
        self.entities[i].saved_leash = match tag {
            Some(Nbt::Compound(m)) => m.get("UUID").and_then(|u| {
                self.meet_uuids(u);
                self.entity_by_uuid(u).map(SavedLeash::Holder)
            }),
            Some(v) => crate::load::block_pos(v).map(SavedLeash::Knot),
            None => None,
        };
    }

    /// `restoreLeashFromSave`: a holder not found in 100 ticks leaves a lead.
    fn restore_leash(&mut self, i: usize) {
        let holder = match self.entities[i].saved_leash {
            None => return,
            Some(SavedLeash::Holder(uid)) => self.index_of(uid),
            Some(SavedLeash::Knot(pos)) => self.knot_at(pos).or_else(|| {
                let uid = self.summon_leash_knot(pos);
                self.index_of(uid)
            }),
        };
        if let Some(h) = holder {
            self.leash_to(i, h);
        } else if self.entities[i].ticks > 100 {
            let at = self.entities[i].pos;
            let lead = self.stack_of("minecraft:lead");
            self.spawn_item(at, lead, 10);
            self.entities[i].saved_leash = None;
        }
    }

    /// `LeashFenceKnotEntity.getKnot`.
    fn knot_at(&self, pos: Pos) -> Option<usize> {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x - 1.0, y - 1.0, z - 1.0, x + 1.0, y + 1.0, z + 1.0];
        let here = |e: &crate::Entity| matches!(&e.kind, EntityKind::Attached(a) if a.kind == AttachedKind::LeashKnot && a.pos == pos);
        self.entities_in(&area, here).first().copied()
    }

    fn put_leash_holder(&mut self, i: usize, holder: Option<u64>) {
        self.entities[i].saved_leash = None;
        match &mut self.entities[i].kind {
            EntityKind::Living(l) => {
                if let Some(m) = &mut l.mob {
                    m.leash_holder = holder;
                }
            }
            EntityKind::Boat(b) => b.leash_holder = holder,
            _ => {}
        }
    }

    /// Whether the entity's class is `Leashable`.
    pub(crate) fn leashable(&self, i: usize) -> bool {
        self.is_mob(i) || matches!(self.entities[i].kind, EntityKind::Boat(_))
    }

    /// `Leashable.canBeLeashed`, with the types' own.
    pub(crate) fn can_be_leashed(&self, i: usize) -> bool {
        if !self.is_mob(i) {
            return self.leashable(i);
        }
        let class = |c| self.entity_is_class(i, c);
        // `isMobControlled`: the first passenger is a mob, of any type.
        let mob_steers =
            || self.entities[i].passengers.first().and_then(|&u| self.index_of(u)).is_some_and(|j| self.is_mob(j));
        let aggravated = || {
            use crate::mob::brain::Memory;
            self.mob(i).brain.as_ref().is_some_and(|b| b.has_memory(Memory::AngryAt) || b.has_memory(Memory::AttackTarget))
        };
        match self.living(i).id.as_str() {
            "minecraft:wolf" => !self.neutral_is_angry(i),
            "minecraft:nautilus" => !aggravated(),
            "minecraft:zombie_nautilus" => !aggravated() && !mob_steers(),
            "minecraft:camel_husk" => !mob_steers(),
            "minecraft:zombie_horse" => self.mob_ext::<crate::mob::kinds::HorseExt>(i).is_some_and(|e| e.tamed) || !mob_steers(),
            "minecraft:sulfur_cube" => self.living(i).item(Slot::Body).is_some(),
            "minecraft:turtle" | "minecraft:panda" => false,
            "minecraft:dolphin" | "minecraft:axolotl" | "minecraft:zoglin" | "minecraft:hoglin" => true,
            _ if class("Squid") || class("TamableAnimal") => true,
            _ if ["AbstractVillager", "WaterAnimal", "AgeableWaterCreature", "AmbientCreature"].iter().any(|c| class(c)) => {
                false
            }
            _ => !crate::mob::kinds::is_enemy(self, i),
        }
    }

    /// `supportQuadLeash`: four leads to a holder that takes them.
    fn supports_quad_leash(&self, i: usize) -> bool {
        match self.entities[i].kind {
            EntityKind::Boat(_) => true,
            _ => {
                self.entity_is_class(i, "Sniffer")
                    || self.entity_is_class(i, "AbstractHorse") && !self.entity_is_class(i, "Llama")
            }
        }
    }

    /// `supportQuadLeashAsHolder`, which is true of the same types whose leads are longer.
    fn is_ghastly(&self, i: usize) -> bool {
        self.entity_is_class(i, "Ghast") || self.entity_is_class(i, "HappyGhast")
    }

    /// `leashElasticDistance` and `leashSnapDistance`.
    fn leash_distances(&self, i: usize) -> (f64, f64) {
        if self.is_ghastly(i) { (10.0, 16.0) } else { (6.0, 12.0) }
    }

    /// `leashDistanceTo`: between the middles of the boxes.
    fn leash_distance(&self, i: usize, j: usize) -> f64 {
        let d = sub(center(self.entities[i].aabb()), center(self.entities[j].aabb()));
        dot(d, d).sqrt()
    }

    /// `canHaveALeashAttachedTo`.
    fn can_leash_to(&self, i: usize, holder: usize) -> bool {
        i != holder && self.leash_distance(i, holder) <= self.leash_distances(i).1 && self.can_be_leashed(i)
    }

    /// `Leashable.leashableInArea` of those held by `holder`: within 16 blocks of `at` each way.
    fn leashed_to(&self, holder: u64, at: V) -> Vec<usize> {
        let area = [at[0] - 16.0, at[1] - 16.0, at[2] - 16.0, at[0] + 16.0, at[1] + 16.0, at[2] + 16.0];
        self.entities_in(&area, |_| true).into_iter().filter(|&k| self.leash_holder(k) == Some(holder)).collect()
    }

    /// `Leashable.leashableLeashedTo`.
    fn leashed_to_entity(&self, j: usize) -> Vec<usize> {
        self.leashed_to(self.entities[j].uid, center(self.entities[j].aabb()))
    }

    /// `Entity.shearOffAllLeashConnections`, whose sound is not simulated, so
    /// `dropAllLeashConnections`: the leashes of what is leashed to entity `j` and its own are
    /// dropped, each leaving a lead; then a `shear` game event. Returns whether any was.
    pub(crate) fn shear_off_all_leash_connections(&mut self, j: usize, player: Option<u64>) -> bool {
        let leashed = self.leashed_to_entity(j);
        let mut dropped = !leashed.is_empty();
        if self.leash_holder(j).is_some() {
            self.drop_leash(j);
            dropped = true;
        }
        for k in leashed {
            self.drop_leash(k);
        }
        if dropped {
            let at = self.entities[j].pos;
            self.game_event(GameEvent::Shear, at, Context::of(player.map(Source::Entity), None));
        }
        dropped
    }

    /// `Leashable.dropLeash()`: off its holder, leaving a lead where it is.
    pub(crate) fn drop_leash(&mut self, k: usize) {
        self.take_leash_off(k, true);
    }

    /// `Leashable.removeLeash()`: off its holder, the lead gone.
    pub(crate) fn remove_leash(&mut self, k: usize) {
        self.take_leash_off(k, false);
    }

    /// `Leashable.dropLeash(entity, sendPacket, dropLead)`.
    fn take_leash_off(&mut self, k: usize, drop_lead: bool) {
        let Some(holder) = self.leash_holder(k) else { return };
        self.put_leash_holder(k, None);
        self.entities[k].leash_momentum = 0.0;
        // `Mob.onLeashRemoved`.
        if self.is_mob(k) {
            self.mob_mut(k).clear_home();
        }
        if drop_lead {
            let at = self.entities[k].pos;
            let lead = self.stack_of("minecraft:lead");
            self.spawn_item(at, lead, 10);
        }
        self.leashee_removed(holder);
    }

    /// `notifyLeasheeRemoved`: a knot holding no other leash goes.
    fn leashee_removed(&mut self, holder: u64) {
        let Some(h) = self.index_of(holder) else { return };
        if self.is_leash_knot(h) && self.leashed_to_entity(h).is_empty() {
            self.remove_entity(h);
        }
    }

    fn is_leash_knot(&self, i: usize) -> bool {
        matches!(&self.entities[i].kind, EntityKind::Attached(a) if a.kind == AttachedKind::LeashKnot)
    }

    /// Ties the mob or boat `entity` to `holder`, as `/execute ... leash` or a lead would, without
    /// a check of the distance or the type. False when either is missing or cannot be leashed.
    pub fn set_leashed_to(&mut self, entity: u64, holder: u64) -> bool {
        let (Some(i), Some(h)) = (self.index_of(entity), self.index_of(holder)) else { return false };
        if i == h || !self.leashable(i) {
            return false;
        }
        self.leash_to(i, h);
        true
    }

    /// The entity id of what holds the leash of `entity`.
    pub fn leash_holder_of(&self, entity: u64) -> Option<u64> {
        self.leash_holder(self.index_of(entity)?)
    }

    /// `Leashable.setLeashedTo`: the old holder is told, and the entity gets off its vehicle.
    pub(crate) fn leash_to(&mut self, i: usize, holder: usize) {
        let uid = self.entities[holder].uid;
        let old = self.leash_holder(i);
        self.put_leash_holder(i, Some(uid));
        if let Some(old) = old.filter(|&o| o != uid) {
            self.leashee_removed(old);
        }
        if self.entities[i].vehicle.is_some() {
            self.entity_stop_riding(i);
        }
    }

    /// `Leashable.tickLeash`, at the end of `Entity.baseTick`.
    pub(crate) fn tick_leash(&mut self, i: usize) {
        self.restore_leash(i);
        let Some(holder) = self.leash_holder(i) else { return };
        // `canInteractWithLevel` of both.
        let h = self.index_of(holder).filter(|&h| self.is_alive(h) && !self.is_spectator(h));
        let Some(h) = h.filter(|_| self.is_alive(i)) else {
            if self.rule_on("entity_drops", true) {
                self.drop_leash(i);
            } else {
                self.remove_leash(i);
            }
            return;
        };
        let distance = self.leash_distance(i, h);
        let (elastic, snap) = self.leash_distances(i);
        let pathfinder = self.entity_is_class(i, "PathfinderMob");
        // `whenLeashedTo`: a `PathfinderMob` makes its home there; `notifyLeashHolder` only shows.
        if pathfinder {
            let home = self.entities[h].block_pos();
            self.mob_mut(i).restrict_to(home, elastic as i32 - 1);
        }
        // The snap below may take the leash data off the entity, but its momentum turns it still.
        let mut momentum = self.entities[i].leash_momentum;
        if distance > snap {
            // `leashTooFarBehaviour`.
            self.drop_leash(i);
            if self.is_mob(i) {
                self.mob_mut(i).goals.set_control_flag(Flags::MOVE, false);
            }
        } else if distance > elastic - self.entities[h].size().0 as f64 - self.entities[i].size().0 as f64
            && let Some(torque) = self.leash_pull(i, h, elastic)
        {
            momentum += 10.0 * torque;
            // `onElasticLeashPull`, which first runs `checkFallDistanceAccumulation`.
            let e = &mut self.entities[i];
            if e.vel[1] > -0.5 && e.fall_distance > 1.0 {
                e.fall_distance = 1.0;
            }
            if self.is_mob(i) {
                self.mob_kind(i).on_elastic_leash_pull(self, i);
            }
        } else if pathfinder {
            self.leash_follow(i, h);
        }
        let friction = if self.entities[i].on_ground {
            self.friction_below(i) * 0.91f32
        } else if self.entities[i].in_water > 0.0 || self.entities[i].in_lava > 0.0 {
            0.8
        } else {
            0.91
        };
        let turn = |y_rot: &mut f32| *y_rot = (*y_rot as f64 - momentum) as f32;
        match &mut self.entities[i].kind {
            EntityKind::Living(l) => turn(&mut l.y_rot),
            EntityKind::Boat(b) => turn(&mut b.y_rot),
            _ => {}
        }
        if self.leash_holder(i).is_some() {
            self.entities[i].leash_momentum = momentum * friction as f64;
        }
    }

    /// `PathfinderMob.closeRangeLeashBehaviour`: it walks up to within two blocks of the holder.
    fn leash_follow(&mut self, i: usize, h: usize) {
        // `shouldStayCloseToLeashHolder`.
        if matches!(self.living(i).id.as_str(), "minecraft:allay" | "minecraft:happy_ghast") || self.is_panicking(i) {
            return;
        }
        self.mob_mut(i).goals.set_control_flag(Flags::MOVE, true);
        let (at, to) = (self.entities[i].pos, self.entities[h].pos);
        let d = sub(to, at);
        let distance = dot(d, d).sqrt() as f32;
        let d = normalize(d).map(|c| c * (distance - 2.0).max(0.0) as f64);
        // `followLeashSpeed`.
        let speed = if self.entity_is_class(i, "Llama") { 2.0 } else { 1.0 };
        self.mob_move_to(i, [at[0] + d[0], at[1] + d[1], at[2] + d[2]], speed);
    }

    /// `checkElasticInteractions`: pulls entity `i` by its taut leads and gives the torque, or
    /// `None` when all are slack.
    fn leash_pull(&mut self, i: usize, h: usize, slack: f64) -> Option<f64> {
        let quad = self.is_ghastly(h) && self.supports_quad_leash(i);
        let (mine, theirs): (&[V], &[V]) =
            if quad { (&QUAD_POINTS, &QUAD_POINTS) } else { (&LEASHED_POINT, &HOLDER_POINT) };
        let motion = self.holder_movement(i);
        let anchor = |k: usize, point: V| {
            let (w, ht) = self.entities[k].size();
            let v = [point[0] * w as f64, point[1] * ht as f64, point[2] * w as f64];
            y_rot_vec(v, -(self.entity_y_rot(k) * (std::f32::consts::PI / 180.0)))
        };
        let add = |a: V, b: V| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let (mut force, mut torque, mut taut) = ([0.0; 3], 0.0, false);
        for (&a, &b) in mine.iter().zip(theirs) {
            let lever = anchor(i, a);
            let at = add(self.entities[i].pos, lever);
            let pivot = add(self.entities[h].pos, anchor(h, b));
            if let Some((f, t)) = spring(pivot, at, slack, motion, lever) {
                force = add(force, f);
                torque += t;
                taut = true;
            }
        }
        if !taut {
            return None;
        }
        let scale = if quad { 0.25 } else { 1.0 };
        let relative = sub(self.holder_movement(h), self.known_movement(i));
        let v = &mut self.entities[i].vel;
        for k in 0..3 {
            v[k] += force[k] * scale * ELASTICITY[k] + relative[k] * 0.11;
        }
        Some(torque * scale)
    }

    /// `Leashable.getHolderMovement`: none for a mob without AI.
    fn holder_movement(&self, i: usize) -> V {
        if self.is_mob(i) && self.mob(i).no_ai { [0.0; 3] } else { self.known_movement(i) }
    }

    /// `getControllingPassenger` when it is a player.
    pub(crate) fn controlling_player(&self, v: usize) -> Option<usize> {
        match &self.entities[v].kind {
            EntityKind::Boat(_) => {
                self.entities[v].passengers.first().and_then(|&u| self.index_of(u)).filter(|&p| self.is_player(p))
            }
            EntityKind::Living(l) if l.mob.is_some() => self.mob_kind(v).controlling_player(self, v),
            _ => None,
        }
    }

    /// `Entity.canSimulateMovement` on the server: always for a player
    /// (`AUTHORITATIVE_SIDE_AND_SERVER`), and for the rest unless a player steers it.
    pub(crate) fn can_simulate_movement(&self, i: usize) -> bool {
        self.is_player(i) || self.controlling_player(i).is_none()
    }

    /// `getKnownMovement`: a player's is what its client last moved it by, or its vehicle's when
    /// it does not steer it; a steered vehicle's is its rider's. A minecart's is no more than 0.4
    /// either way across (`OldMinecartBehavior.getKnownMovement`), but for the experiment's.
    pub(crate) fn known_movement(&self, i: usize) -> V {
        let own = |p: usize| self.player_state(p).map_or([0.0; 3], |s| s.known_movement);
        if self.is_player(i) {
            return match self.entities[i].vehicle.and_then(|u| self.index_of(u)) {
                Some(v) if self.controlling_player(v) != Some(i) => self.known_movement(v),
                _ => own(i),
            };
        }
        match self.controlling_player(i) {
            Some(p) if self.is_alive(i) => own(p),
            _ if matches!(self.entities[i].kind, EntityKind::Minecart(_)) && !self.rules.minecart_improvements => {
                let v = self.entities[i].vel;
                if v.iter().any(|c| c.is_nan()) { [0.0; 3] } else { [v[0].clamp(-0.4, 0.4), v[1], v[2].clamp(-0.4, 0.4)] }
            }
            _ => self.entities[i].vel,
        }
    }

    /// `getKnownSpeed`: as `getKnownMovement`, but by how far an entity went rather than its speed.
    pub(crate) fn known_speed(&self, i: usize) -> V {
        if self.is_player(i) {
            return match self.entities[i].vehicle.and_then(|u| self.index_of(u)) {
                Some(v) if self.controlling_player(v) != Some(i) => self.known_speed(v),
                _ => self.known_movement(i),
            };
        }
        match self.controlling_player(i) {
            Some(_) if self.is_alive(i) => self.known_movement(i),
            _ => match &self.entities[i].kind {
                EntityKind::ShulkerBullet(b) => b.known_speed,
                _ => self.entities[i].last_known_speed,
            },
        }
    }

    // Players.

    /// `Entity.interact`: what a click does to any entity, before its own reaction: a sneaking
    /// player ties what it holds to it, shears cut its leads, its holder takes the lead off, and a
    /// lead leashes it to the player. Shears also take a mob's equipment.
    pub(crate) fn leash_interact(&mut self, i: usize, p: usize, hand: Slot) -> bool {
        let player = self.entities[p].uid;
        let sneaks = self.player_state(p).is_some_and(|s| s.crouching);
        let baby = self.is_living(i) && self.living(i).is_baby();
        if sneaks && self.leashable(i) && self.can_be_leashed(i) && self.is_alive(i) && !baby {
            let held = self.leashed_to(player, center(self.entities[i].aabb()));
            if self.tie_all(&held, i) {
                let at = self.entities[i].block_pos();
                self.game_event_at(GameEvent::EntityAction, at, Context::of(Some(Source::Entity(player)), None));
                return true;
            }
        }
        let item = self.living(p).item(hand).map(|s| s.item.clone());
        let holds = |id: &str| item.as_deref() == Some(id);
        if holds("minecraft:shears") && self.shear_off_all_leash_connections(i, Some(player)) {
            self.player_hurt_held(p, hand, 1);
            return true;
        }
        if self.is_mob(i) && self.shears_take_equipment(i, p, hand) {
            return true;
        }
        if !self.is_alive(i) || !self.leashable(i) {
            return false;
        }
        let holder = self.leash_holder(i);
        if holder == Some(player) {
            if self.is_creative(p) {
                self.remove_leash(i);
            } else {
                self.drop_leash(i);
            }
            let at = self.entities[i].pos;
            self.game_event(GameEvent::EntityInteract, at, Context::of(Some(Source::Entity(player)), None));
            return true;
        }
        let of_player = holder.and_then(|u| self.index_of(u)).is_some_and(|h| self.is_player(h));
        if holds("minecraft:lead") && !of_player && self.can_leash_to(i, p) {
            self.drop_leash(i);
            self.leash_to(i, p);
            // `shrink`: `Player.interactOn` gives it back to a creative player.
            self.player_consume(p, hand, 1);
            return true;
        }
        false
    }

    /// Ties each of `leashed` that can be to entity `h`. Returns whether any was.
    fn tie_all(&mut self, leashed: &[usize], h: usize) -> bool {
        let mut any = false;
        for &k in leashed {
            if self.can_leash_to(k, h) {
                self.leash_to(k, h);
                any = true;
            }
        }
        any
    }

    /// `LeashFenceKnotEntity.interact`: the player ties what it holds to the knot, or takes over
    /// what the knot holds.
    pub(crate) fn knot_interact(&mut self, knot: usize, p: usize, hand: Slot) -> bool {
        let shears = self.living(p).item(hand).is_some_and(|s| s.item == "minecraft:shears");
        if shears && self.leash_interact(knot, p, hand) {
            return true;
        }
        let held = self.leashed_to_entity(p);
        let mut moved = self.tie_all(&held, knot);
        if !moved && !self.player_state(p).is_some_and(|s| s.crouching) {
            let tied = self.leashed_to_entity(knot);
            moved = self.tie_all(&tied, p);
        }
        if !moved {
            return self.leash_interact(knot, p, hand);
        }
        let at = self.entities[knot].pos;
        let by = Source::Entity(self.entities[p].uid);
        self.game_event(GameEvent::BlockAttach, at, Context::of(Some(by), None));
        true
    }

    /// `LeadItem.bindPlayerMobs`: ties what player `p` holds to a knot on the fence at `pos`.
    pub(crate) fn bind_player_mobs(&mut self, p: usize, pos: Pos) -> bool {
        let player = self.entities[p].uid;
        let held = self.leashed_to(player, [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5]);
        if held.is_empty() {
            return false;
        }
        let there = self.knot_at(pos);
        let knot = match there {
            Some(k) => k,
            None => {
                let uid = self.summon_leash_knot(pos);
                let Some(k) = self.index_of(uid) else { return false };
                k
            }
        };
        if self.tie_all(&held, knot) {
            self.game_event_at(GameEvent::BlockAttach, pos, Context::of(Some(Source::Entity(player)), None));
            return true;
        }
        if there.is_none() {
            self.remove_entity(knot);
        }
        false
    }

    /// A player uses (right-clicks) an entity with the item in `hand`, as `handleInteract` and
    /// `Player.interactOn` do. Returns whether the click was used.
    pub fn player_interact(&mut self, player: u64, entity: u64, hand: Slot) -> bool {
        // An armor stand gives up what is at the height clicked; the middle is as good as any.
        let height = self.index_of(entity).map_or(0.0, |i| self.entities[i].size().1 as f64 / 2.0);
        self.player_interact_at(player, entity, hand, height)
    }

    /// [`Sim::player_interact`] with the click `height` above the entity's feet, which picks what
    /// an armor stand gives up.
    pub fn player_interact_at(&mut self, player: u64, entity: u64, hand: Slot, height: f64) -> bool {
        let (Some(p), Some(i)) = (self.index_of(player), self.index_of(entity)) else { return false };
        let Some(state) = self.player_state(p) else { return false };
        // `ServerGamePacketListenerImpl.handleInteract`.
        let spectator = state.spectator;
        if !self.entities[i].alive
            || !self.border.contains_block(self.entities[i].block_pos())
            || !self.in_entity_range(p, i, 3.0)
        {
            return false;
        }
        if spectator {
            // Its menu shows, but the click passes.
            self.player_open_vehicle(player, entity);
            return false;
        }
        // `Player.interactOn`: an item on cooldown does nothing.
        if self.living(p).item(hand).is_some_and(|st| self.player_on_cooldown(p, st)) {
            return false;
        }
        let used = self.interact_with(p, i, hand, height);
        if used == UseResult::Success
            && let Some(p) = self.index_of(player).filter(|&p| self.is_player(p))
        {
            self.player_swing_and_reset(p);
        }
        matches!(used, UseResult::Success | UseResult::Consume)
    }

    /// `DyeItem.interactLivingEntity`, which `Player.interactOn` turns to when the sheep itself
    /// does nothing.
    fn dye_interact(&mut self, i: usize, p: usize, hand: Slot) -> bool {
        let Some(st) = self.living(p).item(hand).filter(|s| s.count > 0) else { return false };
        let Some(color) = st.item.strip_suffix("_dye").map(str::to_string) else { return false };
        let (player, entity) = (self.entities[p].uid, self.entities[i].uid);
        // The click may have taken the mob away.
        if !self.dye_sheep(entity, &color) {
            return false;
        }
        self.player_consume(p, hand, 1);
        let at = self.entities[i].pos;
        self.game_event(GameEvent::EntityInteract, at, Context::of(Some(Source::Entity(player)), None));
        true
    }

    /// `Entity.interact` of each kind of entity.
    fn interact_with(&mut self, p: usize, i: usize, hand: Slot, height: f64) -> UseResult {
        let (player, entity) = (self.entities[p].uid, self.entities[i].uid);
        let sneaks = self.player_state(p).is_some_and(|s| s.crouching);
        if self.is_mob(i) {
            return (self.interact_mob(entity, player, hand) || self.dye_interact(i, p, hand)).into();
        }
        if self.is_leash_knot(i) {
            return self.knot_interact(i, p, hand).into();
        }
        match &self.entities[i].kind {
            // `AbstractBoat.interact`, then `AbstractChestBoat`'s.
            EntityKind::Boat(b) => {
                let (free, chest) = (b.out_of_control < 60.0, b.items.is_some());
                let used = self.leash_interact(i, p, hand)
                    || !sneaks && free && self.entity_start_riding(p, i, false)
                    || chest && self.player_open_vehicle(player, entity);
                used.into()
            }
            // `Minecart.interact`, whose empty seat uses the click even if the player cannot sit.
            EntityKind::Minecart(c) if c.kind == crate::minecart::CartKind::Minecart => {
                if sneaks || !self.entities[i].passengers.is_empty() {
                    return UseResult::Pass;
                }
                if self.entity_start_riding(p, i, false) { UseResult::Success } else { UseResult::Consume }
            }
            // `MinecartFurnace.interact`: used even when it takes no fuel.
            EntityKind::Minecart(c) if c.kind == crate::minecart::CartKind::Furnace => {
                if let Some(st) = self.living(p).item(hand).cloned().filter(|s| s.count > 0) {
                    let from = self.entities[p].pos;
                    if self.fuel_furnace_minecart(entity, from, &st.item) {
                        self.player_consume(p, hand, 1);
                    }
                }
                UseResult::Success
            }
            EntityKind::Minecart(c) if c.items.items.len() > 0 => self.player_open_vehicle(player, entity).into(),
            EntityKind::Attached(a) => match a.kind {
                AttachedKind::ItemFrame { fixed: true, .. } => UseResult::Pass,
                AttachedKind::ItemFrame { .. } => self.frame_interact(i, p, hand),
                // `Cushion.interact`.
                AttachedKind::Cushion { .. } => {
                    if sneaks || !self.entities[i].passengers.is_empty() {
                        UseResult::Pass
                    } else if self.entity_start_riding(p, i, false) {
                        UseResult::Success
                    } else {
                        UseResult::Consume
                    }
                }
                _ => UseResult::Pass,
            },
            // `Interaction.interact` only records who clicked it, and when.
            EntityKind::Interaction { .. } => {
                let by = (self.entities[p].uid, self.game_time() as i64);
                if let EntityKind::Interaction { interaction, .. } = &mut self.entities[i].kind {
                    *interaction = Some(by);
                }
                UseResult::Consume
            }
            EntityKind::Living(l) if l.armor_stand.is_some() => self.armor_stand_interact(i, p, hand, height),
            _ => UseResult::Pass,
        }
    }
}
