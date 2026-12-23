//! The parts of a growing tree, as [`tree`](crate::tree) reads them from the game data: the trunk
//! placers, foliage placers, mangrove roots and tree decorators of the trees saplings grow into,
//! each copied with its draws in the game's order.

use crate::Sim;
use crate::explosion::shuffle;
use crate::placing::{cos, sin};
use crate::tree::{Attachment, Decorator, FoliageKind, Grown, IntP, Roots, Tree, TrunkKind, at, axis_name, floor_d, floor_f};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// `Direction.AxisDirection.POSITIVE`.
fn positive(d: Dir) -> bool {
    matches!(d, Dir::East | Dir::South | Dir::Up)
}

impl Sim {
    // Trunks.

    /// `TrunkPlacer.validTreePos`, which the upwards branching placer widens to the blocks it
    /// grows through.
    fn trunk_valid(&self, t: &Tree, pos: Pos) -> bool {
        self.valid_tree_pos(pos)
            || matches!(&t.trunk.kind, TrunkKind::UpwardsBranching { grows_through, .. } if self.in_blocks(grows_through, self.get(pos)))
    }

    /// `TrunkPlacer.isFree`: valid for the trunk, or a log.
    pub(crate) fn tree_free(&self, t: &Tree, pos: Pos) -> bool {
        self.trunk_valid(t, pos) || self.p.info(self.get(pos)).has_tag("minecraft:logs")
    }

    /// `TrunkPlacer.placeLog`, turning the log to `axis` when given.
    fn place_log(&mut self, t: &Tree, g: &mut Grown, pos: Pos, axis: Option<Dir>) -> bool {
        if !self.trunk_valid(t, pos) {
            return false;
        }
        let mut s = self.provide(&t.trunk_provider, pos);
        if let Some(d) = axis {
            s = self.p.data.with(s, "axis", axis_name(d));
        }
        self.tree_set(&mut g.trunks, pos, s);
        true
    }

    /// `TrunkPlacer.placeLogIfFree`.
    fn place_log_if_free(&mut self, t: &Tree, g: &mut Grown, pos: Pos) {
        if self.tree_free(t, pos) {
            self.place_log(t, g, pos, None);
        }
    }

    /// `TrunkPlacer.placeBelowTrunkBlock`.
    fn below_trunk(&mut self, t: &Tree, g: &mut Grown, pos: Pos) {
        if let Some(s) = self.provide_optional(&t.below_trunk, pos) {
            self.tree_set(&mut g.trunks, pos, s);
        }
    }

    /// `Direction.Plane.HORIZONTAL.getRandomDirection`.
    fn random_horizontal(&mut self) -> Dir {
        Dir::HORIZONTAL[self.random.next_int(4) as usize]
    }

    /// `TrunkPlacer.placeTrunk`: the logs, and where foliage goes.
    pub(crate) fn place_trunk(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos) -> Vec<Attachment> {
        match &t.trunk.kind {
            TrunkKind::Straight { width } => {
                // The north-west corner of a trunk of two is `(width - 1) / 2` off: at the origin.
                // `BlockPos.betweenClosed` goes along x first.
                let columns: Vec<Pos> =
                    (0..*width).flat_map(|z| (0..*width).map(move |x| at(origin, x, 0, z))).collect();
                for &p in &columns {
                    self.below_trunk(t, g, p.below());
                }
                for y in 0..height {
                    for p in &columns {
                        self.place_log(t, g, p.offset_n(Dir::Up, y), None);
                    }
                }
                vec![Attachment::new(origin.offset_n(Dir::Up, height), 0, *width == 2)]
            }
            TrunkKind::Forking => self.forking_trunk(t, g, height, origin),
            TrunkKind::Giant => self.giant_trunk(t, g, height, origin),
            TrunkKind::MegaJungle => {
                let mut out = self.giant_trunk(t, g, height, origin);
                let mut branch = height - 2 - self.random.next_int(4);
                while branch > height / 2 {
                    let angle = self.random.next_float() * std::f32::consts::TAU;
                    let (mut bx, mut bz) = (0, 0);
                    for b in 0..5 {
                        bx = (1.5f32 + cos(angle as f64) * b as f32) as i32;
                        bz = (1.5f32 + sin(angle as f64) * b as f32) as i32;
                        self.place_log(t, g, at(origin, bx, branch - 3 + b / 2, bz), None);
                    }
                    out.push(Attachment::new(at(origin, bx, branch, bz), -2, false));
                    branch -= 2 + self.random.next_int(4);
                }
                out
            }
            TrunkKind::DarkOak => self.dark_oak_trunk(t, g, height, origin),
            TrunkKind::Fancy => self.fancy_trunk(t, g, height, origin),
            TrunkKind::Bending { min_height_for_leaves, bend_length } => {
                let dir = self.random_horizontal();
                let log_height = height - 1;
                let mut pos = origin;
                self.below_trunk(t, g, pos.below());
                let mut out = Vec::new();
                for i in 0..=log_height {
                    if i + 1 >= log_height + self.random.next_int(2) {
                        pos = pos.offset(dir);
                    }
                    if self.valid_tree_pos(pos) {
                        self.place_log(t, g, pos, None);
                    }
                    if i >= *min_height_for_leaves {
                        out.push(Attachment::new(pos, 0, false));
                    }
                    pos = pos.above();
                }
                let length = bend_length.sample(&mut self.random);
                for _ in 0..=length {
                    if self.valid_tree_pos(pos) {
                        self.place_log(t, g, pos, None);
                    }
                    out.push(Attachment::new(pos, 0, false));
                    pos = pos.offset(dir);
                }
                out
            }
            TrunkKind::UpwardsBranching { branch_chance, extra_length, extra_steps, .. } => {
                let mut out = Vec::new();
                for h in 0..height {
                    let y = origin.y + h;
                    let log = Pos::new(origin.x, y, origin.z);
                    if self.place_log(t, g, log, None) && h < height - 1 && self.random.next_float() < *branch_chance {
                        let dir = self.random_horizontal();
                        let len = extra_length.sample(&mut self.random);
                        let start = 0.max(len - extra_length.sample(&mut self.random) - 1);
                        let steps = extra_steps.sample(&mut self.random);
                        self.upwards_branch(t, g, height, &mut out, log, y, dir, start, steps);
                    }
                    if h == height - 1 {
                        out.push(Attachment::new(Pos::new(origin.x, y + 1, origin.z), 0, false));
                    }
                }
                out
            }
            TrunkKind::Cherry { .. } => self.cherry_trunk(t, g, height, origin),
            TrunkKind::Poplar { above_branches, branches } => {
                self.below_trunk(t, g, origin.below());
                let up_to = height - above_branches.sample(&mut self.random);
                for y in 0..height {
                    let log = origin.offset_n(Dir::Up, y);
                    self.place_log(t, g, log, None);
                    // `Direction.allShuffled`, every log, of which the horizontal ones are kept.
                    let mut dirs = Dir::ALL;
                    shuffle(&mut dirs, &mut self.random);
                    let dirs: Vec<Dir> = dirs.into_iter().filter(|d| d.is_horizontal()).collect();
                    if up_to - 1 == y {
                        let n = branches.sample(&mut self.random);
                        for &d in dirs.iter().take(n as usize) {
                            self.place_log(t, g, log.offset(d), Some(d));
                        }
                    }
                }
                vec![Attachment::new(origin.offset_n(Dir::Up, up_to), 0, false)]
            }
        }
    }

