//! What a player's look meets: the outline shapes of blocks (`BlockState.getShape`), which the
//! game data leaves out where they differ from the collision shapes, and the ray that clips them
//! and fluids (`Item.getPlayerPOVHitResult`).

use crate::Sim;
use crate::entity::Aabb;
use crate::living::Slot;
use crate::projectile::{BlockHit, add, dist_sqr, scale, shape_clip};
use crate::shooter::view_vector;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// `ClipContext.Fluid`, as far as items use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickFluid {
    None,
    SourceOnly,
    Any,
}

const FULL: Aabb = [0.0, 0.0, 0.0, 16.0, 16.0, 16.0];

/// `Block.column(sizeXZ, minY, maxY)`, in sixteenths as all the shapes here.
fn column(size: f64, lo: f64, hi: f64) -> Aabb {
    column_xz(size, size, lo, hi)
}

/// `Block.column(sizeX, sizeZ, minY, maxY)`.
fn column_xz(x: f64, z: f64, lo: f64, hi: f64) -> Aabb {
    [8.0 - x / 2.0, lo, 8.0 - z / 2.0, 8.0 + x / 2.0, hi, 8.0 + z / 2.0]
}

/// `Block.boxZ(sizeX, minY, maxY, minZ, maxZ)`.
fn box_z(x: f64, y0: f64, y1: f64, z0: f64, z1: f64) -> Aabb {
    [8.0 - x / 2.0, y0, z0, 8.0 + x / 2.0, y1, z1]
}

/// `Shapes.rotateAll` of a box given for north: turned to face `d`.
fn turn(b: Aabb, d: Dir) -> Aabb {
    let [x0, y0, z0, x1, y1, z1] = b;
    match d {
        Dir::North => b,
        Dir::East => [16.0 - z1, y0, x0, 16.0 - z0, y1, x1],
        Dir::South => [16.0 - x1, y0, 16.0 - z1, 16.0 - x0, y1, 16.0 - z0],
        Dir::West => [z0, y0, 16.0 - x1, z1, y1, 16.0 - x0],
        Dir::Up => [x0, 16.0 - z1, y0, x1, 16.0 - z0, y1],
        Dir::Down => [x0, z0, 16.0 - y1, x1, z1, 16.0 - y0],
    }
}

const SIDES: [(&str, Dir); 6] = [
    ("north", Dir::North),
    ("east", Dir::East),
    ("south", Dir::South),
    ("west", Dir::West),
    ("up", Dir::Up),
    ("down", Dir::Down),
];

