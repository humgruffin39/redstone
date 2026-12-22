//! Redstone wire in a world with the redstone experiment. Mirrors
//! `ExperimentalRedstoneWireEvaluator`: one update settles the whole run of wire first, then tells
//! what is around each wire, in the order the change spread.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::orientation::Orientation;
use crate::world::FxMap;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::collections::VecDeque;

/// The evaluator's own state; the game makes one for each update.
#[derive(Default)]
struct Changes {
    off: VecDeque<Pos>,
    on: VecDeque<Pos>,
    /// `updatedWires`, a linked map: the wires in the order they were first reached, each with
    /// the orientation it was first reached with and its power.
    order: Vec<Pos>,
    wires: FxMap<Pos, (Orientation, i32)>,
}

impl Changes {
    /// `setPower`.
    fn set_power(&mut self, pos: Pos, power: i32, orientation: Orientation) {
        if let Some(w) = self.wires.get_mut(&pos) {
            w.1 = power;
        } else {
            self.order.push(pos);
            self.wires.insert(pos, (orientation, power));
        }
    }
}

impl Sim {
    /// `ExperimentalRedstoneWireEvaluator.updatePowerStrength`. With `shapes`, the wire at `pos`
    /// sends shape updates to the wires around it too.
    pub(crate) fn experimental_power_strength(&mut self, pos: Pos, orientation: Option<Orientation>, shapes: bool) {
        let first = self.wire_orientation(orientation);
        let c = self.wire_changes(pos, first);
        let mut changed = Vec::with_capacity(c.order.len());
        for (i, &at) in c.order.iter().enumerate() {
            let (orientation, power) = c.wires[&at];
            let s = self.get(at);
            if self.is_wire(s) && self.wire_power(s) != power {
                let mut fl = flag::CLIENTS;
                if !shapes || i > 0 {
                    fl |= flag::SKIP_SHAPE_UPDATE_ON_WIRE;
                }
                self.set_block(at, self.p.with_index(s, P::Power, power as u32), fl);
                changed.push((at, orientation));
            }
        }
        if first.front_is_drawn() && !changed.is_empty() {
            self.chance(pos, "updates what is around the wire in an order drawn by chance");
        }
        self.wire_neighbor_updates(&changed);
    }

    /// `causeNeighborUpdates`.
    fn wire_neighbor_updates(&mut self, changed: &[(Pos, Orientation)]) {
        for &(at, orientation) in changed {
            let s = self.get(at);
            if !self.is_wire(s) {
                self.note(at, "went while the wire was telling its neighbours, which crashes the game");
                return;
            }
            self.speaking(at, |sim| sim.wire_tells(s, at, orientation));
        }
    }

    /// The updates one wire sends.
    fn wire_tells(&mut self, s: StateId, at: Pos, orientation: Orientation) {
        let wire = self.p.t.wire;
        for d in orientation.directions() {
            if !self.wire_points(s, d) {
                continue;
            }
            let n = at.offset(d);
            let ns = self.get(n);
            let toward = orientation.with_front_preserve_up(d);
            self.neighbor_changed_full(ns, n, wire, Some(toward), false);
            // The game asks the state it read before the update.
            if self.conductor(ns) && self.shulker_lid_open(n).is_none() {
                for e in toward.directions() {
                    if e != d.opposite() {
                        self.neighbor_changed(n.offset(e), wire, Some(toward.with_front_preserve_up(e)));
                    }
                }
            }
        }
    }

    /// `calculateCurrentChanges`.
    fn wire_changes(&mut self, pos: Pos, orientation: Orientation) -> Changes {
        let mut c = Changes::default();
        let s = self.get(pos);
        if self.is_wire(s) {
            c.set_power(pos, self.wire_power(s), orientation);
            c.off.push_back(pos);
        } else {
            self.wire_spread(&mut c, pos, 0, orientation, true);
        }
        while let Some(at) = c.off.pop_front() {
            let (orientation, old) = c.wires[&at];
            let block = self.wire_block_signal(at);
            let new = block.max(self.incoming_changed_signal(&c, at));
            let set = if new < old {
                if block > 0 && !c.on.contains(&at) {
                    c.on.push_back(at);
                }
                0
            } else {
                new
            };
            if set != old {
                c.set_power(at, set, orientation);
            }
            self.wire_spread(&mut c, at, set, orientation, old > new);
        }
        while let Some(at) = c.on.pop_front() {
            let (orientation, old) = c.wires[&at];
            let block = self.wire_block_signal(at);
            let new = block.max(self.incoming_changed_signal(&c, at));
            if new > old {
                c.set_power(at, new, orientation);
            } else if new < old {
                self.note(at, "loses power while its wire turns on, which crashes the game");
                break;
            }
            self.wire_spread(&mut c, at, new, orientation, false);
        }
        c
    }