    /// `ForkingTrunkPlacer.placeTrunk`: the acacia's leaning trunk and its branch.
    fn forking_trunk(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos) -> Vec<Attachment> {
        self.below_trunk(t, g, origin.below());
        let mut out = Vec::new();
        let lean = self.random_horizontal();
        let lean_height = height - self.random.next_int(4) - 1;
        let mut lean_steps = 3 - self.random.next_int(3);
        let (mut tx, mut tz) = (origin.x, origin.z);
        let mut ey = None;
        for yo in 0..height {
            let yy = origin.y + yo;
            if yo >= lean_height && lean_steps > 0 {
                tx += lean.vec().x;
                tz += lean.vec().z;
                lean_steps -= 1;
            }
            if self.place_log(t, g, Pos::new(tx, yy, tz), None) {
                ey = Some(yy + 1);
            }
        }
        if let Some(y) = ey {
            out.push(Attachment::new(Pos::new(tx, y, tz), 1, false));
        }
        let (mut tx, mut tz) = (origin.x, origin.z);
        let branch = self.random_horizontal();
        if branch != lean {
            let mut yo = lean_height - self.random.next_int(2) - 1;
            let mut steps = 1 + self.random.next_int(3);
            let mut ey = None;
            while yo < height && steps > 0 {
                if yo >= 1 {
                    let yy = origin.y + yo;
                    tx += branch.vec().x;
                    tz += branch.vec().z;
                    if self.place_log(t, g, Pos::new(tx, yy, tz), None) {
                        ey = Some(yy + 1);
                    }
                }
                yo += 1;
                steps -= 1;
            }
            if let Some(y) = ey {
                out.push(Attachment::new(Pos::new(tx, y, tz), 0, false));
            }
        }
        out
    }

    /// `GiantTrunkPlacer.placeTrunk`: a 2x2 trunk whose top lacks three corners.
    fn giant_trunk(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos) -> Vec<Attachment> {
        let below = origin.below();
        for p in [below, below.offset(Dir::East), below.offset(Dir::South), below.offset(Dir::South).offset(Dir::East)] {
            self.below_trunk(t, g, p);
        }
        for h in 0..height {
            self.place_log_if_free(t, g, at(origin, 0, h, 0));
            if h < height - 1 {
                self.place_log_if_free(t, g, at(origin, 1, h, 0));
                self.place_log_if_free(t, g, at(origin, 1, h, 1));
                self.place_log_if_free(t, g, at(origin, 0, h, 1));
            }
        }
        vec![Attachment::new(origin.offset_n(Dir::Up, height), 0, true)]
    }

    /// `DarkOakTrunkPlacer.placeTrunk`.
    fn dark_oak_trunk(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos) -> Vec<Attachment> {
        let mut out = Vec::new();
        let below = origin.below();
        for p in [below, below.offset(Dir::East), below.offset(Dir::South), below.offset(Dir::South).offset(Dir::East)] {
            self.below_trunk(t, g, p);
        }
        let lean = self.random_horizontal();
        let lean_height = height - self.random.next_int(4);
        let mut lean_steps = 2 - self.random.next_int(3);
        let (x, y, z) = (origin.x, origin.y, origin.z);
        let (mut tx, mut tz) = (x, z);
        let ey = y + height - 1;
        for dy in 0..height {
            if dy >= lean_height && lean_steps > 0 {
                tx += lean.vec().x;
                tz += lean.vec().z;
                lean_steps -= 1;
            }
            let p = Pos::new(tx, y + dy, tz);
            // `TreeFeature.isAirOrLeaves`.
            let s = self.get(p);
            if self.is_air(s) || self.p.info(s).has_tag("minecraft:leaves") {
                self.place_log(t, g, p, None);
                self.place_log(t, g, p.offset(Dir::East), None);
                self.place_log(t, g, p.offset(Dir::South), None);
                self.place_log(t, g, p.offset(Dir::East).offset(Dir::South), None);
            }
        }
        out.push(Attachment::new(Pos::new(tx, ey, tz), 0, true));
        for ox in -1..=2 {
            for oz in -1..=2 {
                if (!(0..=1).contains(&ox) || !(0..=1).contains(&oz)) && self.random.next_int(3) <= 0 {
                    let length = self.random.next_int(3) + 2;
                    for by in 0..length {
                        self.place_log(t, g, Pos::new(x + ox, ey - by - 1, z + oz), None);
                    }
                    out.push(Attachment::new(Pos::new(x + ox, ey, z + oz), 0, false));
                }
            }
        }
        out
    }