impl Sim {
    /// `BlockState.getShape(level, pos, context)` relative to the block, for an entity whose main
    /// hand holds `held`. A shape that is the block's collision shape comes from the game data.
    pub(crate) fn outline_boxes(&self, s: StateId, pos: Pos, held: Option<&str>) -> Vec<Aabb> {
        let info = self.p.info(s);
        let get = |k: &str| self.p.data.get(s, k).unwrap_or("");
        let num = |k: &str| get(k).parse::<f64>().unwrap_or(0.0);
        let is = |k: &str| get(k) == "true";
        let facing = SIDES.iter().find(|(n, _)| *n == get("facing")).map_or(Dir::North, |x| x.1);
        let id = info.id.trim_start_matches("minecraft:");
        // The faces a plant or fire clings to, or the whole block for none.
        let faces = |none: Aabb| -> Vec<Aabb> {
            let on: Vec<Aabb> =
                SIDES.iter().filter(|(n, _)| is(n)).map(|&(_, d)| turn(box_z(16.0, 0.0, 16.0, 0.0, 1.0), d)).collect();
            if on.is_empty() { vec![none] } else { on }
        };
        // `Shapes.rotateAttachFace`, for a lever and buttons.
        let attached = |north: Aabb| match get("face") {
            "floor" => turn(turn(north, Dir::Up), facing),
            "ceiling" => turn(turn(turn(north, Dir::Down), Dir::South), facing),
            _ => turn(north, facing),
        };
        let boxes = match info.declarer("getShape") {
            None => vec![FULL],
            Some("AirBlock" | "LiquidBlock" | "BubbleColumnBlock" | "MovingPistonBlock") => return Vec::new(),
            Some("LightBlock") if held != Some("minecraft:light") => return Vec::new(),
            Some("LightBlock") => vec![FULL],
            Some("AttachedStemBlock") => vec![turn(box_z(4.0, 0.0, 10.0, 0.0, 10.0), facing)],
            Some("BambooSaplingBlock") => vec![column(8.0, 0.0, 12.0)],
            Some("BambooStalkBlock") => vec![column(if get("leaves") == "large" { 10.0 } else { 6.0 }, 0.0, 16.0)],
            Some("BannerBlock" | "SignBlock") => vec![column(8.0, 0.0, 16.0)],
            Some("BaseCoralFanBlock" | "BaseCoralPlantTypeBlock") => vec![column(12.0, 0.0, 4.0)],
            Some("BaseCoralPlantBlock" | "CoralPlantBlock") => vec![column(12.0, 0.0, 15.0)],
            Some("BaseCoralWallFanBlock") => vec![turn(box_z(16.0, 4.0, 12.0, 5.0, 16.0), facing)],
            Some("BaseFireBlock") => vec![column(16.0, 0.0, 1.0)],
            Some("FireBlock") => faces(column(16.0, 0.0, 1.0)),
            Some("MultifaceBlock" | "VineBlock") => faces(FULL),
            Some("BasePressurePlateBlock") => {
                vec![column(14.0, 0.0, if is("powered") || num("power") > 0.0 { 0.5 } else { 1.0 })]
            }
            Some("BaseRailBlock") => {
                vec![column(16.0, 0.0, if get("shape").starts_with("ascending") { 8.0 } else { 2.0 })]
            }
            Some("BaseTorchBlock") => vec![column(4.0, 0.0, 10.0)],
            Some("RedstoneWallTorchBlock" | "WallTorchBlock") => {
                vec![turn(box_z(5.0, 3.0, 13.0, 11.0, 16.0), facing)]
            }
            Some("BeetrootBlock" | "CropBlock") => vec![column(16.0, 0.0, 2.0 + num("age") * 2.0)],
            Some("CarrotBlock" | "PotatoBlock") => vec![column(16.0, 0.0, 2.0 + num("age"))],
            Some("NetherWartBlock") => vec![column(16.0, 0.0, 5.0 + num("age") * 3.0)],
            Some("StemBlock") => vec![column(2.0, 0.0, 2.0 + num("age") * 2.0)],
            Some("TorchflowerCropBlock") => vec![column(6.0, 0.0, 6.0 + num("age") * 4.0)],
            Some("PitcherCropBlock") => {
                let age = num("age");
                let height = if age == 0.0 { 4.0 } else { 6.0 } + [0.0f64, 9.0, 11.0, 22.0, 26.0][age as usize];
                let width = if age == 0.0 { 6.0 } else { 10.0 };
                vec![if get("half") == "lower" {
                    column(width, -1.0, (height - 1.0).min(16.0))
                } else {
                    column(width, 0.0, (height - 17.0).max(0.0))
                }]
            }
            Some("BigDripleafBlock") => {
                let mut v = vec![turn(box_z(6.0, 0.0, 13.0, 9.0, 15.0), facing)];
                match get("tilt") {
                    "full" => {}
                    "partial" => v.push(column(16.0, 11.0, 13.0)),
                    _ => v.push(column(16.0, 11.0, 15.0)),
                }
                v
            }
            Some("BigDripleafStemBlock") => vec![turn(box_z(6.0, 0.0, 16.0, 9.0, 15.0), facing)],
            Some("SmallDripleafBlock" | "DryVegetationBlock" | "NetherRootsBlock" | "TallGrassBlock") => {
                vec![column(12.0, 0.0, 13.0)]
            }
            // `BushBlock(properties)` takes the height 13.
            Some("BushBlock") => vec![column(16.0, 0.0, 13.0)],
            Some("ButtonBlock") => {
                // The half behind the 12 pixel cube, or the 14 pixel one when pressed.
                vec![attached(box_z(6.0, 6.0, 10.0, if is("powered") { 15.0 } else { 14.0 }, 16.0))]
            }
            Some("LeverBlock") => vec![attached(box_z(6.0, 4.0, 12.0, 10.0, 16.0))],
            Some("CactusBlock") => vec![column(14.0, 0.0, 16.0)],
            Some("CactusFlowerBlock") => vec![column(14.0, 0.0, 12.0)],
            Some("ComposterBlock") => {
                let floor = (1.0 + num("level").min(7.0) * 2.0).max(2.0);
                vec![
                    column(16.0, 0.0, floor),
                    [0.0, floor, 0.0, 16.0, 16.0, 2.0],
                    [0.0, floor, 14.0, 16.0, 16.0, 16.0],
                    [0.0, floor, 2.0, 2.0, 16.0, 14.0],
                    [14.0, floor, 2.0, 16.0, 16.0, 14.0],
                ]
            }
            // The fence's collision shape is only taller.
            Some("CrossCollisionBlock") => {
                self.p.data.boxes(s).iter().map(|b| [b[0], b[1], b[2], b[3], b[4].min(1.0), b[5]].map(|v| v * 16.0)).collect()
            }
            Some("EndPortalBlock") => vec![column(16.0, 6.0, 12.0)],
            Some("FenceGateBlock") => {
                let along = if matches!(facing, Dir::North | Dir::South) { Dir::North } else { Dir::East };
                vec![turn(box_z(16.0, 0.0, if is("in_wall") { 13.0 } else { 16.0 }, 6.0, 10.0), along)]
            }
            Some("FlowerBedBlock" | "LeafLitterBlock") => {
                // `SegmentableBlock.getShapeCalculator`: the box around the quarters filled.
                let (amount, height) = if info.declarer("getShape") == Some("FlowerBedBlock") {
                    (num("flower_amount"), 3.0)
                } else {
                    (num("segment_amount"), 1.0)
                };
                let mut d = facing;
                let mut all = turn([0.0, 0.0, 0.0, 8.0, height, 8.0], d);
                for _ in 1..amount as i32 {
                    d = d.counter_clockwise();
                    let b = turn([0.0, 0.0, 0.0, 8.0, height, 8.0], d);
                    for k in 0..3 {
                        all[k] = all[k].min(b[k]);
                        all[k + 3] = all[k + 3].max(b[k + 3]);
                    }
                }
                vec![all]
            }
            Some("FlowerBlock") => vec![column(6.0, 0.0, 10.0)],
            Some("FrogspawnBlock") => vec![column(16.0, 0.0, 1.5)],
            Some("GrowingPlantBlock") => vec![match id {
                "kelp" => column(16.0, 0.0, 9.0),
                "kelp_plant" => FULL,
                "twisting_vines" => column(8.0, 0.0, 15.0),
                "twisting_vines_plant" => column(8.0, 0.0, 16.0),
                "weeping_vines" => column(8.0, 9.0, 16.0),
                _ => column(14.0, 0.0, 16.0),
            }],
            Some("HangingMossBlock") => vec![column(14.0, if is("tip") { 2.0 } else { 0.0 }, 16.0)],
            Some("HangingRootsBlock") => vec![column(12.0, 10.0, 16.0)],
            Some("LecternBlock") => vec![
                turn(box_z(16.0, 10.0, 14.0, 1.0, 5.333333), facing),
                turn(box_z(16.0, 12.0, 16.0, 5.333333, 9.666667), facing),
                turn(box_z(16.0, 14.0, 18.0, 9.666667, 14.0), facing),
                column(16.0, 0.0, 2.0),
                column(8.0, 2.0, 14.0),
            ],
            Some("MangrovePropaguleBlock") => {
                let age = if is("hanging") { num("age") as usize } else { 4 };
                vec![column(2.0, [13.0, 10.0, 7.0, 3.0, 0.0][age], 16.0)]
            }
            Some("MossyCarpetBlock") => {
                let mut v = if is("bottom") { vec![column(16.0, 0.0, 1.0)] } else { Vec::new() };
                for &(n, d) in &SIDES[..4] {
                    match get(n) {
                        "low" => v.push(turn(box_z(16.0, 0.0, 10.0, 0.0, 1.0), d)),
                        "tall" => v.push(turn(box_z(16.0, 0.0, 16.0, 0.0, 1.0), d)),
                        _ => {}
                    }
                }
                if v.is_empty() { vec![FULL] } else { v }
            }
            Some("MushroomBlock") => vec![column(6.0, 0.0, 6.0)],
            Some("NetherFungusBlock") => vec![column(8.0, 0.0, 9.0)],
            Some("NetherPortalBlock") => {
                vec![if get("axis") == "x" { column_xz(16.0, 4.0, 0.0, 16.0) } else { column_xz(4.0, 16.0, 0.0, 16.0) }]
            }
            Some("NetherSproutsBlock") => vec![column(12.0, 0.0, 3.0)],
            Some("RedstoneWireBlock") => {
                let mut v = vec![column(10.0, 0.0, 1.0)];
                for &(n, d) in &SIDES[..4] {
                    if matches!(get(n), "side" | "up") {
                        v.push(turn(box_z(10.0, 0.0, 1.0, 0.0, 8.0), d));
                    }
                    if get(n) == "up" {
                        v.push(turn(box_z(10.0, 0.0, 16.0, 0.0, 1.0), d));
                    }
                }
                v
            }
            Some("SaplingBlock" | "SeagrassBlock") => vec![column(12.0, 0.0, 12.0)],
            Some("SugarCaneBlock" | "TallSeagrassBlock") => vec![column(12.0, 0.0, 16.0)],
            Some("ScaffoldingBlock") if held == Some("minecraft:scaffolding") => vec![FULL],
            Some("ScaffoldingBlock") => {
                let mut v = vec![column(16.0, 14.0, 16.0)];
                v.extend(SIDES[..4].iter().map(|&(_, d)| turn([0.0, 0.0, 0.0, 2.0, 16.0, 2.0], d)));
                if is("bottom") {
                    v.push(column(16.0, 0.0, 2.0));
                }
                v
            }
            Some("ShortDryGrassBlock") => vec![column(12.0, 0.0, 10.0)],
            Some("TallDryGrassBlock") => vec![column(14.0, 0.0, 16.0)],
            // `SHAPE_DRAGON_OUTLINE`; the other heads have their collision shape.
            Some("SkullBlock") if id == "dragon_head" => vec![column(8.0, 0.0, 8.5)],
            Some("SnowLayerBlock") => vec![column(16.0, 0.0, num("layers") * 2.0)],
            Some("SporeBlossomBlock") => vec![column(12.0, 13.0, 16.0)],
            Some("StructureVoidBlock") => vec![column(6.0, 5.0, 11.0)],
            Some("SweetBerryBushBlock") => vec![match num("age") as i32 {
                0 => column(10.0, 0.0, 8.0),
                3 => FULL,
                _ => column(14.0, 0.0, 16.0),
            }],
            Some("TripWireBlock") => {
                vec![if is("attached") { column(16.0, 1.0, 2.5) } else { column(16.0, 0.0, 8.0) }]
            }
            Some("TripWireHookBlock") => vec![turn(box_z(6.0, 0.0, 10.0, 10.0, 16.0), facing)],
            Some("WallBannerBlock") => vec![turn(box_z(16.0, 0.0, 12.5, 14.0, 16.0), facing)],
            Some("WallSignBlock") => vec![turn(box_z(16.0, 4.5, 12.5, 14.0, 16.0), facing)],
            Some("WallBlock") => {
                let mut v = if is("up") { vec![column(8.0, 0.0, 16.0)] } else { Vec::new() };
                for &(n, d) in &SIDES[..4] {
                    match get(n) {
                        "low" => v.push(turn(box_z(6.0, 0.0, 14.0, 0.0, 11.0), d)),
                        "tall" => v.push(turn(box_z(6.0, 0.0, 16.0, 0.0, 11.0), d)),
                        _ => {}
                    }
                }
                v
            }
            Some("CeilingHangingSignBlock") => match num("rotation") as i32 {
                0 | 8 => vec![column_xz(14.0, 2.0, 0.0, 10.0)],
                4 | 12 => vec![turn(column_xz(14.0, 2.0, 0.0, 10.0), Dir::East)],
                _ => vec![column(10.0, 0.0, 16.0)],
            },
            Some("WallHangingSignBlock") => {
                let along = if matches!(facing, Dir::North | Dir::South) { Dir::North } else { Dir::East };
                vec![turn(column_xz(16.0, 4.0, 14.0, 16.0), along), turn(column_xz(14.0, 2.0, 0.0, 10.0), along)]
            }
            _ => {
                // `ShulkerBoxBlock.getShape`: the block entity's box, as for its collision.
                if let Some(b) = self.open_shulker_shape(pos) {
                    return vec![b];
                }
                return self.offset_boxes(s, pos, self.p.data.boxes(s).to_vec());
            }
        };
        let by = match info.declarer("getShape") {
            Some("BambooSaplingBlock" | "BambooStalkBlock" | "FlowerBlock" | "MangrovePropaguleBlock") => {
                self.block_offset(s, pos)
            }
            _ => [0.0; 3],
        };
        boxes
            .into_iter()
            .filter(|b| b[4] > b[1])
            .map(|b| std::array::from_fn(|k| b[k] / 16.0 + by[k % 3]))
            .collect()
    }