    /// `propagateChangeToNeighbors`: the wires beside it, then those a step down, then up.
    fn wire_spread(&self, c: &mut Changes, pos: Pos, power: i32, orientation: Orientation, off: bool) {
        for d in orientation.horizontal() {
            self.wire_enqueue(c, pos.offset(d), power, orientation.with_front(d), off);
        }
        for v in orientation.vertical() {
            let beside = pos.offset(v);
            let solid = self.conductor_at(beside);
            for d in orientation.horizontal() {
                let open = match v {
                    Dir::Up => !solid,
                    _ => !self.conductor_at(pos.offset(d)),
                };
                if open {
                    self.wire_enqueue(c, beside.offset(d), power, orientation.with_front(d), off);
                }
            }
        }
    }

    /// `enqueueNeighborWire`.
    fn wire_enqueue(&self, c: &mut Changes, pos: Pos, from: i32, orientation: Orientation, off: bool) {
        let s = self.get(pos);
        if !self.is_wire(s) {
            return;
        }
        let power = self.changed_wire_signal(c, pos, s);
        if power < from - 1 && !c.on.contains(&pos) {
            c.on.push_back(pos);
            c.set_power(pos, power, orientation);
        }
        if off && power > from && !c.off.contains(&pos) {
            c.off.push_back(pos);
            c.set_power(pos, power, orientation);
        }
    }

    /// `getWireSignal`: the power the change has given the wire so far, or its own.
    fn changed_wire_signal(&self, c: &Changes, pos: Pos, s: StateId) -> i32 {
        c.wires.get(&pos).map_or_else(|| self.wire_power(s), |w| w.1)
    }

    fn incoming_changed_signal(&self, c: &Changes, pos: Pos) -> i32 {
        self.incoming_wire_signal(pos, |at, s| self.changed_wire_signal(c, at, s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::UPDATE_ORDER;
    use crate::{Rules, Wires};
    use rdk_core::data::GameData;
    use rdk_core::{Area, BlockState};
    use std::sync::{Arc, OnceLock};

    type At = (i32, i32, i32);

    fn data() -> Arc<GameData> {
        static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
        DATA.get_or_init(|| {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
            let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
            Arc::new(GameData::from_json(&text).expect("game data"))
        })
        .clone()
    }

    fn id(text: &str) -> StateId {
        data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn pos((x, y, z): At) -> Pos {
        Pos::new(x, y, z)
    }

    /// A stone floor at 0 with these blocks written on it and the wires joined up, unpowered.
    fn world(experiments: bool, blocks: &[(At, &str)]) -> Sim {
        let mut sim = Sim::new(data(), Rules { redstone_experiments: experiments, ..Rules::default() });
        for x in -6..7 {
            for z in -4..5 {
                sim.put(pos((x, 0, z)), id("stone"));
            }
        }
        for &(at, b) in blocks {
            sim.put(pos(at), id(b));
        }
        // Twice, since a wire's shape hangs on what is around it, not on other wires' shapes.
        for &(at, _) in blocks.iter().chain(blocks) {
            let s = sim.get(pos(at));
            if sim.is_wire(s) {
                let joined = sim.connection_state(s, pos(at));
                sim.put(pos(at), joined);
            }
        }
        sim.watch(vec![Area::new(Pos::new(-9, -3, -9), Pos::new(9, 9, 9))]);
        sim
    }

    /// Tells the wire at `at` of a change behind it, the update travelling `front`, and gives each
    /// change of a wire's power in order.
    fn tell(sim: &mut Sim, at: At, front: Dir) -> Vec<(At, i32)> {
        sim.up.heard.clear();
        sim.take_changes();
        let o = sim.initial_orientation(Some(front), Some(Dir::Up));
        let source = sim.block(id("redstone_block"));
        sim.neighbor_changed(pos(at), source, o);
        sim.take_changes().iter().map(|c| ((c.pos.x, c.pos.y, c.pos.z), sim.wire_power(c.to))).collect()
    }

    fn zeroed(on: &[(At, i32)]) -> Vec<(At, i32)> {
        on.iter().map(|&(at, _)| (at, 0)).collect()
    }

    const WIRE: &str = "redstone_wire";
    const SOURCE: &str = "redstone_block";

    /// Each wire changes once, from the source outward, and then each tells the two blocks it
    /// points at and the one under it, and what is around that one: 8 updates, front to back.
    #[test]
    fn a_line_changes_once_and_tells_its_neighbours_in_order() {
        let mut sim = world(true, &[((0, 1, 0), SOURCE), ((1, 1, 0), WIRE), ((2, 1, 0), WIRE), ((3, 1, 0), WIRE)]);
        let on = [((1, 1, 0), 15), ((2, 1, 0), 14), ((3, 1, 0), 13)];
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), on);

        // Heading east, the left side is north: west, east, north, south, down. North and south are
        // not joined. Under the wire the same order goes on, without the way back up.
        let around = [(-1, 0, 0), (1, 0, 0), (0, -1, 0), (-1, -1, 0), (1, -1, 0), (0, -1, -1), (0, -1, 1), (0, -2, 0)];
        let mut want = vec![Pos::new(1, 1, 0)];
        for x in 1..=3 {
            want.extend(around.iter().map(|&d| Pos::new(x, 1, 0) + pos(d)));
        }
        let heard: Vec<Pos> = sim.up.heard.iter().map(|h| h.0).collect();
        assert_eq!(heard, want);

        sim.put(Pos::new(0, 1, 0), id("air"));
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), zeroed(&on));
        assert_eq!(sim.up.heard.len(), 25);
    }