    /// `FancyTrunkPlacer.placeTrunk`: the large oak's limbs toward clusters of foliage.
    fn fancy_trunk(&mut self, t: &Tree, g: &mut Grown, tree_height: i32, origin: Pos) -> Vec<Attachment> {
        let height = tree_height + 2;
        let trunk_height = floor_d(height as f64 * 0.618);
        self.below_trunk(t, g, origin.below());
        let clusters = 1.min(floor_d(1.382 + (height as f64 / 13.0).powf(2.0)));
        let trunk_top = origin.y + trunk_height;
        let mut rel = height - 5;
        let mut coords = vec![(origin.offset_n(Dir::Up, rel), trunk_top)];
        while rel >= 0 {
            let shape = tree_shape(height, rel);
            if shape >= 0.0 {
                for _ in 0..clusters {
                    let radius = shape as f64 * (self.random.next_float() as f64 + 0.328);
                    let angle = (self.random.next_float() * 2.0f32) as f64 * std::f64::consts::PI;
                    let x = radius * angle.sin() + 0.5;
                    let z = radius * angle.cos() + 0.5;
                    let start = at(origin, floor_d(x), rel - 1, floor_d(z));
                    let end = start.offset_n(Dir::Up, 5);
                    if self.make_limb(t, g, start, end, false) {
                        let (dx, dz) = (origin.x - start.x, origin.z - start.z);
                        let branch_height = start.y as f64 - ((dx * dx + dz * dz) as f64).sqrt() * 0.381;
                        let top = if branch_height > trunk_top as f64 { trunk_top } else { branch_height as i32 };
                        let base = Pos::new(origin.x, top, origin.z);
                        if self.make_limb(t, g, base, start, false) {
                            coords.push((start, base.y));
                        }
                    }
                }
            }
            rel -= 1;
        }
        self.make_limb(t, g, origin, origin.offset_n(Dir::Up, trunk_height), true);
        let trim = |base: i32| (base - origin.y) as f64 >= height as f64 * 0.2;
        for &(pos, base) in &coords {
            let base_pos = Pos::new(origin.x, base, origin.z);
            if base_pos != pos && trim(base) {
                self.make_limb(t, g, base_pos, pos, true);
            }
        }
        coords.into_iter().filter(|&(_, base)| trim(base)).map(|(pos, _)| Attachment::new(pos, 0, false)).collect()
    }

    /// `FancyTrunkPlacer.makeLimb`: logs along the line from `start` to `end`, or whether they
    /// would all be free.
    fn make_limb(&mut self, t: &Tree, g: &mut Grown, start: Pos, end: Pos, place: bool) -> bool {
        if !place && start == end {
            return true;
        }
        let (dx, dy, dz) = (end.x - start.x, end.y - start.y, end.z - start.z);
        let steps = dx.abs().max(dy.abs()).max(dz.abs());
        let (fx, fy, fz) = (dx as f32 / steps as f32, dy as f32 / steps as f32, dz as f32 / steps as f32);
        for i in 0..=steps {
            let p = at(start, floor_f(0.5f32 + i as f32 * fx), floor_f(0.5f32 + i as f32 * fy), floor_f(0.5f32 + i as f32 * fz));
            if place {
                // `getLogAxis`: along the larger horizontal step from the limb's start, else up.
                let (xd, zd) = ((p.x - start.x).abs(), (p.z - start.z).abs());
                let axis = match xd.max(zd) {
                    0 => Dir::Up,
                    m if xd == m => Dir::East,
                    _ => Dir::South,
                };
                self.place_log(t, g, p, Some(axis));
            } else if !self.tree_free(t, p) {
                return false;
            }
        }
        true
    }

    /// `UpwardsBranchingTrunkPlacer.placeBranch`.
    #[allow(clippy::too_many_arguments)]
    fn upwards_branch(&mut self, t: &Tree, g: &mut Grown, height: i32, out: &mut Vec<Attachment>, log: Pos, y: i32, dir: Dir, start: i32, steps: i32) {
        let mut along = y + start;
        let (mut lx, mut lz) = (log.x, log.z);
        let (mut i, mut steps) = (start, steps);
        while i < height && steps > 0 {
            if i >= 1 {
                let py = y + i;
                lx += dir.vec().x;
                lz += dir.vec().z;
                along = py;
                let p = Pos::new(lx, py, lz);
                if self.place_log(t, g, p, None) {
                    along = py + 1;
                }
                out.push(Attachment::new(p, 0, false));
            }
            i += 1;
            steps -= 1;
        }
        if along - y > 1 {
            let p = Pos::new(lx, along, lz);
            out.push(Attachment::new(p, 0, false));
            out.push(Attachment::new(p.offset_n(Dir::Down, 2), 0, false));
        }
    }

    /// `CherryTrunkPlacer.placeTrunk`.
    fn cherry_trunk(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos) -> Vec<Attachment> {
        let TrunkKind::Cherry { count, start, .. } = &t.trunk.kind else { unreachable!() };
        self.below_trunk(t, g, origin.below());
        let first = 0.max(height - 1 + IntP::Uniform(start.0, start.1).sample(&mut self.random));
        let mut second = 0.max(height - 1 + IntP::Uniform(start.0, start.1 - 1).sample(&mut self.random));
        if second >= first {
            second += 1;
        }
        let n = count.sample(&mut self.random);
        let (middle, both) = (n == 3, n >= 2);
        let trunk_height = if middle {
            height
        } else if both {
            first.max(second) + 1
        } else {
            first + 1
        };
        for y in 0..trunk_height {
            self.place_log(t, g, origin.offset_n(Dir::Up, y), None);
        }
        let mut out = Vec::new();
        if middle {
            out.push(Attachment::new(origin.offset_n(Dir::Up, trunk_height), 0, false));
        }
        let dir = self.random_horizontal();
        let a = self.cherry_branch(t, g, height, origin, dir, dir, first, first < trunk_height - 1);
        out.push(a);
        if both {
            let a = self.cherry_branch(t, g, height, origin, dir, dir.opposite(), second, second < trunk_height - 1);
            out.push(a);
        }
        out
    }

