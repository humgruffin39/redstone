//! `/teleport`, `/rotate` and `/ride`.

use super::args::{ArgType, Value};
use super::reader::{CommandError, Parsed};
use super::source::{Anchor, Source};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::minecart::wrap_degrees;
use crate::portal::Transition;

/// Where `LookAt` looks.
type Look = fn(&mut Sim, &Context) -> Parsed<LookAt>;

/// `LookAt.LookAtEntity` and `LookAt.LookAtPosition`.
#[derive(Clone, Copy)]
enum LookAt {
    Entity(u64, Anchor),
    Position([f64; 3]),
}

impl LookAt {
    /// `LookAt.perform`: `Entity.lookAt(source.getAnchor(), to)`.
    fn perform(self, sim: &mut Sim, source: &Source, i: usize) {
        let above = |sim: &Sim, i: usize, anchor| {
            let e = &sim.entities[i];
            let up = if anchor == Anchor::Eyes { e.eye_height() as f64 } else { 0.0 };
            [e.pos[0], e.pos[1] + up, e.pos[2]]
        };
        let to = match self {
            LookAt::Position(at) => at,
            LookAt::Entity(uid, anchor) => match sim.find_entity(uid) {
                Some(j) => above(sim, j, anchor),
                None => return,
            },
        };
        let from = Source { pos: above(sim, i, source.anchor), anchor: Anchor::Feet, ..source.clone() };
        let [pitch, yaw] = from.facing(sim, to).rot;
        sim.turn_with_head(i, yaw, pitch.clamp(-90.0, 90.0));
        // `LivingEntity.lookAt` turns the body too.
        if sim.is_living(i) {
            let l = sim.living_mut(i);
            l.y_head_rot_o = l.y_head_rot;
            l.y_body_rot = l.y_head_rot;
            l.y_body_rot_o = l.y_body_rot;
        }
    }
}

pub(super) fn register(t: &mut Tree) {
    let teleport = t.command("teleport", 2);
    let location = t.argument(teleport, "location", ArgType::Vec3);
    t.runs(location, |sim, c| {
        let who = [source_entity(c)?];
        teleport_to_pos(sim, c, &who, None)
    });
    let destination = t.argument(teleport, "destination", ArgType::Entities { single: true });
    t.runs(destination, |sim, c| {
        let who = [source_entity(c)?];
        teleport_to_entity(sim, c, &who)
    });
    let targets = t.argument(teleport, "targets", ArgType::Entities { single: false });
    let location = t.argument(targets, "location", ArgType::Vec3);
    let to_pos = |sim: &mut Sim, c: &Context| {
        let who = sim.entities_arg(c, "targets")?;
        teleport_to_pos(sim, c, &who, None)
    };
    t.runs(location, to_pos);
    let rotation = t.argument(location, "rotation", ArgType::Rotation);
    t.runs(rotation, to_pos);
    facing(t, location, |sim, c, look| {
        let who = sim.entities_arg(c, "targets")?;
        let at = look(sim, c)?;
        teleport_to_pos(sim, c, &who, Some(at))
    });
    let destination = t.argument(targets, "destination", ArgType::Entities { single: true });
    t.runs(destination, |sim, c| {
        let who = sim.entities_arg(c, "targets")?;
        teleport_to_entity(sim, c, &who)
    });
    let tp = t.command("tp", 2);
    t.continues(tp, teleport);

    let rotate = t.command("rotate", 2);
    let target = t.argument(rotate, "target", ArgType::Entities { single: true });
    let rotation = t.argument(target, "rotation", ArgType::Rotation);
    t.runs(rotation, |sim, c| {
        let i = sim.entity_arg(c, "target")?;
        let Some(Value::Coordinates(at)) = c.arg("rotation") else { return Ok(0) };
        // `Entity.forceSetRotation`.
        let [mut x, mut y] = at.rotation(&c.source);
        let (yaw, pitch) = (sim.entity_y_rot(i), sim.entity_rot(i).1);
        if at.is_relative(1) {
            y = yaw + (y - yaw);
        }
        if at.is_relative(0) {
            x = pitch + (x - pitch);
        }
        sim.turn_with_head(i, y, x.clamp(-90.0, 90.0));
        Ok(1)
    });
    facing(t, target, |sim, c, look| {
        let i = sim.entity_arg(c, "target")?;
        look(sim, c)?.perform(sim, &c.source, i);
        Ok(1)
    });

    let ride = t.command("ride", 2);
    let target = t.argument(ride, "target", ArgType::Entities { single: true });
    let mount = t.literal(target, "mount");
    let vehicle = t.argument(mount, "vehicle", ArgType::Entities { single: true });
    t.runs(vehicle, |sim, c| {
        let (p, v) = (sim.entity_arg(c, "target")?, sim.entity_arg(c, "vehicle")?);
        let fail = |why: &str| Err(CommandError::failed(format!("commands.ride.{why}")));
        if sim.entities[p].vehicle.is_some() {
            return fail("already_riding");
        }
        if sim.is_player(v) {
            return fail("mount.failure.cant_ride_players");
        }
        if p == v || sim.rides_on(v, p) {
            return fail("mount.failure.loop");
        }
        if sim.entity_start_riding_with(p, v, true, true) { Ok(1) } else { fail("mount.failure.generic") }
    });
    let dismount = t.literal(target, "dismount");
    t.runs(dismount, |sim, c| {
        let i = sim.entity_arg(c, "target")?;
        if sim.entities[i].vehicle.is_none() {
            return Err(CommandError::failed("commands.ride.not_riding"));
        }
        if sim.is_player(i) {
            sim.remove_vehicle(i);
        } else {
            sim.entity_stop_riding(i);
        }
        Ok(1)
    });
}

