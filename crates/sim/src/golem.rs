//! Mobs built from blocks: `BlockPattern.find`, `CarvedPumpkinBlock`'s snow, iron and copper
//! golem patterns and `WitherSkullBlock`'s wither. All four are made; the copper golem's
//! copper block becomes a copper chest beside it.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// What one pattern cell accepts.
#[derive(Clone, Copy)]
enum Cell {
    Any,
    Air,
    Block(&'static str),
    Tag(&'static str),
    Pumpkin,
    WitherSkull,
    /// An end portal frame with an eye, facing this way.
    Frame(Dir),
}

/// A one-aisle `BlockPattern`: rows from the top down, cells from the left.
struct Pattern {
    rows: &'static [&'static [Cell]],
}

/// `BlockPatternMatch`: where the pattern's top left front cell is and which way it faces.
struct Match {
    origin: Pos,
    forwards: Dir,
    up: Dir,
}

fn step(d: Dir) -> (i32, i32, i32) {
    let p = Pos::new(0, 0, 0).offset(d);
    (p.x, p.y, p.z)
}

impl Match {
    /// `BlockPattern.translateAndRotate`.
    fn at(&self, right: i32, down: i32) -> Pos {
        let f = step(self.forwards);
        let u = step(self.up);
        let r = (f.1 * u.2 - f.2 * u.1, f.2 * u.0 - f.0 * u.2, f.0 * u.1 - f.1 * u.0);
        Pos::new(
            self.origin.x - u.0 * down + r.0 * right,
            self.origin.y - u.1 * down + r.1 * right,
            self.origin.z - u.2 * down + r.2 * right,
        )
    }
}

use Cell::*;
const SNOW: Cell = Block("minecraft:snow_block");
const IRON: Cell = Block("minecraft:iron_block");
const COPPER: Cell = Tag("minecraft:copper");
const SNOW_BASE: Pattern = Pattern { rows: &[&[Any], &[SNOW], &[SNOW]] };
const SNOW_FULL: Pattern = Pattern { rows: &[&[Pumpkin], &[SNOW], &[SNOW]] };
const IRON_BASE: Pattern = Pattern { rows: &[&[Air, Any, Air], &[IRON, IRON, IRON], &[Air, IRON, Air]] };
const IRON_FULL: Pattern = Pattern { rows: &[&[Air, Pumpkin, Air], &[IRON, IRON, IRON], &[Air, IRON, Air]] };
const COPPER_BASE: Pattern = Pattern { rows: &[&[Any], &[COPPER]] };
const COPPER_FULL: Pattern = Pattern { rows: &[&[Pumpkin], &[COPPER]] };
const SOUL: Cell = Tag("minecraft:wither_summon_base_blocks");
const WITHER_BASE: Pattern = Pattern { rows: &[&[Any, Any, Any], &[SOUL, SOUL, SOUL], &[Air, SOUL, Air]] };
const WITHER_FULL: Pattern =
    Pattern { rows: &[&[WitherSkull, WitherSkull, WitherSkull], &[SOUL, SOUL, SOUL], &[Air, SOUL, Air]] };

const N: Cell = Frame(Dir::North);
const S: Cell = Frame(Dir::South);
const W: Cell = Frame(Dir::West);
const E: Cell = Frame(Dir::East);
/// `EndPortalFrameBlock.getOrCreatePortalShape`.
const END_PORTAL: Pattern = Pattern {
    rows: &[
        &[Any, N, N, N, Any],
        &[W, Any, Any, Any, E],
        &[W, Any, Any, Any, E],
        &[W, Any, Any, Any, E],
        &[Any, S, S, S, Any],
    ],
};

impl Sim {
    /// The front top left of a whole end portal frame around `pos`, as `EnderEyeItem.useOn`
    /// looks for one.
    pub(crate) fn find_end_portal(&self, pos: Pos) -> Option<Pos> {
        self.find(&END_PORTAL, pos).map(|m| m.origin)
    }

    fn cell_takes(&self, c: Cell, s: StateId) -> bool {
        let info = self.p.info(s);
        match c {
            Any => true,
            Air => self.is_air(s),
            Block(id) => info.id == id,
            Tag(t) => info.tags.iter().any(|x| x == t),
            Frame(d) => {
                info.id == "minecraft:end_portal_frame"
                    && self.p.data.get(s, "eye") == Some("true")
                    && self.p.dir(s, crate::blocks::P::Facing) == d
            }
            Pumpkin => info.id == "minecraft:carved_pumpkin" || info.id == "minecraft:jack_o_lantern",
            WitherSkull => {
                info.id == "minecraft:wither_skeleton_skull" || info.id == "minecraft:wither_skeleton_wall_skull"
            }
        }
    }