    /// `CherryTrunkPlacer.generateBranch`; sideways logs lie along the tree's direction.
    #[allow(clippy::too_many_arguments)]
    fn cherry_branch(&mut self, t: &Tree, g: &mut Grown, height: i32, origin: Pos, tree_dir: Dir, dir: Dir, offset: i32, middle_up: bool) -> Attachment {
        let TrunkKind::Cherry { end, horizontal, .. } = &t.trunk.kind else { unreachable!() };
        let mut log = origin.offset_n(Dir::Up, offset);
        let end_offset = height - 1 + end.sample(&mut self.random);
        let away = middle_up || end_offset < offset;
        let distance = horizontal.sample(&mut self.random) + away as i32;
        let end_pos = origin.offset_n(dir, distance).offset_n(Dir::Up, end_offset);
        for _ in 0..if away { 2 } else { 1 } {
            log = log.offset(dir);
            self.place_log(t, g, log, Some(tree_dir));
        }
        let vertical = if end_pos.y > log.y { Dir::Up } else { Dir::Down };
        loop {
            let d = log.manhattan(end_pos);
            if d == 0 {
                return Attachment::new(end_pos.above(), 0, false);
            }
            let chance = (end_pos.y - log.y).abs() as f32 / d as f32;
            let up = self.random.next_float() < chance;
            log = log.offset(if up { vertical } else { dir });
            self.place_log(t, g, log, if up { None } else { Some(tree_dir) });
        }
    }

    // Roots.

    /// `MangroveRootPlacer.canPlaceRoot`.
    fn can_place_root(&self, r: &Roots, pos: Pos) -> bool {
        self.valid_tree_pos(pos) || self.in_blocks(&r.grows_through, self.get(pos))
    }

    /// `MangroveRootPlacer.placeRoots`: the column up to the trunk must be free, then each side's
    /// roots are found before any is placed.
    pub(crate) fn place_roots(&mut self, r: &Roots, g: &mut Grown, origin: Pos, trunk_origin: Pos) -> bool {
        let mut column = origin;
        while column.y < trunk_origin.y {
            if !self.can_place_root(r, column) {
                return false;
            }
            column = column.above();
        }
        let mut roots = vec![trunk_origin.below()];
        for d in Dir::HORIZONTAL {
            let pos = trunk_origin.offset(d);
            let mut side = Vec::new();
            if !self.simulate_roots(r, pos, d, trunk_origin, &mut side, 0) {
                return false;
            }
            roots.extend(side);
            roots.push(trunk_origin.offset(d));
        }
        for p in roots {
            self.place_root(r, g, p);
        }
        true
    }

    /// `MangroveRootPlacer.simulateRoots`.
    fn simulate_roots(&mut self, r: &Roots, pos: Pos, dir: Dir, origin: Pos, out: &mut Vec<Pos>, layer: i32) -> bool {
        if layer == r.max_length || out.len() as i32 > r.max_length {
            return false;
        }
        for p in self.potential_roots(r, pos, dir, origin) {
            if self.can_place_root(r, p) {
                out.push(p);
                if !self.simulate_roots(r, p, dir, origin, out, layer + 1) {
                    return false;
                }
            }
        }
        true
    }

    /// `MangroveRootPlacer.potentialRootPositions`.
    fn potential_roots(&mut self, r: &Roots, pos: Pos, dir: Dir, origin: Pos) -> Vec<Pos> {
        let (below, next) = (pos.below(), pos.offset(dir));
        let width = pos.manhattan(origin);
        if width > r.max_width - 3 && width <= r.max_width {
            if self.random.next_float() < r.skew_chance { vec![below, next.below()] } else { vec![below] }
        } else if width > r.max_width || self.random.next_float() < r.skew_chance {
            vec![below]
        } else if self.random.next_bool() {
            vec![next]
        } else {
            vec![below]
        }
    }

    /// `MangroveRootPlacer.placeRoot`: muddy roots in mud, else `RootPlacer.placeRoot`, with moss
    /// above by chance.
    fn place_root(&mut self, r: &Roots, g: &mut Grown, pos: Pos) {
        if self.in_blocks(&r.muddy_in, self.get(pos)) {
            let s = self.provide(&r.muddy, pos);
            let s = self.maybe_waterlogged(pos, s);
            self.tree_set(&mut g.roots, pos, s);
            return;
        }
        if !self.can_place_root(r, pos) {
            return;
        }
        let s = self.provide(&r.provider, pos);
        let s = self.maybe_waterlogged(pos, s);
        self.tree_set(&mut g.roots, pos, s);
        if let Some((chance, above)) = &r.above {
            let up = pos.above();
            if self.random.next_float() < *chance && self.is_air(self.get(up)) {
                let s = self.provide(above, up);
                let s = self.maybe_waterlogged(up, s);
                self.tree_set(&mut g.roots, up, s);
            }
        }
    }

    /// `RootPlacer.getPotentiallyWaterloggedState`: waterlogged where any water is.
    fn maybe_waterlogged(&self, pos: Pos, s: StateId) -> StateId {
        if self.p.data.get(s, "waterlogged").is_none() {
            return s;
        }
        let water = self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        self.p.data.with(s, "waterlogged", if water { "true" } else { "false" })
    }

    // Foliage.