/// `facing entity <entity> [<anchor>]` and `facing <location>` under `parent`.
fn facing(t: &mut Tree, parent: NodeId, run: fn(&mut Sim, &Context, Look) -> Parsed<i32>) {
    let facing = t.literal(parent, "facing");
    let entity = t.literal(facing, "entity");
    let entity = t.argument(entity, "facingEntity", ArgType::Entities { single: true });
    let at_entity: Look = |sim, c| {
        let i = sim.entity_arg(c, "facingEntity")?;
        let anchor = match c.arg("facingAnchor") {
            Some(Value::Anchor(anchor)) => *anchor,
            _ => Anchor::Feet,
        };
        Ok(LookAt::Entity(sim.entities[i].uid, anchor))
    };
    t.runs(entity, move |sim, c| run(sim, c, at_entity));
    let anchor = t.argument(entity, "facingAnchor", ArgType::Anchor);
    t.runs(anchor, move |sim, c| run(sim, c, at_entity));
    let location = t.argument(facing, "facingLocation", ArgType::Vec3);
    t.runs(location, move |sim, c| run(sim, c, |sim, c| Ok(LookAt::Position(vec3_arg(sim, c, "facingLocation")))));
}

/// `getEntityOrException`.
pub(super) fn source_entity(c: &Context) -> Parsed<u64> {
    c.source.entity.ok_or_else(|| CommandError::failed("permissions.requires.entity"))
}

/// `Vec3Argument.getVec3`, or where the source is if it was not written.
pub(super) fn vec3_arg(sim: &Sim, c: &Context, name: &str) -> [f64; 3] {
    match c.arg(name) {
        Some(Value::Coordinates(at)) => at.position(sim, &c.source),
        _ => c.source.pos,
    }
}

/// `Level.isInSpawnableBounds`.
pub(super) fn in_spawnable_bounds(at: [f64; 3]) -> bool {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    let across = |v: i32| (-30_000_000..30_000_000).contains(&v);
    (-20_000_000..20_000_000).contains(&y) && across(x) && across(z)
}

/// `teleportToEntity`.
fn teleport_to_entity(sim: &mut Sim, c: &Context, who: &[u64]) -> Parsed<i32> {
    let j = sim.entity_arg(c, "destination")?;
    let destination = sim.entities[j].uid;
    for &uid in who {
        let Some(j) = sim.find_entity(destination) else { break };
        let to = Transition {
            pos: sim.entities[j].pos,
            y_rot: sim.entity_y_rot(j),
            x_rot: sim.entity_rot(j).1,
            keeps: [false; 3],
            keeps_y_rot: false,
            keeps_x_rot: false,
            keeps_delta: [false; 3],
            turns_delta: false,
        };
        perform_teleport(sim, c, uid, to, None)?;
    }
    Ok(who.len() as i32)
}