    /// `BlockPattern.find`: every spot in the cube from `origin` out, every way round.
    fn find(&self, pat: &Pattern, origin: Pos) -> Option<Match> {
        let h = pat.rows.len() as i32;
        let w = pat.rows[0].len() as i32;
        let dist = w.max(h);
        for dz in 0..dist {
            for dy in 0..dist {
                for dx in 0..dist {
                    let o = Pos::new(origin.x + dx, origin.y + dy, origin.z + dz);
                    for forwards in Dir::ALL {
                        for up in Dir::ALL {
                            if up == forwards || up == forwards.opposite() {
                                continue;
                            }
                            let m = Match { origin: o, forwards, up };
                            let all = (0..w).all(|x| {
                                (0..h).all(|y| self.cell_takes(pat.rows[y as usize][x as usize], self.get(m.at(x, y))))
                            });
                            if all {
                                return Some(m);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// `CarvedPumpkinBlock.canSpawnGolem`, which a dispenser checks before placing a pumpkin.
    pub(crate) fn can_spawn_golem(&self, top: Pos) -> bool {
        [SNOW_BASE, IRON_BASE, COPPER_BASE].iter().any(|p| self.find(p, top).is_some())
    }

    fn peaceful(&self) -> bool {
        self.p.data.settings.difficulty == "peaceful"
    }

    /// `WitherSkullBlock.canSpawnMob`, which a dispenser checks before placing a wither skull.
    pub(crate) fn can_spawn_wither(&self, pos: Pos) -> bool {
        pos.y >= self.p.data.settings.min_y + 2 && !self.peaceful() && self.find(&WITHER_BASE, pos).is_some()
    }

    /// `WitherSkullBlock.checkSpawn`: a third wither skeleton skull on soul sand makes a wither.
    pub(crate) fn try_spawn_wither(&mut self, pos: Pos) {
        if !self.cell_takes(WitherSkull, self.get(pos)) || pos.y < self.p.data.settings.min_y || self.peaceful() {
            return;
        }
        let Some(m) = self.find(&WITHER_FULL, pos) else { return };
        let cells: Vec<Pos> = (0..3).flat_map(|x| (0..3).map(move |y| (x, y))).map(|(x, y)| m.at(x, y)).collect();
        for &c in &cells {
            self.set_block(c, self.air(), flag::CLIENTS);
        }
        // `witherBoss.snapTo(..)` facing along the pattern, then `makeInvulnerable`.
        let yaw = if matches!(m.forwards, Dir::East | Dir::West) { 0.0 } else { 90.0 };
        self.spawn_built_wither(m.at(1, 2), yaw);
        let air = self.block(self.air());
        for &c in &cells {
            self.update_neighbors_at(c, air);
        }
    }

    /// `CarvedPumpkinBlock.trySpawnGolem`, from `onPlace`.
    pub(crate) fn try_spawn_golem(&mut self, top: Pos) {
        for (pat, what) in [(SNOW_FULL, "snow golem"), (IRON_FULL, "iron golem"), (COPPER_FULL, "copper golem")] {
            let Some(m) = self.find(&pat, top) else { continue };
            let h = pat.rows.len() as i32;
            let w = pat.rows[0].len() as i32;
            let cells: Vec<Pos> = (0..w).flat_map(|x| (0..h).map(move |y| (x, y))).map(|(x, y)| m.at(x, y)).collect();
            let copper = what == "copper golem";
            let pumpkin = self.get(m.at(0, 0));
            let copper_block = self.get(m.at(0, 1));
            for &c in &cells {
                self.set_block(c, self.air(), flag::CLIENTS);
            }
            let golem = match what {
                "snow golem" => self.spawn_built_golem("minecraft:snow_golem", m.at(0, 2), false),
                "iron golem" => self.spawn_built_golem("minecraft:iron_golem", m.at(1, 2), true),
                _ => self.spawn_built_golem("minecraft:copper_golem", m.at(0, 0), false),
            };
            let air = self.block(self.air());
            for &c in &cells {
                self.update_neighbors_at(c, air);
            }
            if copper {
                self.copper_chest_from(m.at(0, 1), copper_block, pumpkin);
                // `copperGolem.spawn(getWeatherStateFromPattern(match))`.
                if let Some(uid) = golem {
                    let weather = self.copper_weather_of(copper_block);
                    self.copper_golem_spawn(uid, weather);
                }
            }
            return;
        }
    }

    /// `CopperChestBlock.getFromCopperBlock`: the chest of the same weathering and wax.
    fn copper_chest_from(&mut self, at: Pos, copper: StateId, pumpkin: StateId) {
        let id = self.p.info(copper).id.clone();
        let chest = format!("{}_chest", id.trim_end_matches("_block"));
        let chest =
            if self.p.data.block_index(&chest).is_some() { chest } else { "minecraft:copper_chest".to_string() };
        let Some(b) = self.p.data.block_index(&chest) else { return };
        let facing = if self.p.has(pumpkin, P::Facing) { self.p.dir(pumpkin, P::Facing) } else { Dir::North };
        let s = self.p.with_dir(self.p.data.blocks[b as usize].default_state, P::Facing, facing);
        if Dir::HORIZONTAL.iter().any(|&d| self.p.kind(self.get(at.offset(d))) == Kind::Chest) {
            self.note(at, "a copper chest that may pair with the chest beside it; pairing here is not simulated");
        }
        self.set_block(at, s, flag::CLIENTS);
    }
}