    /// `Item.getPlayerPOVHitResult`: the block, or the fluid that `fluid` picks, that player `i`
    /// looks at within its reach.
    pub(crate) fn player_pov_hit(&self, i: usize, fluid: PickFluid) -> BlockHit {
        let l = self.living(i);
        let [x, _, z] = self.entities[i].pos;
        let from = [x, self.eye_y(i), z];
        let view = view_vector(l.x_rot, l.y_rot);
        let to = add(from, scale(view, self.container_interaction_range(i)));
        let held = l.item(Slot::MainHand).map(|s| s.item.clone());
        self.clip_with(from, to, |p| {
            let s = self.get(p);
            let block = self.clip_shape(s, &self.outline_boxes(s, p, held.as_deref()), from, to, p);
            let picked = self.fluid(s).filter(|f| match fluid {
                PickFluid::None => false,
                PickFluid::SourceOnly => f.source,
                PickFluid::Any => true,
            });
            let wet = picked.and_then(|f| {
                let height = if self.fluid_at(p.above()).is_some_and(|a| a.kind == f.kind) { 1.0 } else { f.height() };
                shape_clip(&[[0.0, 0.0, 0.0, 1.0, height as f64, 1.0]], from, to, p)
            });
            let far = |h: &Option<BlockHit>| h.as_ref().map_or(f64::MAX, |h| dist_sqr(from, h.loc));
            if far(&block) <= far(&wet) { block } else { wet }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rules;
    use rdk_core::BlockState;
    use rdk_core::data::GameData;
    use std::sync::Arc;

    fn sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = Arc::new(GameData::from_json(&text).expect("game data"));
        let rules = Rules::detect(&data);
        Sim::new(data, rules)
    }

    fn boxes(sim: &Sim, text: &str) -> Vec<Aabb> {
        let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        let v = sim.outline_boxes(s, Pos::new(0, 0, 0), None);
        v.into_iter().map(|b| b.map(|c| c * 16.0)).collect()
    }

    /// A block without collision has an outline all the same, but for air, fluids, moving
    /// pistons, lights and the empty half of a young pitcher crop.
    #[test]
    fn every_block_but_a_few_has_an_outline() {
        let sim = sim();
        for s in 0..sim.data().states.len() as StateId {
            let info = sim.p.info(s);
            let id = info.id.trim_start_matches("minecraft:");
            let none = info.is_a("AirBlock")
                || info.is_a("LiquidBlock")
                || matches!(id, "bubble_column" | "moving_piston" | "light" | "pitcher_crop");
            // A wall may have neither post nor sides.
            if !none && !info.is_a("WallBlock") {
                assert!(!sim.outline_boxes(s, Pos::new(0, 0, 0), None).is_empty(), "{}", sim.data().name(s));
            }
        }
    }

    /// `Shapes.rotateAttachFace` and `rotateHorizontal`, by hand from the boxes facing north.
    #[test]
    fn outlines_turn_with_the_block() {
        let sim = sim();
        let one = |t: &str| boxes(&sim, t)[0];
        assert_eq!(one("lever[face=wall,facing=north]"), [5.0, 4.0, 10.0, 11.0, 12.0, 16.0]);
        assert_eq!(one("lever[face=wall,facing=east]"), [0.0, 4.0, 5.0, 6.0, 12.0, 11.0]);
        assert_eq!(one("lever[face=floor,facing=north]"), [5.0, 0.0, 4.0, 11.0, 6.0, 12.0]);
        assert_eq!(one("lever[face=ceiling,facing=east]"), [4.0, 10.0, 5.0, 12.0, 16.0, 11.0]);
        assert_eq!(one("stone_button[face=floor,facing=north,powered=true]"), [5.0, 0.0, 6.0, 11.0, 1.0, 10.0]);
        assert_eq!(one("wall_torch[facing=south]"), [5.5, 3.0, 0.0, 10.5, 13.0, 5.0]);
        assert_eq!(one("oak_fence[east=false]"), [6.0, 0.0, 6.0, 10.0, 16.0, 10.0]);
        assert_eq!(one("pink_petals[facing=north,flower_amount=1]"), [0.0, 0.0, 0.0, 8.0, 3.0, 8.0]);
        assert_eq!(one("pink_petals[facing=north,flower_amount=3]"), [0.0, 0.0, 0.0, 16.0, 3.0, 16.0]);
    }
}
