//! Goals of doors: `DoorInteractGoal` (the shared part, [`DoorInteract`]), `OpenDoorGoal`,
//! `BreakDoorGoal`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::goal_basics;
use crate::level::flag;
use crate::mob::goal::{Flags, Goal};
use crate::path::closer_to_center_than;
use crate::vibration::Source;
use rdk_core::Pos;

/// `DoorBlock.isWoodenDoor(level, pos)`: a door that opens by hand.
pub fn is_wooden_door(sim: &Sim, pos: Pos) -> bool {
    let s = sim.get(pos);
    sim.p.kind(s) == Kind::Door
        && sim
            .p
            .info(s)
            .fields
            .get("type")
            .and_then(|t| t.get("canOpenByHand"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
}

/// `DoorInteractGoal`'s state: the door on the mob's path and which side of it the mob was.
#[derive(Clone, Debug, Default)]
pub struct DoorInteract {
    pub door_pos: Pos,
    pub has_door: bool,
    passed: bool,
    door_open_dir_x: f32,
    door_open_dir_z: f32,
}

impl DoorInteract {
    /// `isOpen`: forgets the door if it is gone.
    pub fn is_open(&mut self, sim: &Sim) -> bool {
        if !self.has_door {
            return false;
        }
        let s = sim.get(self.door_pos);
        if sim.p.kind(s) != Kind::Door {
            self.has_door = false;
            return false;
        }
        sim.p.flag(s, P::Open)
    }

    /// `setOpen`: `DoorBlock.setOpen(mob, ...)`, which sets the block with flags 10, plays the
    /// sound and sends `BLOCK_OPEN` or `BLOCK_CLOSE` from the mob.
    pub fn set_open(&self, sim: &mut Sim, me: usize, open: bool) {
        if !self.has_door {
            return;
        }
        let s = sim.get(self.door_pos);
        if sim.p.kind(s) != Kind::Door || sim.p.flag(s, P::Open) == open {
            return;
        }
        let n = sim.p.with_flag(s, P::Open, open);
        sim.set_block(self.door_pos, n, flag::CLIENTS | flag::IMMEDIATE);
        let uid = sim.entities[me].uid;
        sim.open_sound(self.door_pos, open, Some(Source::Entity(uid)));
    }

    /// `DoorInteractGoal.canUse`: bumping into something with a path, a wooden door on one of
    /// the next nodes within 1.5 blocks across, or right above the mob's feet.
    pub fn can_use(&mut self, sim: &Sim, me: usize) -> bool {
        if !sim.mob_has_ground_nav(me) || !sim.entities[me].horizontal_collision {
            return false;
        }
        let Some(path) = sim.mob(me).nav.as_ref().and_then(|n| n.path()).filter(|p| !p.is_done()) else {
            return false;
        };
        let p = sim.entities[me].pos;
        for i in 0..(path.next_node_index() + 2).min(path.node_count()) {
            let node = path.node(i);
            self.door_pos = Pos::new(node.x, node.y + 1, node.z);
            let (dx, dz) = (self.door_pos.x as f64 - p[0], self.door_pos.z as f64 - p[2]);
            if !(dx * dx + dz * dz > 2.25) {
                self.has_door = is_wooden_door(sim, self.door_pos);
                if self.has_door {
                    return true;
                }
            }
        }
        self.door_pos = sim.entities[me].block_pos().above();
        self.has_door = is_wooden_door(sim, self.door_pos);
        self.has_door
    }

    /// `DoorInteractGoal.canContinueToUse`.
    pub fn can_continue_to_use(&self) -> bool {
        !self.passed
    }

    /// `DoorInteractGoal.start`: which way the door lies from the mob.
    pub fn start(&mut self, sim: &Sim, me: usize) {
        self.passed = false;
        let p = sim.entities[me].pos;
        self.door_open_dir_x = (self.door_pos.x as f64 + 0.5 - p[0]) as f32;
        self.door_open_dir_z = (self.door_pos.z as f64 + 0.5 - p[2]) as f32;
    }

    /// `DoorInteractGoal.tick`: passed once the door lies the other way.
    pub fn tick(&mut self, sim: &Sim, me: usize) {
        let p = sim.entities[me].pos;
        let x = (self.door_pos.x as f64 + 0.5 - p[0]) as f32;
        let z = (self.door_pos.z as f64 + 0.5 - p[2]) as f32;
        let dot = self.door_open_dir_x * x + self.door_open_dir_z * z;
        if dot < 0.0 {
            self.passed = true;
        }
    }
}

/// `OpenDoorGoal`: opens a wooden door in the way, and with `closeDoorAfter`, closes it again 20
/// ticks later. Its `start` does not call `DoorInteractGoal.start`, so the door's direction
/// stays as it was (never set) and the mob never counts as past the door.
#[derive(Clone, Debug)]
pub struct OpenDoorGoal {
    pub base: DoorInteract,
    pub close_door: bool,
    forget_time: i32,
}

impl OpenDoorGoal {
    /// `new OpenDoorGoal(mob, closeDoorAfter)`.
    pub fn new(close_door_after: bool) -> OpenDoorGoal {
        OpenDoorGoal { base: DoorInteract::default(), close_door: close_door_after, forget_time: 0 }
    }
}

impl Goal for OpenDoorGoal {
    goal_basics!("OpenDoorGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.close_door && self.forget_time > 0 && self.base.can_continue_to_use()
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.forget_time = 20;
        self.base.set_open(sim, me, true);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.set_open(sim, me, false);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.forget_time -= 1;
        self.base.tick(sim, me);
    }
}

/// `Predicate<Difficulty>`, by `Difficulty.getId` (0 peaceful to 3 hard).
pub type DifficultyTest = fn(i32) -> bool;

/// `BreakDoorGoal`: with mob griefing on and a difficulty it likes, hammers at a closed wooden
/// door in the way for 240 ticks (or longer) and breaks it.
#[derive(Clone, Debug)]
pub struct BreakDoorGoal {
    pub base: DoorInteract,
    pub valid_difficulties: DifficultyTest,
    pub break_time: i32,
    pub last_break_progress: i32,
    pub door_break_time: i32,
}

impl BreakDoorGoal {
    /// `new BreakDoorGoal(mob, validDifficulties)`.
    pub fn new(valid_difficulties: DifficultyTest) -> BreakDoorGoal {
        BreakDoorGoal {
            base: DoorInteract::default(),
            valid_difficulties,
            break_time: 0,
            last_break_progress: -1,
            door_break_time: -1,
        }
    }

    /// `new BreakDoorGoal(mob, seconds, validDifficulties)`: the "seconds" are ticks.
    pub fn with_time(seconds: i32, valid_difficulties: DifficultyTest) -> BreakDoorGoal {
        BreakDoorGoal { door_break_time: seconds, ..BreakDoorGoal::new(valid_difficulties) }
    }

    /// `getDoorBreakTime`.
    pub fn door_break_time(&self) -> i32 {
        240.max(self.door_break_time)
    }

    fn valid_difficulty(&self, sim: &Sim) -> bool {
        (self.valid_difficulties)(sim.difficulty_id())
    }
}

impl Goal for BreakDoorGoal {
    goal_basics!("BreakDoorGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !self.base.can_use(sim, me) {
            return false;
        }
        if !sim.rule_on("mob_griefing", true) {
            return false;
        }
        self.valid_difficulty(sim) && !self.base.is_open(sim)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        self.break_time = 0;
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.break_time <= self.door_break_time()
            && !self.base.is_open(sim)
            && closer_to_center_than(self.base.door_pos, sim.entities[me].pos, 2.0)
            && self.valid_difficulty(sim)
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        // `destroyBlockProgress(id, doorPos, -1)` only tells clients.
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        // RANDOM: `this.mob.getRandom().nextInt(20) == 0`: the hammering sound (level event
        // 1019) and an arm swing, neither of which draws.
        let _ = sim.entities[me].random.next_int(20) == 0;
        self.break_time += 1;
        // `destroyBlockProgress` only tells clients how far along the door is.
        let progress = (self.break_time as f32 / self.door_break_time() as f32 * 10.0) as i32;
        if progress != self.last_break_progress {
            self.last_break_progress = progress;
        }
        if self.break_time == self.door_break_time() && self.valid_difficulty(sim) {
            sim.remove_block(self.base.door_pos, false);
            // Level events 1021 and 2001: the break sound and particles, for clients.
        }
    }
}