    /// The default evaluator goes through every power on the way down; this one does not.
    #[test]
    fn the_default_evaluator_changes_the_same_line_more_often() {
        let blocks = [((0, 1, 0), SOURCE), ((1, 1, 0), WIRE), ((2, 1, 0), WIRE), ((3, 1, 0), WIRE)];
        let mut counts = Vec::new();
        for experiments in [false, true] {
            let mut sim = world(experiments, &blocks);
            tell(&mut sim, (1, 1, 0), Dir::East);
            sim.put(Pos::new(0, 1, 0), id("air"));
            counts.push((tell(&mut sim, (1, 1, 0), Dir::East).len(), sim.up.heard.len()));
        }
        assert_eq!(counts[1], (3, 25));
        assert!(counts[0].0 > 3 && counts[0].1 > 25, "{counts:?}");
    }

    #[test]
    fn a_branch_spreads_ahead_then_left_then_right() {
        let mut sim = world(
            true,
            &[
                ((0, 1, 0), SOURCE),
                ((1, 1, 0), WIRE),
                ((2, 1, 0), WIRE),
                ((2, 1, 1), WIRE),
                ((2, 1, -1), WIRE),
                ((3, 1, 0), WIRE),
            ],
        );
        let on = [((1, 1, 0), 15), ((2, 1, 0), 14), ((3, 1, 0), 13), ((2, 1, -1), 13), ((2, 1, 1), 13)];
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), on);
        // Four wires with two sides joined tell 8 each, the crossing with four sides 10.
        assert_eq!(sim.up.heard.len(), 1 + 4 * 8 + 10);
        sim.put(Pos::new(0, 1, 0), id("air"));
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), zeroed(&on));
    }

    #[test]
    fn a_step_down_comes_before_a_step_up() {
        let mut sim = world(
            true,
            &[
                ((0, 1, 0), SOURCE),
                ((1, 1, -1), "stone"),
                ((1, 2, -1), WIRE),
                ((1, 1, 0), WIRE),
                ((1, -1, 1), "stone"),
                ((1, 0, 1), WIRE),
            ],
        );
        let on = [((1, 1, 0), 15), ((1, 0, 1), 14), ((1, 2, -1), 14)];
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), on);
        sim.put(Pos::new(0, 1, 0), id("air"));
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), zeroed(&on));
        // A solid block over the wire cuts the step up.
        sim.put(Pos::new(0, 1, 0), id(SOURCE));
        sim.put(Pos::new(1, 2, 0), id("stone"));
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), on[..2]);
    }

    #[test]
    fn a_loop_goes_round_both_ways_and_off_without_feeding_itself() {
        let mut blocks = vec![((0, 1, -1), SOURCE)];
        blocks.extend((1..=3).flat_map(|x| (-1..=1).map(move |z| ((x, 1, z), WIRE))).filter(|b| b.0 != (2, 1, 0)));
        let mut sim = world(true, &blocks);
        let on = [
            ((1, 1, -1), 15),
            ((2, 1, -1), 14),
            ((1, 1, 0), 14),
            ((3, 1, -1), 13),
            ((1, 1, 1), 13),
            ((3, 1, 0), 12),
            ((2, 1, 1), 12),
            ((3, 1, 1), 11),
        ];
        assert_eq!(tell(&mut sim, (1, 1, -1), Dir::East), on);
        sim.put(Pos::new(0, 1, -1), id("air"));
        assert_eq!(tell(&mut sim, (1, 1, -1), Dir::East), zeroed(&on));
    }

    /// A wire that the search takes to 0 and back up to where it was never changes in the world.
    #[test]
    fn a_line_fed_from_both_ends_changes_only_where_its_power_does() {
        let mut sim = world(
            true,
            &[((0, 1, 0), SOURCE), ((1, 1, 0), WIRE), ((2, 1, 0), WIRE), ((3, 1, 0), WIRE), ((4, 1, 0), SOURCE)],
        );
        tell(&mut sim, (1, 1, 0), Dir::East);
        tell(&mut sim, (3, 1, 0), Dir::West);
        sim.put(Pos::new(0, 1, 0), id("air"));
        assert_eq!(tell(&mut sim, (1, 1, 0), Dir::East), [((1, 1, 0), 13)]);
    }

    /// Runs `act`, which sends updates of one drawn orientation, and checks all of it: what each
    /// place hears, and that one draw went into it. `tells` lists the centres updated and the side
    /// skipped; a centre with no side at all is told itself.
    fn sends(
        block: &str,
        (front, up): (Option<Dir>, Option<Dir>),
        tells: &[(At, bool, Option<Dir>)],
        turn: impl Fn(Orientation, At) -> Orientation,
        act: impl Fn(&mut Sim, StateId, Pos),
    ) {
        let at = Pos::new(0, 2, 0);
        for seed in 0..40 {
            let mut sim = world(true, &[]);
            sim.seed(seed);
            sim.put(at, id(block));
            let mut twin = sim.clone();
            let o = twin.initial_orientation(front, up).unwrap();
            let mut want = Vec::new();
            for &(c, around, skip) in tells {
                let o = turn(o, c);
                if around {
                    let dirs = UPDATE_ORDER.iter().filter(|&&d| Some(d) != skip);
                    want.extend(dirs.map(|&d| ((at + pos(c)).offset(d), o.with_front(d).index())));
                } else {
                    want.push((at + pos(c), o.index()));
                }
            }
            act(&mut sim, id(block), at);
            let heard: Vec<(Pos, usize)> = sim.up.heard.iter().map(|h| (h.0, h.2.expect("oriented").index())).collect();
            assert_eq!(heard, want, "{block}");
            assert_eq!(sim.random.next_long(), twin.random.next_long(), "{block} draws once");

            // Without the experiment the same places hear, with nothing drawn or carried.
            let mut off = world(false, &[]);
            off.seed(seed);
            off.put(at, id(block));
            let mut still = off.random.clone();
            act(&mut off, id(block), at);
            assert!(off.up.heard.iter().all(|h| h.2.is_none()));
            assert!(off.up.heard.iter().map(|h| h.0).eq(want.iter().map(|w| w.0)), "{block}");
            assert_eq!(off.random.next_long(), still.next_long(), "{block} draws nothing");
        }
    }

    #[test]
    fn each_block_sends_its_own_orientation() {
        use Dir::*;
        let same = |o: Orientation, _: At| o;
        let (here, below, up) = ((0, 0, 0), (0, -1, 0), Some(Up));
        // `LeverBlock` and `ButtonBlock.updateNeighbours`: `up` is where it faces, on a floor or ceiling.
        let notify = |sim: &mut Sim, s: StateId, p: Pos| sim.attached_notify(s, p);
        let two = |c: At| [(here, true, None), (c, true, None)];
        sends("lever[face=floor,facing=east]", (Some(Down), Some(East)), &two(below), same, notify);
        sends("lever[face=ceiling,facing=north]", (Some(Up), Some(North)), &two((0, 1, 0)), same, notify);
        sends("oak_button[face=wall,facing=east]", (Some(West), up), &two((-1, 0, 0)), same, notify);
        // `DiodeBlock` and `ObserverBlock.updateNeighborsInFront`.
        let front = |sim: &mut Sim, s: StateId, p: Pos| sim.update_neighbors_in_front(p, s);
        let ahead = [((1, 0, 0), false, None), ((1, 0, 0), true, Some(West))];
        sends("repeater[facing=west]", (Some(East), up), &ahead, same, front);
        sends("comparator[facing=west]", (Some(East), up), &ahead, same, front);
        sends("observer[facing=west]", (Some(East), None), &ahead, same, front);
        // `RedstoneTorchBlock.notifyNeighbors` turns the one orientation toward each side.
        let sides: Vec<(At, bool, Option<Dir>)> =
            Dir::ALL.iter().map(|d| ((d.vec().x, d.vec().y, d.vec().z), true, None)).collect();
        let turned = |o: Orientation, c: At| o.with_front(*Dir::ALL.iter().find(|d| d.vec() == pos(c)).unwrap());
        let torch = |sim: &mut Sim, s: StateId, p: Pos| sim.torch_notify(s, p);
        sends("redstone_torch", (None, up), &sides, turned, torch);
        sends("redstone_wall_torch[facing=south]", (Some(North), up), &sides, turned, torch);
        // `LecternBlock.updateBelow` and `LightningRodBlock.updateNeighbours`.
        let lectern = |sim: &mut Sim, s: StateId, p: Pos| sim.lectern_update_below(s, p);
        sends("lectern[facing=south]", (Some(North), up), &[(below, true, None)], same, lectern);
        let rod = |sim: &mut Sim, s: StateId, p: Pos| sim.rod_after_removal(s, p);
        sends("lightning_rod[facing=up,powered=true]", (Some(Down), None), &[(below, true, None)], same, rod);
        // `TripWireHookBlock.notifyNeighbors` and `TrappedChestBlockEntity.signalOpenCount`.
        let hook = |sim: &mut Sim, s: StateId, p: Pos| sim.hook_notify(sim.block(s), p, South);
        sends("tripwire_hook[facing=south]", (Some(North), up), &two((0, 0, -1)), same, hook);
        let chest = |sim: &mut Sim, s: StateId, p: Pos| sim.chest_signal_open_count(p, s, 0, 1);
        sends("trapped_chest[facing=west]", (Some(East), up), &two(below), same, chest);
        // `ServerLevel.updateNeighborsAt(pos, block)`, as any block set with updates sends it.
        let plain = |sim: &mut Sim, s: StateId, p: Pos| sim.update_neighbors_at(p, sim.block(s));
        sends("stone", (None, None), &[(here, true, None)], same, plain);
    }

    /// `RedstoneWireBlock.updatesOnShapeChange`: after the block's own update, one orientation is
    /// turned toward each side that joined, past a conductor and without the way back.
    #[test]
    fn a_dot_made_a_cross_sends_one_orientation_toward_each_side() {
        let at = Pos::new(0, 1, 0);
        let around = [((1, 1, 0), "stone"), ((-1, 1, 0), "stone"), ((0, 1, 1), "stone"), ((0, 1, -1), "glass")];
        for seed in 0..40 {
            let mut sim = world(true, &around);
            let wire = id(WIRE);
            let dot = Dir::HORIZONTAL.iter().fold(wire, |s, d| sim.p.data.with(s, d.name(), "none"));
            sim.put(at, dot);
            sim.seed(seed);
            let mut twin = sim.clone();
            let own = twin.initial_orientation(None, None).unwrap();
            let shape = twin.initial_orientation(None, Some(Dir::Up)).unwrap();
            let mut want: Vec<_> = UPDATE_ORDER.iter().map(|&d| (at.offset(d), own.with_front(d).index())).collect();
            for d in [Dir::East, Dir::South, Dir::West] {
                let toward = shape.with_front(d);
                let dirs = UPDATE_ORDER.iter().filter(|&&e| e != d.opposite());
                want.extend(dirs.map(|&e| (at.offset(d).offset(e), toward.with_front(e).index())));
            }
            assert!(sim.wire_use(dot, at));
            let heard: Vec<_> = sim.up.heard.iter().map(|h| (h.0, h.2.unwrap().index())).collect();
            assert_eq!(heard, want);
            assert_eq!(sim.random.next_long(), twin.random.next_long());
        }
    }

    /// `MultiNeighborUpdate.runNext` draws for an update that came without an orientation, once.
    #[test]
    fn a_bare_update_draws_one_orientation_away_from_the_side_it_skips() {
        let mut sim = world(true, &[]);
        let mut twin = sim.clone();
        let o = twin.initial_orientation(Some(Dir::East), None).unwrap();
        let stone = sim.block(id("stone"));
        sim.update_neighbors_except(Pos::new(0, 2, 0), stone, Dir::West, None);
        let heard: Vec<usize> = sim.up.heard.iter().map(|h| h.2.unwrap().index()).collect();
        let want: Vec<usize> = UPDATE_ORDER[1..].iter().map(|&d| o.with_front(d).index()).collect();
        assert_eq!(heard, want);
        assert_eq!(sim.random.next_long(), twin.random.next_long());
    }

    /// `PistonBaseBlock.moveBlocks`, `PistonMovingBlockEntity.tick` and `PistonHeadBlock`.
    #[test]
    fn pistons_send_the_way_they_push() {
        let piston = Pos::new(0, 1, 0);
        for (extend, push) in [(true, Dir::East), (false, Dir::West)] {
            let state = "sticky_piston[facing=east]";
            let mut sim = world(true, &[((0, 1, 0), state), ((1, 1, 0), "stone"), ((0, 1, 1), SOURCE)]);
            sim.piston_check(sim.get(piston), piston);
            if !extend {
                sim.run(4);
                sim.set(Pos::new(0, 1, 1), id("air"));
            }
            sim.up.heard.clear();
            sim.run(1);
            // Where the stone it moved was: beside it as it extends, one further as it retracts.
            let left = if extend { 1 } else { 2 };
            let stone = sim.block(id("stone"));
            let around: Vec<(Pos, usize)> =
                sim.up.heard.iter().filter(|h| h.1 == stone).map(|h| (h.0, h.2.unwrap().index())).take(6).collect();
            let one = (0..48).map(Orientation::from_index).any(|o| {
                o.directions()[1] == push
                    && UPDATE_ORDER.iter().zip(&around).all(|(&d, &(p, i))| {
                        p == Pos::new(left, 1, 0).offset(d) && i == o.with_left_bias().with_front(d).index()
                    })
            });
            assert!(one && around.len() == 6, "{extend}: {around:?}");
            // What lands is told itself, the way it was pushed.
            sim.up.heard.clear();
            sim.run(2);
            let landed = Pos::new(if extend { 2 } else { 1 }, 1, 0);
            let told = sim.up.heard.iter().rfind(|h| h.0 == landed && h.1 == stone).expect("the block lands");
            assert_eq!(told.2.unwrap().directions()[1], push);
        }

        let mut sim = world(
            true,
            &[
                ((0, 1, 0), "sticky_piston[extended=true,facing=east]"),
                ((1, 1, 0), "piston_head[facing=east,short=false,type=sticky]"),
                ((0, 1, 1), SOURCE),
            ],
        );
        let o = sim.initial_orientation(Some(Dir::South), Some(Dir::Up));
        let stone = sim.block(id("stone"));
        sim.neighbor_changed(Pos::new(1, 1, 0), stone, o);
        let heard: Vec<(Pos, usize)> = sim.up.heard.iter().map(|h| (h.0, h.2.unwrap().index())).collect();
        let o = o.unwrap();
        assert_eq!(heard, [(Pos::new(1, 1, 0), o.index()), (piston, o.with_front(Dir::West).index())]);
    }

    /// `PistonMovingBlockEntity.finalTick`, as a piston that turns back early runs it.
    #[test]
    fn a_block_landed_early_hears_the_way_it_was_pushed() {
        for seed in 0..20 {
            let mut sim = world(true, &[((0, 1, 0), "piston[facing=east]"), ((1, 1, 0), "stone"), ((0, 1, 1), SOURCE)]);
            sim.seed(seed);
            sim.piston_check(sim.get(Pos::new(0, 1, 0)), Pos::new(0, 1, 0));
            sim.run(1);
            sim.up.heard.clear();
            sim.final_tick(Pos::new(2, 1, 0));
            let (at, _, o) = *sim.up.heard.last().unwrap();
            assert_eq!((at, o.unwrap().directions()[1]), (Pos::new(2, 1, 0), Dir::East));
        }
    }

    /// `RedstoneWireBlock.neighborChanged` hears nothing from wire, not even that it is wrong.
    #[test]
    fn wire_ignores_what_wire_tells_it() {
        for (experiments, kept) in [(true, 5), (false, 0)] {
            let mut sim = world(experiments, &[((1, 1, 0), "redstone_wire[power=5]")]);
            let at = Pos::new(1, 1, 0);
            sim.neighbor_changed(at, sim.block(id(WIRE)), None);
            assert_eq!(sim.wire_power(sim.get(at)), kept);
            sim.neighbor_changed(at, sim.block(id("stone")), None);
            assert_eq!(sim.wire_power(sim.get(at)), 0);
        }
    }

    /// The lever's wire to the west powers the stone and so the sticky piston behind it, and its
    /// wire to the north then has another piston push that stone away. Both block events run in
    /// one tick, and the first piston, out for no time at all, leaves its block. The default evaluator
    /// tells the pistons in an order that hangs on where the machine stands.
    #[test]
    fn a_piston_out_and_back_in_one_tick_leaves_its_block() {
        let mut sim = world(
            true,
            &[
                ((0, 1, 0), "lever[face=floor,facing=east]"),
                ((-1, 1, 0), WIRE),
                ((0, 1, -1), WIRE),
                ((0, 1, -2), WIRE),
                ((-1, 1, -2), WIRE),
                ((-2, 1, 0), "stone"),
                ((-3, 1, 0), "sticky_piston[facing=west]"),
                ((-4, 1, 0), "stone"),
                ((-2, 1, -1), "glass"),
                ((-2, 1, -2), "piston[facing=south]"),
            ],
        );
        assert!(sim.use_block(Pos::new(0, 1, 0), Dir::South));
        sim.take_changes();
        sim.run(1);
        let d = data();
        let base: Vec<String> = sim
            .take_changes()
            .iter()
            .filter(|c| c.pos == Pos::new(-3, 1, 0))
            .map(|c| d.name(c.to).trim_start_matches("minecraft:").to_string())
            .collect();
        assert_eq!(base, ["sticky_piston[extended=true,facing=west]", "moving_piston[facing=west,type=sticky]"]);
        assert_eq!(sim.get(Pos::new(-5, 1, 0)), id("stone"));
        assert_eq!(sim.get(Pos::new(-4, 1, 0)), id("air"));
    }

    /// Alternate Current takes the place of the wire's own evaluator, whichever that is.
    #[test]
    fn alternate_current_stays_in_place_of_the_experiment() {
        let run = |experiments: bool, wires: Wires| {
            let mut sim = world(experiments, &[((1, 1, 0), "stone"), ((0, 1, 0), "stone")]);
            sim.rules.wires = wires;
            for x in -3..0 {
                sim.set(Pos::new(x, 1, 0), id(WIRE));
            }
            sim.set(Pos::new(-4, 1, 0), id(SOURCE));
            sim.set(Pos::new(-4, 1, 0), id("air"));
            sim.take_changes().iter().map(|c| (c.pos, c.from, c.to)).collect::<Vec<_>>()
        };
        let ac = run(false, Wires::AlternateCurrent);
        assert_eq!(run(true, Wires::AlternateCurrent), ac);
        assert!(ac.len() > 8);
    }

    #[test]
    fn an_order_that_chance_decides_is_noted() {
        let blocks = [((0, 1, 0), SOURCE), ((1, 1, 0), WIRE)];
        let drawn = |sim: &mut Sim| sim.take_notes().iter().any(|n| n.what.contains("drawn by chance"));
        let mut sim = world(true, &blocks);
        tell(&mut sim, (1, 1, 0), Dir::East);
        assert!(!drawn(&mut sim));
        // From straight above, nothing sets which way is forward.
        let mut sim = world(true, &blocks);
        let stone = sim.block(id("stone"));
        sim.update_neighbors_at(Pos::new(1, 2, 0), stone);
        assert!(drawn(&mut sim));
    }

    /// The feature flag in the game data turns it on.
    #[test]
    fn the_game_data_turns_the_experiment_on() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(!Rules::detect(&d).redstone_experiments && !Rules::default().redstone_experiments);
        d.redstone_experiments = true;
        assert!(Rules::detect(&d).redstone_experiments);
        assert!(Rules::unmodelled(&d).is_empty());
        d.mods.push(("alternate-current".into(), "1".into()));
        assert_eq!(Rules::detect(&d).wires, Wires::AlternateCurrent);
        assert_eq!(Rules::unmodelled(&d), ["the redstone experiment is on with Alternate Current"]);
    }
}