/// `teleportToPos`: every target counts.
fn teleport_to_pos(sim: &mut Sim, c: &Context, who: &[u64], look: Option<LookAt>) -> Parsed<i32> {
    let Some(Value::Coordinates(at)) = c.arg("location") else { return Ok(0) };
    let pos = at.position(sim, &c.source);
    let rotation = match c.arg("rotation") {
        Some(Value::Coordinates(r)) => Some((r.rotation(&c.source), r)),
        _ => None,
    };
    let relative: [bool; 3] = std::array::from_fn(|k| at.is_relative(k));
    for &uid in who {
        let Some(i) = sim.find_entity(uid) else { continue };
        let [x_rot, y_rot] = rotation.map_or([sim.entity_rot(i).1, sim.entity_y_rot(i)], |r| r.0);
        let to = Transition {
            pos,
            y_rot,
            x_rot,
            keeps: relative,
            // `getRelatives`: without a rotation both stay.
            keeps_y_rot: rotation.is_none_or(|(_, r)| r.is_relative(1)),
            keeps_x_rot: rotation.is_none_or(|(_, r)| r.is_relative(0)),
            keeps_delta: relative,
            turns_delta: false,
        };
        perform_teleport(sim, c, uid, to, look)?;
    }
    Ok(who.len() as i32)
}

/// `performTeleport`: `to` is given as it is meant to end, and made relative here.
fn perform_teleport(sim: &mut Sim, c: &Context, uid: u64, mut to: Transition, look: Option<LookAt>) -> Parsed<()> {
    if !in_spawnable_bounds(to.pos) {
        return Err(CommandError::failed("commands.teleport.invalidPosition"));
    }
    // `Entity.teleport` does nothing to one that was removed.
    let Some(i) = sim.index_of(uid) else { return Ok(()) };
    for k in 0..3 {
        if to.keeps[k] {
            to.pos[k] -= sim.entities[i].pos[k];
        }
    }
    to.y_rot = wrap_degrees(if to.keeps_y_rot { to.y_rot - sim.entity_y_rot(i) } else { to.y_rot });
    to.x_rot = wrap_degrees(if to.keeps_x_rot { to.x_rot - sim.entity_rot(i).1 } else { to.x_rot });
    let player = sim.is_player(i);
    if player && sim.is_sleeping(i) {
        // `stopSleepInBed(true, true)`.
        sim.stop_sleep_in_bed(i, true);
    }
    if player {
        // `resetCamera`.
        sim.set_camera(i, None);
    }
    sim.teleport(i, &to, false);
    // Neighbouring items may have taken this one in.
    let Some(i) = sim.index_of(uid) else { return Ok(()) };
    if player && to.keeps_y_rot {
        // `ServerPlayer.teleportTo` turns the head once more.
        sim.living_mut(i).y_head_rot += to.y_rot;
    }
    if let Some(look) = look {
        look.perform(sim, &c.source, i);
    }
    if !(sim.is_living(i) && sim.is_gliding(i)) {
        sim.entities[i].vel[1] *= 0.0;
        sim.set_on_ground(i);
    }
    if sim.entity_is_class(i, "PathfinderMob") {
        sim.mob_nav_stop(i);
    }
    Ok(())
}

impl Sim {
    /// `EntityArgument.getEntity`: the index of the one entity.
    pub(super) fn entity_arg(&mut self, c: &Context, name: &str) -> Parsed<usize> {
        let found = self.entities_arg(c, name)?;
        self.find_entity(found[0]).ok_or_else(|| CommandError::failed("argument.entity.notfound.entity"))
    }

    /// Whether `i` rides `vehicle` at any depth.
    fn rides_on(&self, i: usize, vehicle: usize) -> bool {
        let mut k = i;
        while let Some(j) = self.entities[k].vehicle.and_then(|uid| self.find_entity(uid)) {
            if j == vehicle {
                return true;
            }
            k = j;
        }
        false
    }

    /// `Entity.setOnGround(true)`: with no movement, a support that is not found stays as it was.
    fn set_on_ground(&mut self, i: usize) {
        self.entities[i].on_ground = true;
        let (support, had_none) = (self.entities[i].support, self.entities[i].on_ground_no_blocks);
        self.check_support(i, true, [0.0; 3]);
        if self.entities[i].support.is_none() && !had_none {
            self.entities[i].support = support;
        }
    }
}