    /// `FoliagePlacer.foliageHeight`.
    pub(crate) fn foliage_height(&mut self, f: &crate::tree::Foliage, tree_height: i32) -> i32 {
        match &f.kind {
            FoliageKind::Blob { height } | FoliageKind::Fancy { height } | FoliageKind::MegaJungle { height } => *height,
            FoliageKind::Spruce { trunk_height } => 4.max(tree_height - trunk_height.sample(&mut self.random)),
            FoliageKind::MegaPine { crown_height } => crown_height.sample(&mut self.random),
            FoliageKind::Acacia => 0,
            FoliageKind::DarkOak => 4,
            FoliageKind::RandomSpread { height, .. } | FoliageKind::Cherry { height, .. } | FoliageKind::Poplar { height, .. } => height.sample(&mut self.random),
        }
    }

    /// `FoliagePlacer.tryPlaceLeaf`: not over persistent leaves, only where a tree may grow, and
    /// waterlogged in a water source.
    fn try_place_leaf(&mut self, t: &Tree, g: &mut Grown, pos: Pos) -> bool {
        if self.p.data.get(self.get(pos), "persistent") == Some("true") || !self.valid_tree_pos(pos) {
            return false;
        }
        let mut s = self.provide(&t.foliage_provider, pos);
        if self.p.data.get(s, "waterlogged").is_some() {
            let source = self.fluid_at(pos).is_some_and(|f| f.source && f.kind == crate::fluids::FluidKind::Water);
            s = self.p.data.with(s, "waterlogged", if source { "true" } else { "false" });
        }
        self.tree_set(&mut g.foliage, pos, s);
        true
    }

    /// `FoliagePlacer.shouldSkipLocation` of each kind.
    fn skip_leaf(&mut self, t: &Tree, dx: i32, y: i32, dz: i32, r: i32, double: bool) -> bool {
        match &t.foliage.kind {
            FoliageKind::Blob { .. } => dx == r && dz == r && (self.random.next_int(2) == 0 || y == 0),
            FoliageKind::Fancy { .. } => {
                let (fx, fz) = (dx as f32 + 0.5f32, dz as f32 + 0.5f32);
                fx * fx + fz * fz > (r * r) as f32
            }
            FoliageKind::Spruce { .. } => dx == r && dz == r && r > 0,
            FoliageKind::MegaPine { .. } | FoliageKind::MegaJungle { .. } => dx + dz >= 7 || dx * dx + dz * dz > r * r,
            FoliageKind::Acacia => {
                if y == 0 {
                    (dx > 1 || dz > 1) && dx != 0 && dz != 0
                } else {
                    dx == r && dz == r && r > 0
                }
            }
            FoliageKind::DarkOak => {
                if y == -1 && !double {
                    dx == r && dz == r
                } else {
                    y == 1 && dx + dz > r * 2 - 2
                }
            }
            FoliageKind::RandomSpread { .. } => false,
            FoliageKind::Cherry { wide_hole, corner_hole, .. } => {
                if y == -1 && (dx == r || dz == r) && self.random.next_float() < *wide_hole {
                    return true;
                }
                let corner = dx == r && dz == r;
                if r > 2 {
                    corner || dx + dz > r * 2 - 2 && self.random.next_float() < *corner_hole
                } else {
                    corner && self.random.next_float() < *corner_hole
                }
            }
            FoliageKind::Poplar { .. } => unreachable!("the poplar has its own rows"),
        }
    }

    /// `FoliagePlacer.shouldSkipLocationSigned`, which the dark oak's widens on a double trunk.
    fn skip_leaf_signed(&mut self, t: &Tree, dx: i32, y: i32, dz: i32, r: i32, double: bool) -> bool {
        if matches!(t.foliage.kind, FoliageKind::DarkOak)
            && y == 0
            && double
            && (dx == -r || dx >= r)
            && (dz == -r || dz >= r)
        {
            return true;
        }
        let (mx, mz) = if double { (dx.abs().min((dx - 1).abs()), dz.abs().min((dz - 1).abs())) } else { (dx.abs(), dz.abs()) };
        self.skip_leaf(t, mx, y, mz, r, double)
    }

    /// `FoliagePlacer.placeLeavesRow`.
    #[allow(clippy::too_many_arguments)]
    fn leaves_row(&mut self, t: &Tree, g: &mut Grown, origin: Pos, r: i32, y: i32, double: bool) {
        let off = double as i32;
        for dx in -r..=r + off {
            for dz in -r..=r + off {
                if !self.skip_leaf_signed(t, dx, y, dz, r, double) {
                    self.try_place_leaf(t, g, at(origin, dx, y, dz));
                }
            }
        }
    }

    /// `FoliagePlacer.placeLeavesRowWithHangingLeavesBelow`.
    #[allow(clippy::too_many_arguments)]
    fn leaves_row_hanging(&mut self, t: &Tree, g: &mut Grown, origin: Pos, r: i32, y: i32, double: bool, hang: f32, extend: f32) {
        self.leaves_row(t, g, origin, r, y, double);
        let off = double as i32;
        let log = origin.below();
        for along in Dir::HORIZONTAL {
            let to_edge = along.clockwise();
            let to_edge_n = if positive(to_edge) { r + off } else { r };
            let mut pos = at(origin, 0, y - 1, 0).offset_n(to_edge, to_edge_n).offset_n(along, -r);
            let mut i = -r;
            while i < r + off {
                let above = g.foliage.contains(pos.above());
                if above && self.try_hanging(t, g, hang, log, pos) {
                    self.try_hanging(t, g, extend, log, pos.below());
                }
                i += 1;
                pos = pos.offset(along);
            }
        }
    }

    /// `FoliagePlacer.tryPlaceExtension`.
    fn try_hanging(&mut self, t: &Tree, g: &mut Grown, chance: f32, log: Pos, pos: Pos) -> bool {
        if pos.manhattan(log) >= 7 || self.random.next_float() > chance {
            return false;
        }
        self.try_place_leaf(t, g, pos)
    }

