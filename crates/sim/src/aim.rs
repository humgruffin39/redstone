//! What a person building by hand has to know of a world: where there is room to stand, what the
//! eyes meet along a line, and where on a block a click can land.

use crate::Sim;
use crate::entity::Aabb;
use crate::projectile::{empty_ctx, shape_hit};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What a line from the eyes meets: a block, its face and the point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub pos: Pos,
    pub face: Dir,
    pub at: [f64; 3],
}

/// The outline of a block and its interaction shape, as `Sim::clip_shape` takes them.
type Shapes = (Vec<Aabb>, Vec<Aabb>);

/// The eyes of a player holding something, for many looks at a world that stands still: each
/// block's shapes are worked out once.
pub struct Eyes<'a> {
    sim: &'a Sim,
    held: Option<&'a str>,
    known: RefCell<HashMap<Pos, Option<Rc<Shapes>>, std::hash::BuildHasherDefault<crate::world::Fx>>>,
}

impl<'a> Eyes<'a> {
    pub fn new(sim: &'a Sim, held: Option<&'a str>) -> Eyes<'a> {
        Eyes { sim, held, known: RefCell::default() }
    }

    fn shapes(&self, p: Pos) -> Option<Rc<Shapes>> {
        let look = || {
            let s = self.sim.get(p);
            let outline = self.sim.outline_boxes(s, p, self.held);
            (!outline.is_empty()).then(|| Rc::new((outline, self.sim.interaction_boxes(s))))
        };
        self.known.borrow_mut().entry(p).or_insert_with(look).clone()
    }

    /// [`Sim::sight`].
    pub fn sight(&self, from: [f64; 3], to: [f64; 3]) -> Option<Sight> {
        let h = self.sim.clip_with(from, to, |p| {
            let shapes = self.shapes(p)?;
            shape_hit(&shapes.0, &shapes.1, from, to, p)
        });
        (!h.miss).then_some(Sight { pos: h.pos, face: h.dir, at: h.loc })
    }

    /// Whether the block at `p` fills its whole cube for the eyes, so nothing shows through it.
    pub fn fills(&self, p: Pos) -> bool {
        self.shapes(p).is_some_and(|s| s.0 == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]])
    }
}

impl Sim {
    /// The first block whose outline the line from `from` to `to` meets, as the crosshair of a
    /// player holding `held` picks it: `Level.clip` with `ClipContext.Block.OUTLINE` and no fluid.
    pub fn sight(&self, from: [f64; 3], to: [f64; 3], held: Option<&str>) -> Option<Sight> {
        Eyes::new(self, held).sight(from, to)
    }

    /// The boxes of the outline of the block at `pos`, in the block's own unit cube.
    pub fn outline(&self, pos: Pos, held: Option<&str>) -> Vec<[f64; 6]> {
        self.outline_boxes(self.get(pos), pos, held)
    }

    /// Whether a player standing upright, or sneaking, has room with its feet at `at`: no block's
    /// collision shape is in its way.
    pub fn room_for_player(&self, at: [f64; 3], sneaking: bool) -> bool {
        // `Player.POSES`: 0.6 wide, 1.8 high standing and 1.5 crouching.
        let (r, h) = (0.3, if sneaking { 1.5 } else { 1.8 });
        // `Entity.canEnterPose` lets the box shrink by a hair.
        let e = 1.0e-7;
        let b = [at[0] - r + e, at[1] + e, at[2] - r + e, at[0] + r - e, at[1] + h - e, at[2] + r - e];
        self.block_solids(&b, &empty_ctx()).is_empty()
    }

    /// Tells the block at `pos` that its neighbours changed, though none did: the shape and
    /// neighbour updates a block put beside it sends.
    pub fn nudge(&mut self, pos: Pos) {
        for d in Dir::ALL {
            let n = pos.offset(d);
            let s = self.get(n);
            self.neighbor_shape_changed(d, pos, n, s, crate::level::flag::ALL, 512);
        }
        let block = self.block(self.get(pos));
        self.neighbor_changed(pos, block, None);
    }

    /// Whether right-clicking the block at `pos` does something of its own, so that a person
    /// sneaks to place a block against it.
    pub fn answers_clicks(&self, pos: Pos) -> bool {
        self.state_answers_clicks(self.get(pos))
    }

    /// [`Sim::answers_clicks`] of a block in the state `s`.
    pub fn state_answers_clicks(&self, s: StateId) -> bool {
        self.reacts_to_clicks(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rules;
    use rdk_core::BlockState;
    use rdk_core::data::GameData;
    use std::sync::Arc;

    fn sim(blocks: &[((i32, i32, i32), &str)]) -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut sim = Sim::new(Arc::new(GameData::from_json(&text).expect("game data")), Rules::default());
        for &((x, y, z), s) in blocks {
            let id = sim.data().id_of(&BlockState::parse(s).unwrap()).unwrap();
            sim.put(Pos::new(x, y, z), id);
        }
        sim
    }

    #[test]
    fn the_eyes_meet_outlines_not_cubes() {
        let sim =
            sim(&[((0, 0, 0), "stone"), ((0, 1, 0), "redstone_wire"), ((0, 1, 1), "smooth_stone_slab[type=bottom]")]);
        // Down onto the dust's dot, and past it onto the stone.
        let down = |x: f64| sim.sight([x, 3.0, 0.5], [x, -1.0, 0.5], None).unwrap();
        assert_eq!((down(0.5).pos, down(0.5).face), (Pos::new(0, 1, 0), Dir::Up));
        assert_eq!((down(0.05).pos, down(0.05).at[1]), (Pos::ZERO, 1.0));
        // Over the slab, and against its upper side.
        assert_eq!(sim.sight([0.5, 1.8, 3.0], [0.5, 1.8, 0.0], None), None);
        let top = sim.sight([0.5, 3.0, 1.5], [0.5, 0.0, 1.5], None).unwrap();
        assert_eq!((top.pos, top.at[1]), (Pos::new(0, 1, 1), 1.5));
    }

    #[test]
    fn a_player_needs_its_own_height_and_width() {
        let sim = sim(&[((0, 0, 0), "stone"), ((0, 2, 0), "smooth_stone_slab[type=top]"), ((1, 1, 0), "stone")]);
        // 1.5 blocks lie between the floor and the slab.
        assert!(!sim.room_for_player([0.5, 1.0, 0.5], false));
        assert!(sim.room_for_player([0.5, 1.0, 0.5], true));
        assert!(!sim.room_for_player([0.8, 1.0, 0.5], true));
    }
}