    /// `FoliagePlacer.createFoliage`: the offset drawn, then the kind's leaves.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create_foliage(&mut self, t: &Tree, g: &mut Grown, a: Attachment, fh: i32, lr: i32) {
        let offset = t.foliage.offset.sample(&mut self.random);
        let (pos, d, fhwo) = (a.pos, a.double, fh + a.height_offset);
        match &t.foliage.kind {
            FoliageKind::Blob { .. } => {
                for yo in (offset - fhwo..=offset).rev() {
                    let r = 0.max(lr + a.radius_offset - 1 - yo / 2);
                    self.leaves_row(t, g, pos, r, yo, d);
                }
            }
            FoliageKind::Fancy { .. } => {
                for yo in (offset - fh..=offset).rev() {
                    let r = lr + (yo != offset && yo != offset - fh) as i32;
                    self.leaves_row(t, g, pos, r, yo, d);
                }
            }
            FoliageKind::Spruce { .. } => {
                let mut r = self.random.next_int(2);
                let (mut max_r, mut min_r) = (1, 0);
                for yo in (-fhwo..=offset).rev() {
                    self.leaves_row(t, g, pos, r, yo, d);
                    if r >= max_r {
                        r = min_r;
                        min_r = 1;
                        max_r = (max_r + 1).min(lr + a.radius_offset);
                    } else {
                        r += 1;
                    }
                }
            }
            FoliageKind::MegaPine { .. } => {
                let mut prev = 0;
                for yy in pos.y - fhwo + offset..=pos.y + offset {
                    let yo = pos.y - yy;
                    let smooth = lr + a.radius_offset + floor_f(yo as f32 / fhwo as f32 * 3.5f32);
                    let jagged = if yo > 0 && smooth == prev && yy & 1 == 0 { smooth + 1 } else { smooth };
                    self.leaves_row(t, g, Pos::new(pos.x, yy, pos.z), jagged, 0, d);
                    prev = smooth;
                }
            }
            FoliageKind::Acacia => {
                let p = pos.offset_n(Dir::Up, offset);
                self.leaves_row(t, g, p, lr + a.radius_offset, -1 - fhwo, d);
                self.leaves_row(t, g, p, lr - 1, -fhwo, d);
                self.leaves_row(t, g, p, lr + a.radius_offset - 1, 0, d);
            }
            FoliageKind::MegaJungle { .. } => {
                let h = if d { fh } else { 1 + self.random.next_int(2) } + a.height_offset;
                for yo in (offset - h..=offset).rev() {
                    self.leaves_row(t, g, pos, lr + a.radius_offset + 1 - yo, yo, d);
                }
            }
            FoliageKind::DarkOak => {
                let p = pos.offset_n(Dir::Up, offset);
                if d {
                    self.leaves_row(t, g, p, lr + 2, -1, d);
                    self.leaves_row(t, g, p, lr + 3, 0, d);
                    self.leaves_row(t, g, p, lr + 2, 1, d);
                    if self.random.next_bool() {
                        self.leaves_row(t, g, p, lr, 2, d);
                    }
                } else {
                    self.leaves_row(t, g, p, lr + 2, -1, d);
                    self.leaves_row(t, g, p, lr + 1, 0, d);
                }
            }
            FoliageKind::RandomSpread { attempts, .. } => {
                for _ in 0..*attempts {
                    let dx = self.random.next_int(lr) - self.random.next_int(lr);
                    let dy = self.random.next_int(fh) - self.random.next_int(fh);
                    let dz = self.random.next_int(lr) - self.random.next_int(lr);
                    self.try_place_leaf(t, g, at(pos, dx, dy, dz));
                }
            }
            FoliageKind::Cherry { hanging, hanging_extension, .. } => {
                let p = pos.offset_n(Dir::Up, offset);
                let r = lr + a.radius_offset - 1;
                self.leaves_row(t, g, p, r - 2, fhwo - 3, d);
                self.leaves_row(t, g, p, r - 1, fhwo - 4, d);
                for y in (0..=fhwo - 5).rev() {
                    self.leaves_row(t, g, p, r, y, d);
                }
                self.leaves_row_hanging(t, g, p, r, -1, d, *hanging, *hanging_extension);
                self.leaves_row_hanging(t, g, p, r - 1, -2, d, *hanging, *hanging_extension);
            }
            FoliageKind::Poplar { side_hole, .. } => {
                let side_hole = *side_hole;
                let p = pos.offset_n(Dir::Up, offset);
                let r = lr + a.radius_offset - 1;
                let flip = self.random.next_bool();
                let row = |sim: &mut Sim, g: &mut Grown, r: i32, y: i32| sim.poplar_row(t, g, p, r, y, d, fhwo, flip, side_hole);
                row(self, g, r - 2, fhwo - 1);
                row(self, g, r - 1, fhwo - 2);
                row(self, g, r - 1, fhwo - 3);
                for y in (1..=fhwo - 4).rev() {
                    row(self, g, r, y);
                }
                self.poplar_logs(t, g, p, r, fhwo - 4, d, fhwo, flip);
                row(self, g, r - 1, 0);
                row(self, g, (r - 2).clamp(1, 2), -1);
            }
        }
    }

    /// `PoplarFoliagePlacer.placeLeavesRow`: rhombus rows with holes drawn in their sides.
    #[allow(clippy::too_many_arguments)]
    fn poplar_row(&mut self, t: &Tree, g: &mut Grown, origin: Pos, r: i32, y: i32, double: bool, fh: i32, flip: bool, side_hole: f32) {
        let off = double as i32;
        for dx in -r..=r + off {
            for dz in -r..=r + off {
                let partial = fh - 1 == y || fh - 2 == y;
                let cut = rhombus_cut(dx, dz, r, partial, flip);
                let (ax, az) = (dx.abs(), dz.abs());
                let skip = if partial && (ax == r || az == r) {
                    true
                } else {
                    let side = (self.random.next_float() <= side_hole) as i32;
                    ax + az > r * 2 - (cut + side)
                };
                if !skip {
                    self.try_place_leaf(t, g, at(origin, dx, y, dz));
                }
            }
        }
    }

    /// `PoplarFoliagePlacer.replaceLeavesWithLog`: the long arms of a wide row turn to sideways
    /// logs, where the leaves are still as placed.
    #[allow(clippy::too_many_arguments)]
    fn poplar_logs(&mut self, t: &Tree, g: &mut Grown, origin: Pos, r: i32, y: i32, double: bool, fh: i32, flip: bool) {
        let off = double as i32;
        for dx in -r..=r + off {
            for dz in -r..=r + off {
                let (ax, az) = (dx.abs(), dz.abs());
                let partial = fh - 1 == y || fh - 2 == y;
                let inside = ax + az <= r * 2 - (rhombus_cut(dx, dz, r, partial, flip) + 2);
                if inside && (az == 0 && r - ax >= 4 || ax == 0 && r - az >= 4) {
                    let p = at(origin, dx, y, dz);
                    let leaf = self.provide(&t.foliage_provider, p);
                    if self.get(p) == leaf {
                        let log = self.provide(&t.trunk_provider, p);
                        let log = self.p.data.with(log, "axis", if az == 0 { "x" } else { "z" });
                        self.tree_set(&mut g.foliage, p, log);
                    }
                }
            }
        }
    }

    // Decorators.

    /// `TreeDecorator.place`, with the context's lists of logs, leaves and roots.
    pub(crate) fn decorate(&mut self, d: &Decorator, logs: &[Pos], leaves: &[Pos], roots: &[Pos], g: &mut Grown) {
        match d {
            Decorator::TrunkVine => {
                for &p in logs {
                    for (side, face) in [(Dir::West, "east"), (Dir::East, "west"), (Dir::North, "south"), (Dir::South, "north")] {
                        if self.random.next_int(3) > 0 && self.is_air(self.get(p.offset(side))) {
                            self.place_vine(g, p.offset(side), face);
                        }
                    }
                }
            }
            Decorator::LeaveVine { chance } => {
                for &p in leaves {
                    for (side, face) in [(Dir::West, "east"), (Dir::East, "west"), (Dir::North, "south"), (Dir::South, "north")] {
                        if self.random.next_float() < *chance && self.is_air(self.get(p.offset(side))) {
                            // `addHangingVine`: up to four more below while there is air.
                            let mut at_pos = p.offset(side);
                            self.place_vine(g, at_pos, face);
                            at_pos = at_pos.below();
                            let mut left = 4;
                            while self.is_air(self.get(at_pos)) && left > 0 {
                                self.place_vine(g, at_pos, face);
                                at_pos = at_pos.below();
                                left -= 1;
                            }
                        }
                    }
                }
            }
            Decorator::AlterGround { provider } => {
                // `TreeFeature.getLowestTrunkOrRootOfTree`.
                let lowest: Vec<Pos> = if roots.is_empty() {
                    logs.to_vec()
                } else if !logs.is_empty() && roots[0].y == logs[0].y {
                    logs.iter().chain(roots).copied().collect()
                } else {
                    roots.to_vec()
                };
                let Some(min_y) = lowest.first().map(|p| p.y) else { return };
                for p in lowest.into_iter().filter(|p| p.y == min_y) {
                    for c in [at(p, -1, 0, -1), at(p, 2, 0, -1), at(p, -1, 0, 2), at(p, 2, 0, 2)] {
                        self.ground_circle(provider, g, c);
                    }
                    for _ in 0..5 {
                        let n = self.random.next_int(64);
                        let (xx, zz) = (n % 8, n / 8);
                        if xx == 0 || xx == 7 || zz == 0 || zz == 7 {
                            self.ground_circle(provider, g, at(p, -3 + xx, 0, -3 + zz));
                        }
                    }
                }
            }
            Decorator::AttachedToLeaves { chance, xz, y, provider, empty, dirs } => {
                let mut blocked = std::collections::HashSet::new();
                let mut order = leaves.to_vec();
                shuffle(&mut order, &mut self.random);
                for leaf in order {
                    let dir = dirs[self.random.next_int(dirs.len() as i32) as usize];
                    let p = leaf.offset(dir);
                    if !blocked.contains(&p) && self.random.next_float() < *chance && (1..=*empty).all(|i| self.is_air(self.get(leaf.offset_n(dir, i)))) {
                        for bx in -xz..=*xz {
                            for by in -y..=*y {
                                for bz in -xz..=*xz {
                                    blocked.insert(at(p, bx, by, bz));
                                }
                            }
                        }
                        let s = self.provide(provider, p);
                        self.tree_set(&mut g.decorations, p, s);
                    }
                }
            }
            Decorator::Beehive { chance } => self.beehive(*chance, logs, leaves, g),
            Decorator::ShelfMushroom { chance } => self.shelf_mushrooms(*chance, logs, g),
        }
    }

    /// `TreeDecorator.Context.placeVine`.
    fn place_vine(&mut self, g: &mut Grown, pos: Pos, face: &str) {
        let Some(vine) = self.p.data.block_index("minecraft:vine") else { return };
        let s = self.p.data.with(self.p.default_of(vine), face, "true");
        self.tree_set(&mut g.decorations, pos, s);
    }

    /// `AlterGroundDecorator.placeCircle` and `placeBlockAt`: from two above to three below, the
    /// first block the provider replaces, stopping at a solid block below the start.
    fn ground_circle(&mut self, provider: &crate::tree::Provider, g: &mut Grown, c: Pos) {
        for xx in -2i32..=2 {
            for zz in -2i32..=2 {
                if xx.abs() == 2 && zz.abs() == 2 {
                    continue;
                }
                let p = at(c, xx, 0, zz);
                for dy in (-3..=2).rev() {
                    let cursor = p.offset_n(Dir::Up, dy);
                    if let Some(s) = self.provide_optional(provider, cursor) {
                        self.tree_set(&mut g.decorations, cursor, s);
                        break;
                    }
                    if !self.is_air(self.get(cursor)) && dy < 0 {
                        break;
                    }
                }
            }
        }
    }

    /// `BeehiveDecorator.place`: a nest facing south beside a log, with two or three bees.
    fn beehive(&mut self, chance: f32, logs: &[Pos], leaves: &[Pos], g: &mut Grown) {
        if logs.is_empty() || self.random.next_float() >= chance {
            return;
        }
        let y = match leaves.first() {
            Some(l) => (l.y - 1).max(logs[0].y + 1),
            None => (logs[0].y + 1 + self.random.next_int(3)).min(logs[logs.len() - 1].y),
        };
        let mut spots: Vec<Pos> =
            logs.iter().filter(|p| p.y == y).flat_map(|&p| [Dir::East, Dir::South, Dir::West].map(|d| p.offset(d))).collect();
        if spots.is_empty() {
            return;
        }
        shuffle(&mut spots, &mut self.random);
        let Some(&hive) = spots.iter().find(|&&p| self.is_air(self.get(p)) && self.is_air(self.get(p.offset(Dir::South)))) else { return };
        let Some(nest) = self.p.data.block_index("minecraft:bee_nest") else { return };
        let s = self.p.data.with(self.p.default_of(nest), "facing", "south");
        self.tree_set(&mut g.decorations, hive, s);
        if self.bes.get(hive).is_none() {
            return;
        }
        let n = 2 + self.random.next_int(2);
        let mut bees = Vec::new();
        for _ in 0..n {
            // `Occupant.create`: a bee in for a drawn time, out after at least 600 ticks.
            let ticks = self.random.next_int(599);
            let mut entity = std::collections::HashMap::new();
            entity.insert("id".to_string(), Nbt::String("minecraft:bee".to_string()));
            let mut bee = std::collections::HashMap::new();
            bee.insert("entity_data".to_string(), Nbt::Compound(entity));
            bee.insert("ticks_in_hive".to_string(), Nbt::Int(ticks));
            bee.insert("min_ticks_in_hive".to_string(), Nbt::Int(600));
            bees.push(Nbt::Compound(bee));
        }
        self.set_be_tag(hive, "bees", Some(Nbt::List(bees)));
    }

    /// `ShelfMushroomDecorator.place`.
    fn shelf_mushrooms(&mut self, chance: f32, logs: &[Pos], g: &mut Grown) {
        if self.random.next_float() >= chance || logs.is_empty() {
            return;
        }
        let (first, last) = (logs[0], logs[logs.len() - 1]);
        if first.y == last.y {
            // A fallen log, which no sapling grows.
            let dirs = if first.x != last.x { [Dir::North, Dir::South] } else { [Dir::East, Dir::West] };
            for &p in logs {
                for d in dirs {
                    if self.random.next_float() <= 0.25 {
                        let m = p.offset(d);
                        let adjacent = |sim: &Sim, q: Pos| Dir::HORIZONTAL.iter().any(|&h| sim.is_shelf_mushroom(q.offset(h)));
                        if self.shelf_replaceable(m) && !adjacent(self, m) && !adjacent(self, p) {
                            self.place_shelf_mushroom(g, m, d);
                        }
                    }
                }
            }
            return;
        }
        let a = self.random_horizontal();
        let dirs = [a, a.clockwise()];
        for &p in logs {
            if !(1..=4).contains(&(p.y - first.y)) {
                continue;
            }
            for d in dirs {
                if self.random.next_float() <= 0.25 {
                    let m = p.offset(d);
                    if self.shelf_replaceable(m) && !self.is_shelf_mushroom(m.below()) {
                        self.place_shelf_mushroom(g, m, d);
                        break;
                    }
                }
            }
        }
    }

    fn is_shelf_mushroom(&self, pos: Pos) -> bool {
        self.p.info(self.get(pos)).id == "minecraft:shelf_mushroom"
    }

    /// `ShelfMushroomDecorator.isBlockReplaceableWithShelfMushroom`: replaceable, with no water
    /// there or beside it.
    fn shelf_replaceable(&self, pos: Pos) -> bool {
        let water = |p: Pos| self.p.info(self.get(p)).id == "minecraft:water";
        self.p.has_flag(self.get(pos), rdk_core::data::flags::REPLACEABLE)
            && ![pos, pos.offset(Dir::East), pos.offset(Dir::West), pos.offset(Dir::North), pos.offset(Dir::South)].into_iter().any(water)
    }

    fn place_shelf_mushroom(&mut self, g: &mut Grown, pos: Pos, facing: Dir) {
        let Some(b) = self.p.data.block_index("minecraft:shelf_mushroom") else { return };
        let age = self.random.next_int(2);
        let s = self.p.data.with(self.p.default_of(b), "age", &age.to_string());
        let s = self.p.data.with(s, "facing", facing.name());
        self.tree_set(&mut g.decorations, pos, s);
    }
}

/// `PoplarFoliagePlacer.getCornerBlocksToCutForRhombusShape`.
fn rhombus_cut(dx: i32, dz: i32, r: i32, partial: bool, flip: bool) -> i32 {
    let small = if flip { dx > 0 && dz > 0 || dz < 0 && dx < 0 } else { dx > 0 && dz < 0 || dz > 0 && dx < 0 };
    if small {
        r - 1
    } else if partial {
        r + 1
    } else {
        r
    }
}

/// `FancyTrunkPlacer.treeShape`: the radius of foliage clusters at height `y`, or below zero
/// where there are none.
fn tree_shape(height: i32, y: i32) -> f32 {
    if (y as f32) < height as f32 * 0.3f32 {
        return -1.0;
    }
    let radius = height as f32 / 2.0f32;
    let adjacent = radius - y as f32;
    let mut distance = ((radius * radius - adjacent * adjacent) as f64).sqrt() as f32;
    if adjacent == 0.0 {
        distance = radius;
    } else if adjacent.abs() >= radius {
        return 0.0;
    }
    distance * 0.5f32
}
