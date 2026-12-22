//! Pictures of a build as PNG files: sections as grids of coloured cells, and the whole seen from
//! a corner above. Blocks are plain colours, symbols and arrows; no texture of the game is used.

use crate::compare::turned;
use crate::view::{Legend, Page, arrow, slices};
use rdk_core::transform::{Mirror, Rotation};
use rdk_core::{Axis, BlockState, Dir, Pos, Volume};
use std::io::Write;

type Rgb = [u8; 3];

const PAPER: Rgb = [250, 250, 247];
const INK: Rgb = [30, 30, 34];
const GRID: Rgb = [222, 222, 216];

/// A picture being drawn.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pixels: Vec<Rgb>,
}

impl Picture {
    fn new(width: usize, height: usize) -> Picture {
        Picture { width, height, pixels: vec![PAPER; width * height] }
    }

    /// The colour at a pixel.
    pub fn at(&self, x: usize, y: usize) -> Rgb {
        self.pixels[y * self.width + x]
    }

    fn dot(&mut self, x: i32, y: i32, c: Rgb, alpha: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let p = &mut self.pixels[y as usize * self.width + x as usize];
        for k in 0..3 {
            p[k] = (p[k] as f32 * (1.0 - alpha) + c[k] as f32 * alpha).round() as u8;
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for j in y..y + h {
            for i in x..x + w {
                self.dot(i, j, c, 1.0);
            }
        }
    }

    /// Fills a convex shape: a pixel is in when its centre is.
    fn shape(&mut self, points: &[[f32; 2]], c: Rgb, alpha: f32) {
        let (top, bottom) = ends(points.iter().map(|p| p[1]));
        for y in top.floor() as i32..=bottom.ceil() as i32 {
            let at = y as f32 + 0.5;
            let crossings = (0..points.len()).filter_map(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let within = (a[1] <= at) != (b[1] <= at);
                within.then(|| a[0] + (at - a[1]) / (b[1] - a[1]) * (b[0] - a[0]))
            });
            let (left, right) = ends(crossings);
            if left > right {
                continue;
            }
            for x in (left - 0.5).ceil() as i32..=(right - 0.5).floor() as i32 {
                self.dot(x, y, c, alpha);
            }
        }
    }

    fn line(&mut self, a: [f32; 2], b: [f32; 2], c: Rgb, alpha: f32) {
        let n = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil().max(1.0) as i32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            self.dot(x.floor() as i32, y.floor() as i32, c, alpha);
        }
    }

    fn text(&mut self, x: i32, y: i32, text: &str, scale: i32, c: Rgb) {
        for (i, ch) in text.chars().enumerate() {
            let code = (ch as usize).checked_sub(32).filter(|&n| n < FONT.len()).unwrap_or('?' as usize - 32);
            for (col, bits) in FONT[code].iter().enumerate() {
                for row in (0..7).filter(|row| bits & (1 << row) != 0) {
                    let left = x + (i as i32 * 6 + col as i32) * scale;
                    self.rect(left, y + row * scale, scale, scale, c);
                }
            }
        }
    }

    /// The picture as a PNG file.
    pub fn png(&self) -> Vec<u8> {
        let mut rows = Vec::with_capacity(self.height * (self.width * 3 + 1));
        for row in self.pixels.chunks(self.width) {
            rows.push(0);
            rows.extend(row.iter().flatten());
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&rows).expect("writing to memory");
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            out.extend((data.len() as u32).to_be_bytes());
            let mut crc = flate2::Crc::new();
            crc.update(kind);
            crc.update(data);
            out.extend(kind);
            out.extend(data);
            out.extend(crc.sum().to_be_bytes());
        };
        let mut head = Vec::new();
        head.extend((self.width as u32).to_be_bytes());
        head.extend((self.height as u32).to_be_bytes());
        head.extend([8, 2, 0, 0, 0]);
        chunk(b"IHDR", &head);
        chunk(b"IDAT", &z.finish().expect("writing to memory"));
        chunk(b"IEND", &[]);
        out
    }
}

fn ends(v: impl Iterator<Item = f32>) -> (f32, f32) {
    v.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)))
}

fn shade(c: Rgb, by: f32) -> Rgb {
    c.map(|v| (v as f32 * by).clamp(0.0, 255.0) as u8)
}

fn dark(c: Rgb) -> bool {
    c[0] as u32 * 3 + c[1] as u32 * 6 + (c[2] as u32) < 1200
}

// Colours.

/// Colours by a part of the block's name; the first that fits is taken.
const COLOURS: &[(&str, Rgb)] = &[
    ("redstone_wire", [200, 20, 20]),
    ("redstone_lamp", [190, 120, 60]),
    ("redstone_block", [175, 24, 10]),
    ("redstone_torch", [225, 50, 30]),
    ("redstone_wall_torch", [225, 50, 30]),
    ("repeater", [185, 150, 150]),
    ("comparator", [170, 170, 190]),
    ("observer", [95, 95, 100]),
    ("sticky_piston", [125, 165, 95]),
    ("piston_head", [175, 145, 95]),
    ("piston", [165, 135, 85]),
    ("lever", [130, 105, 75]),
    ("hopper", [70, 72, 78]),
    ("dropper", [135, 135, 135]),
    ("dispenser", [120, 120, 120]),
    ("crafter", [150, 125, 115]),
    ("tnt", [215, 65, 45]),
    ("target", [230, 180, 170]),
    ("note_block", [115, 75, 50]),
    ("jukebox", [125, 80, 55]),
    ("slime", [115, 195, 100]),
    ("honey", [240, 170, 50]),
    ("sculk", [15, 65, 75]),
    ("water", [60, 100, 220]),
    ("lava", [240, 110, 20]),
    ("powered_rail", [205, 165, 60]),
    ("rail", [140, 125, 105]),
    ("chest", [165, 115, 45]),
    ("barrel", [135, 100, 60]),
    ("light_blue", [90, 170, 215]),
    ("light_gray", [155, 155, 150]),
    ("white", [235, 235, 235]),
    ("orange", [235, 120, 25]),
    ("magenta", [190, 70, 180]),
    ("yellow", [245, 200, 45]),
    ("lime", [115, 185, 30]),
    ("pink", [240, 145, 175]),
    ("gray", [70, 75, 78]),
    ("cyan", [25, 140, 145]),
    ("purple", [125, 45, 175]),
    ("blue", [55, 60, 160]),
    ("brown", [115, 75, 45]),
    ("green", [85, 110, 30]),
    ("red", [165, 45, 40]),
    ("black", [30, 30, 35]),
    ("glass", [190, 220, 230]),
    ("ice", [150, 185, 250]),
    ("obsidian", [30, 22, 45]),
    ("deepslate", [80, 80, 85]),
    ("cobble", [125, 125, 125]),
    ("sandstone", [220, 205, 155]),
    ("sand", [220, 207, 163]),
    ("gravel", [130, 125, 122]),
    ("grass", [110, 155, 70]),
    ("leaves", [70, 120, 45]),
    ("moss", [90, 110, 45]),
    ("dirt", [135, 97, 67]),
    ("farmland", [110, 75, 50]),
    ("stone", [130, 130, 130]),
    ("andesite", [137, 137, 138]),
    ("diorite", [190, 190, 192]),
    ("granite", [150, 105, 86]),
    ("quartz", [236, 230, 223]),
    ("iron", [215, 215, 215]),
    ("gold", [245, 205, 60]),
    ("diamond", [100, 230, 220]),
    ("emerald", [45, 200, 90]),
    ("lapis", [35, 70, 140]),
    ("copper", [190, 108, 80]),
    ("coal", [20, 20, 20]),
    ("netherrack", [98, 38, 38]),
    ("nether", [48, 24, 28]),
    ("prismarine", [100, 160, 150]),
    ("end", [220, 222, 160]),
    ("purpur", [170, 126, 170]),
    ("oak", [165, 132, 80]),
    ("spruce", [115, 85, 48]),
    ("birch", [195, 178, 122]),
    ("jungle", [160, 115, 80]),
    ("acacia", [170, 92, 50]),
    ("mangrove", [118, 54, 48]),
    ("cherry", [226, 178, 172]),
    ("bamboo", [195, 172, 80]),
    ("crimson", [101, 48, 70]),
    ("warped", [43, 104, 99]),
    ("lamp", [240, 220, 170]),
    ("torch", [255, 215, 90]),
];

/// A plain colour for a block, brighter for one that is lit or powered.
pub fn colour(s: &BlockState) -> Rgb {
    let id = s.short_name();
    let known = COLOURS.iter().find(|(part, _)| id.contains(part)).map(|c| c.1);
    let base = known.unwrap_or_else(|| {
        // Anything else gets a colour of its own from its name.
        let h = id.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
        [0, 8, 16].map(|k| 90 + ((h >> k) & 0x7f) as u8)
    });
    match id {
        "redstone_wire" => {
            let power = s.get("power").and_then(|p| p.parse::<f32>().ok()).unwrap_or(0.0);
            shade([255, 25, 20], 0.4 + 0.6 * power / 15.0)
        }
        "redstone_torch" | "redstone_wall_torch" if s.get("lit") == Some("false") => shade(base, 0.45),
        _ if s.get("lit") == Some("true") && id.ends_with("lamp") => [255, 215, 130],
        _ => base,
    }
}

fn clear(s: &BlockState) -> bool {
    let id = s.short_name();
    id.contains("glass") || matches!(id, "water" | "bubble_column" | "ice" | "slime_block" | "honey_block")
}

// Sections.

/// The slices of a build side by side, each a grid with a symbol and an arrow in every cell, and
/// the legend under them. `which` picks the slices; without it all that hold something are shown.
pub fn sections(v: &Volume, axis: Axis, which: Option<&[i32]>) -> Picture {
    // Room for a letter of 14 and a gap between it and an arrow on either side, or an H with an
    // arrow over it reads as an A.
    const CELL: i32 = 26;
    const GAP: i32 = 26;
    const ROW: i32 = 18;
    let Some(area) = v.bounds() else { return Picture::new(64, 64) };
    let page = Page::new(area, axis);
    let filled = |n: &i32| page.rows.iter().any(|&r| page.columns.iter().any(|&c| !v.get(page.at(*n, c, r)).is_air()));
    let shown: Vec<i32> = match which {
        Some(w) => w.iter().copied().filter(|n| slices(area, axis).contains(n)).collect(),
        None => slices(area, axis).filter(filled).collect(),
    };
    let legend = Legend::new(v, false);
    let (tile_w, tile_h) = (page.columns.len() as i32 * CELL + GAP + 6, page.rows.len() as i32 * CELL + GAP + 18);
    let n = shown.len().max(1) as i32;
    // As near to square as whole tiles allow.
    let across = (1..=n).min_by_key(|&a| (a * tile_w).max((n + a - 1) / a * tile_h)).unwrap_or(1);
    let longest = legend.entries.iter().map(|e| e.1.to_string().len() as i32 + 10).max().unwrap_or(0);
    let width = (across * tile_w + 10).max(480);
    let legend_columns = (width / (longest * 6 + 40)).max(1);
    let legend_rows = (legend.entries.len() as i32 + legend_columns - 1) / legend_columns;
    let maps = (n + across - 1) / across * tile_h;
    let mut pic = Picture::new(width as usize, (maps + legend_rows * ROW + 20) as usize);
    for (i, &slice) in shown.iter().enumerate() {
        let (left, top) = (i as i32 % across * tile_w + GAP, i as i32 / across * tile_h + 34);
        let name = ['x', 'y', 'z'][axis as usize];
        pic.text(left, top - 30, &format!("{name}={slice}"), 2, INK);
        for (j, c) in page.columns.iter().enumerate().filter(|(_, c)| *c % 5 == 0) {
            pic.text(left + j as i32 * CELL + 4, top - 10, &c.to_string(), 1, INK);
        }
        for (k, r) in page.rows.iter().enumerate() {
            let y = top + k as i32 * CELL;
            if r % 5 == 0 {
                let text = r.to_string();
                pic.text(left - 4 - text.len() as i32 * 6, y + 8, &text, 1, INK);
            }
            for (j, c) in page.columns.iter().enumerate() {
                let x = left + j as i32 * CELL;
                pic.rect(x, y, CELL, CELL, GRID);
                pic.rect(x, y, CELL - 1, CELL - 1, PAPER);
                let s = v.get(page.at(slice, *c, *r));
                if !s.is_air() {
                    cell(&mut pic, x, y, CELL - 1, s, legend.symbol(s), arrow(s).map(|d| page.arrow(d)));
                }
            }
        }
    }
    for (i, (symbol, s, n)) in legend.entries.iter().enumerate() {
        let x = 10 + i as i32 % legend_columns * (longest * 6 + 40);
        let y = maps + 10 + i as i32 / legend_columns * ROW;
        pic.rect(x, y, 16, 16, colour(s));
        let ink = if dark(colour(s)) { PAPER } else { INK };
        pic.text(x + 5 - (symbol.len() as i32 - 1) * 3, y + 5, symbol, 1, ink);
        pic.text(x + 22, y + 5, &format!("{s} x{n}"), 1, INK);
    }
    pic
}

/// One block of a section: its colour, its symbol, and a triangle on the side it faces, or a
/// square in the corner when it faces the viewer and a ring when it faces away.
fn cell(pic: &mut Picture, x: i32, y: i32, size: i32, s: &BlockState, symbol: &str, arrow: Option<char>) {
    let c = colour(s);
    let ink = if dark(c) { PAPER } else { INK };
    pic.rect(x, y, size, size, c);
    let scale = if symbol.len() > 1 { 1 } else { 2 };
    let w = (symbol.chars().count() as i32 * 6 - 1) * scale;
    pic.text(x + (size - w + 1) / 2, y + (size - 7 * scale) / 2, symbol, scale, ink);
    let (l, t, n) = (x as f32, y as f32, size as f32);
    let (m, a) = (n / 2.0, 4.0);
    let tip = match arrow {
        Some('^') => [[m, 0.0], [m + a, a], [m - a, a]],
        Some('v') => [[m, n], [m + a, n - a], [m - a, n - a]],
        Some('<') => [[0.0, m], [a, m - a], [a, m + a]],
        Some('>') => [[n, m], [n - a, m - a], [n - a, m + a]],
        Some('u') => return pic.rect(x + 1, y + 1, 4, 4, ink),
        Some('d') => {
            pic.rect(x + 1, y + 1, 4, 4, ink);
            return pic.rect(x + 2, y + 2, 2, 2, c);
        }
        _ => return,
    };
    pic.shape(&tip.map(|[i, j]| [l + i, t + j]), ink, 1.0);
}

// The whole from a corner.

type Box3 = [f32; 6];

/// The boxes a block is drawn as, in its own unit cube: near enough to know it by.
fn boxes(s: &BlockState) -> Vec<Box3> {
    let id = s.short_name();
    let px = |b: [i32; 6]| b.map(|v| v as f32 / 16.0);
    let is = |k: &str, v: &str| s.get(k) == Some(v);
    let facing = s.get("facing").and_then(Dir::parse).unwrap_or(Dir::North);
    // A plate against the side opposite to where it faces.
    let against = |d: Dir, inset: i32, thick: i32| {
        let (i, o) = (inset, 16 - inset);
        px(match d.opposite() {
            Dir::Down => [i, 0, i, o, thick, o],
            Dir::Up => [i, 16 - thick, i, o, 16, o],
            Dir::North => [i, i, 0, o, o, thick],
            Dir::South => [i, i, 16 - thick, o, o, 16],
            Dir::West => [0, i, i, thick, o, o],
            Dir::East => [16 - thick, i, i, 16, o, o],
        })
    };
    let sides = |mid: i32, low: i32, high: i32| {
        let (a, b) = (8 - mid, 8 + mid);
        let mut v = vec![px([a, low, a, b, high, b])];
        for (k, arm) in [
            ("north", [a, low, 0, b, high, a]),
            ("south", [a, low, b, b, high, 16]),
            ("west", [0, low, a, a, high, b]),
            ("east", [b, low, a, 16, high, b]),
        ] {
            if s.get(k).is_some_and(|v| !matches!(v, "none" | "false")) {
                v.push(px(arm));
            }
        }
        v
    };
    let ends = |tails: &[&str]| tails.iter().any(|t| id.ends_with(t));
    if id == "redstone_wire" {
        return sides(2, 0, 1);
    }
    if ends(&["_wall", "_fence"]) {
        return sides(3, 0, 15);
    }
    if ends(&["_pane", "_bars", "tripwire"]) {
        return sides(1, if id == "tripwire" { 1 } else { 0 }, if id == "tripwire" { 2 } else { 16 });
    }
    if ends(&["_slab"]) {
        return match s.get("type") {
            Some("top") => vec![px([0, 8, 0, 16, 16, 16])],
            Some("double") => vec![px([0, 0, 0, 16, 16, 16])],
            _ => vec![px([0, 0, 0, 16, 8, 16])],
        };
    }
    if ends(&["_stairs"]) {
        let (base, step) = if is("half", "top") { ([8, 16], [0, 8]) } else { ([0, 8], [8, 16]) };
        let [lo, hi] = step;
        let back = match facing {
            Dir::North => [0, lo, 0, 16, hi, 8],
            Dir::South => [0, lo, 8, 16, hi, 16],
            Dir::West => [0, lo, 0, 8, hi, 16],
            _ => [8, lo, 0, 16, hi, 16],
        };
        return vec![px([0, base[0], 0, 16, base[1], 16]), px(back)];
    }
    if ends(&["repeater", "comparator", "daylight_detector"]) {
        return vec![px([0, 0, 0, 16, if id.starts_with('d') { 6 } else { 2 }, 16])];
    }
    if ends(&["rail", "_carpet", "_pressure_plate"]) || id == "snow" {
        let layers = s.get("layers").and_then(|l| l.parse::<i32>().ok()).map_or(1, |l| l * 2);
        return vec![px([0, 0, 0, 16, layers, 16])];
    }
    if ends(&["wall_torch"]) {
        let v = facing.opposite().vec();
        let (x, z) = (7 + v.x * 5, 7 + v.z * 5);
        return vec![px([x, 4, z, x + 2, 13, z + 2])];
    }
    if ends(&["torch", "candle", "lightning_rod", "end_rod", "chain"]) {
        return vec![px([7, 0, 7, 9, 10, 9])];
    }
    if id == "lever" || ends(&["_button"]) {
        let d = match s.get("face") {
            Some("floor") => Dir::Up,
            Some("ceiling") => Dir::Down,
            _ => facing,
        };
        return vec![against(d, 5, if id == "lever" { 6 } else { 2 })];
    }
    if ends(&["_trapdoor"]) {
        return vec![match (is("open", "true"), is("half", "top")) {
            (true, _) => against(facing, 0, 3),
            (false, true) => against(Dir::Down, 0, 3),
            (false, false) => against(Dir::Up, 0, 3),
        }];
    }
    if ends(&["_door"]) {
        return vec![against(facing, 0, 3)];
    }
    if ends(&["wall_sign", "ladder", "tripwire_hook", "wall_banner"]) {
        return vec![against(facing, 1, 2)];
    }
    if id == "hopper" {
        let v = facing.vec();
        let (x, y, z) = (6 + v.x * 6, if facing == Dir::Down { 0 } else { 4 }, 6 + v.z * 6);
        return vec![px([x, y, z, x + 4, y + 4, z + 4]), px([4, 4, 4, 12, 10, 12]), px([0, 10, 0, 16, 16, 16])];
    }
    if id == "piston_head" {
        let v = facing.opposite().vec();
        let shaft = [6 + v.x.min(0) * 6, 6 + v.y.min(0) * 6, 6 + v.z.min(0) * 6];
        let end = [10 + v.x.max(0) * 6, 10 + v.y.max(0) * 6, 10 + v.z.max(0) * 6];
        return vec![against(facing.opposite(), 0, 4), px([shaft[0], shaft[1], shaft[2], end[0], end[1], end[2]])];
    }
    if ends(&["piston"]) && is("extended", "true") {
        return vec![against(facing, 0, 12)];
    }
    if matches!(id, "chest" | "trapped_chest" | "ender_chest") || ends(&["copper_chest"]) {
        return vec![px([1, 0, 1, 15, 14, 15])];
    }
    if matches!(id, "water" | "lava") {
        return vec![px([0, 0, 0, 16, 14, 16])];
    }
    if ends(&["sapling", "flower_pot", "mushroom", "_grass", "kelp", "sugar_cane", "vine"]) || id.starts_with("potted_") {
        return vec![px([4, 0, 4, 12, 12, 12])];
    }
    vec![px([0, 0, 0, 16, 16, 16])]
}

/// The build seen from above one corner: `from` turns it first, so [`Rotation::None`] looks from
/// the south-east and each quarter turn brings the next corner round. An `N` marks north.
pub fn oblique(v: &Volume, from: Rotation) -> Picture {
    const LEGEND_ROW: i32 = 18;
    let v = &turned(v, from, Mirror::None);
    let Some(area) = v.bounds() else { return Picture::new(64, 64) };
    let size = area.size();
    // Big builds get smaller blocks, so the picture stays within some 1400 pixels.
    let span = (size.x + size.z).max(size.y + (size.x + size.z) / 2) as f32;
    let unit = (1400.0 / span / 0.87).clamp(4.0, 36.0).floor();
    let (dx, dy) = (unit * 0.866, unit * 0.5);
    let min = area.min;
    let left = size.z as f32 * dx + 30.0;
    let top = size.y as f32 * unit + 30.0;
    let to = |x: f32, y: f32, z: f32| [left + (x - z) * dx, top + (x + z) * dy - y * unit];
    let legend = Legend::new(v, false);
    let longest = legend.entries.iter().map(|e| e.1.short_name().len() as i32 + 8).max().unwrap_or(0) * 6 + 30;
    let width = (((size.x + size.z) as f32 * dx + 60.0) as i32).max(longest + 20);
    let kinds: Vec<(Rgb, String, usize)> = legend.entries.iter().fold(Vec::new(), |mut k, (_, s, n)| {
        match k.iter_mut().find(|e| e.1 == s.short_name()) {
            Some(e) => e.2 += n,
            None => k.push((colour(s), s.short_name().to_string(), *n)),
        }
        k
    });
    let columns = ((width - 20) / longest).max(1);
    let bottom = (top + (size.x + size.z) as f32 * dy + 24.0) as i32;
    let rows = (kinds.len() as i32 + columns - 1) / columns;
    let mut pic = Picture::new(width as usize, (bottom + rows * LEGEND_ROW + 10) as usize);
    // Far blocks first, each hiding what it stands before.
    let mut blocks: Vec<(Pos, &BlockState)> = v.solid().collect();
    blocks.sort_by_key(|(p, _)| (p.x + p.y + p.z, p.y));
    let whole = |p: Pos| {
        v.try_get(p).is_some_and(|s| !s.is_air() && !clear(s) && boxes(s) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]])
    };
    for (p, s) in blocks {
        let hidden = [Dir::Up, Dir::South, Dir::East].map(|d| whole(p.offset(d)));
        if hidden == [true; 3] {
            continue;
        }
        let o = [(p.x - min.x) as f32, (p.y - min.y) as f32, (p.z - min.z) as f32];
        let mut bs = boxes(s);
        bs.sort_by(|a, b| (a[0] + a[1] + a[2]).total_cmp(&(b[0] + b[1] + b[2])));
        let front = arrow(s);
        for b in &bs {
            block_box(&mut pic, &to, o, b, colour(s), if clear(s) { 0.45 } else { 1.0 }, front, hidden);
        }
    }
    for (i, (c, name, n)) in kinds.iter().enumerate() {
        let (x, y) = (10 + i as i32 % columns * longest, bottom + i as i32 / columns * LEGEND_ROW);
        pic.rect(x, y, 14, 14, *c);
        pic.text(x + 20, y + 4, &format!("{name} x{n}"), 1, INK);
    }
    // Where north went as the build was turned.
    let north = from.dir(Dir::North).vec();
    let (cx, cy) = (24.0, 34.0);
    let end = [cx + (north.x - north.z) as f32 * 14.0, cy + (north.x + north.z) as f32 * 8.0];
    pic.line([cx, cy], end, INK, 1.0);
    pic.text(end[0] as i32 - 5, end[1] as i32 - if end[1] < cy { 16 } else { -3 }, "N", 2, INK);
    pic
}

/// Draws the three visible sides of a box of the block at `o`, with an arrow on each side its
/// front can be told from, and a square on the front itself.
#[allow(clippy::too_many_arguments)]
fn block_box(
    pic: &mut Picture,
    to: &impl Fn(f32, f32, f32) -> [f32; 2],
    o: [f32; 3],
    b: &Box3,
    c: Rgb,
    alpha: f32,
    front: Option<Dir>,
    hidden: [bool; 3],
) {
    let at = |x: f32, y: f32, z: f32| to(o[0] + x, o[1] + y, o[2] + z);
    for (i, d) in [Dir::Up, Dir::South, Dir::East].into_iter().enumerate() {
        if hidden[i] {
            continue;
        }
        // A point on the side, from two numbers 0 to 1 along its edges.
        let on = |u: f32, w: f32| {
            let mix = |k: usize, t: f32| b[k] + (b[k + 3] - b[k]) * t;
            match d {
                Dir::Up => at(mix(0, u), b[4], mix(2, w)),
                Dir::South => at(mix(0, u), mix(1, 1.0 - w), b[5]),
                _ => at(b[3], mix(1, 1.0 - w), mix(2, 1.0 - u)),
            }
        };
        let corners = [on(0.0, 0.0), on(1.0, 0.0), on(1.0, 1.0), on(0.0, 1.0)];
        let lit = shade(c, [1.0, 0.8, 0.62][i]);
        pic.shape(&corners, lit, alpha);
        for k in 0..4 {
            pic.line(corners[k], corners[(k + 1) % 4], shade(lit, 0.7), 0.6);
        }
        let Some(front) = front else { continue };
        let ink = if dark(lit) { PAPER } else { INK };
        if front == d {
            let inner = [on(0.3, 0.3), on(0.7, 0.3), on(0.7, 0.7), on(0.3, 0.7)];
            pic.shape(&inner, ink, 0.8);
            continue;
        }
        // Which way along the side's own edges the front lies.
        let way = match (d, front) {
            (Dir::Up, Dir::East) | (Dir::South, Dir::East) | (Dir::East, Dir::North) => [1.0, 0.0],
            (Dir::Up, Dir::West) | (Dir::South, Dir::West) | (Dir::East, Dir::South) => [-1.0, 0.0],
            (Dir::Up, Dir::South) | (Dir::South | Dir::East, Dir::Down) => [0.0, 1.0],
            (Dir::Up, Dir::North) | (Dir::South | Dir::East, Dir::Up) => [0.0, -1.0],
            _ => continue,
        };
        let [u, w] = way;
        let tip = |along: f32, off: f32| on(0.5 + u * along + w * off, 0.5 + w * along + u * off);
        pic.shape(&[tip(0.38, 0.0), tip(-0.1, 0.28), tip(-0.1, -0.28)], ink, 0.8);
    }
}

/// A 5 by 7 letter for each printable ASCII character: five columns, the top row in bit 0.
#[rustfmt::skip]
const FONT: [[u8; 5]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00], [0x00, 0x00, 0x5f, 0x00, 0x00], [0x00, 0x07, 0x00, 0x07, 0x00],
    [0x14, 0x7f, 0x14, 0x7f, 0x14], [0x24, 0x2a, 0x7f, 0x2a, 0x12], [0x23, 0x13, 0x08, 0x64, 0x62],
    [0x36, 0x49, 0x56, 0x20, 0x50], [0x00, 0x08, 0x07, 0x03, 0x00], [0x00, 0x1c, 0x22, 0x41, 0x00],
    [0x00, 0x41, 0x22, 0x1c, 0x00], [0x2a, 0x1c, 0x7f, 0x1c, 0x2a], [0x08, 0x08, 0x3e, 0x08, 0x08],
    [0x00, 0x50, 0x30, 0x00, 0x00], [0x08, 0x08, 0x08, 0x08, 0x08], [0x00, 0x60, 0x60, 0x00, 0x00],
    [0x20, 0x10, 0x08, 0x04, 0x02], [0x3e, 0x51, 0x49, 0x45, 0x3e], [0x00, 0x42, 0x7f, 0x40, 0x00],
    [0x72, 0x49, 0x49, 0x49, 0x46], [0x21, 0x41, 0x49, 0x4d, 0x33], [0x18, 0x14, 0x12, 0x7f, 0x10],
    [0x27, 0x45, 0x45, 0x45, 0x39], [0x3c, 0x4a, 0x49, 0x49, 0x31], [0x41, 0x21, 0x11, 0x09, 0x07],
    [0x36, 0x49, 0x49, 0x49, 0x36], [0x46, 0x49, 0x49, 0x29, 0x1e], [0x00, 0x00, 0x14, 0x00, 0x00],
    [0x00, 0x40, 0x34, 0x00, 0x00], [0x00, 0x08, 0x14, 0x22, 0x41], [0x14, 0x14, 0x14, 0x14, 0x14],
    [0x00, 0x41, 0x22, 0x14, 0x08], [0x02, 0x01, 0x59, 0x09, 0x06], [0x3e, 0x41, 0x5d, 0x59, 0x4e],
    [0x7c, 0x12, 0x11, 0x12, 0x7c], [0x7f, 0x49, 0x49, 0x49, 0x36], [0x3e, 0x41, 0x41, 0x41, 0x22],
    [0x7f, 0x41, 0x41, 0x41, 0x3e], [0x7f, 0x49, 0x49, 0x49, 0x41], [0x7f, 0x09, 0x09, 0x09, 0x01],
    [0x3e, 0x41, 0x41, 0x51, 0x73], [0x7f, 0x08, 0x08, 0x08, 0x7f], [0x00, 0x41, 0x7f, 0x41, 0x00],
    [0x20, 0x40, 0x41, 0x3f, 0x01], [0x7f, 0x08, 0x14, 0x22, 0x41], [0x7f, 0x40, 0x40, 0x40, 0x40],
    [0x7f, 0x02, 0x1c, 0x02, 0x7f], [0x7f, 0x04, 0x08, 0x10, 0x7f], [0x3e, 0x41, 0x41, 0x41, 0x3e],
    [0x7f, 0x09, 0x09, 0x09, 0x06], [0x3e, 0x41, 0x51, 0x21, 0x5e], [0x7f, 0x09, 0x19, 0x29, 0x46],
    [0x26, 0x49, 0x49, 0x49, 0x32], [0x03, 0x01, 0x7f, 0x01, 0x03], [0x3f, 0x40, 0x40, 0x40, 0x3f],
    [0x1f, 0x20, 0x40, 0x20, 0x1f], [0x3f, 0x40, 0x38, 0x40, 0x3f], [0x63, 0x14, 0x08, 0x14, 0x63],
    [0x03, 0x04, 0x78, 0x04, 0x03], [0x61, 0x59, 0x49, 0x4d, 0x43], [0x00, 0x7f, 0x41, 0x41, 0x41],
    [0x02, 0x04, 0x08, 0x10, 0x20], [0x00, 0x41, 0x41, 0x41, 0x7f], [0x04, 0x02, 0x01, 0x02, 0x04],
    [0x40, 0x40, 0x40, 0x40, 0x40], [0x00, 0x03, 0x07, 0x08, 0x00], [0x20, 0x54, 0x54, 0x78, 0x40],
    [0x7f, 0x28, 0x44, 0x44, 0x38], [0x38, 0x44, 0x44, 0x44, 0x28], [0x38, 0x44, 0x44, 0x28, 0x7f],
    [0x38, 0x54, 0x54, 0x54, 0x18], [0x00, 0x08, 0x7e, 0x09, 0x02], [0x0c, 0x52, 0x52, 0x4a, 0x3c],
    [0x7f, 0x08, 0x04, 0x04, 0x78], [0x00, 0x44, 0x7d, 0x40, 0x00], [0x20, 0x40, 0x40, 0x3d, 0x00],
    [0x7f, 0x10, 0x28, 0x44, 0x00], [0x00, 0x41, 0x7f, 0x40, 0x00], [0x7c, 0x04, 0x78, 0x04, 0x78],
    [0x7c, 0x08, 0x04, 0x04, 0x78], [0x38, 0x44, 0x44, 0x44, 0x38], [0x7c, 0x18, 0x24, 0x24, 0x18],
    [0x18, 0x24, 0x24, 0x18, 0x7c], [0x7c, 0x08, 0x04, 0x04, 0x08], [0x48, 0x54, 0x54, 0x54, 0x24],
    [0x04, 0x04, 0x3f, 0x44, 0x24], [0x3c, 0x40, 0x40, 0x20, 0x7c], [0x1c, 0x20, 0x40, 0x20, 0x1c],
    [0x3c, 0x40, 0x30, 0x40, 0x3c], [0x44, 0x28, 0x10, 0x28, 0x44], [0x4c, 0x50, 0x50, 0x50, 0x3c],
    [0x44, 0x64, 0x54, 0x4c, 0x44], [0x00, 0x08, 0x36, 0x41, 0x00], [0x00, 0x00, 0x77, 0x00, 0x00],
    [0x00, 0x41, 0x36, 0x08, 0x00], [0x02, 0x01, 0x02, 0x04, 0x02],
];

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::Area;

    fn sample() -> Volume {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(3, 1, 2)));
        for x in 0..4 {
            for z in 0..3 {
                v.set(Pos::new(x, 0, z), BlockState::new("stone"));
            }
        }
        v.set(Pos::new(1, 1, 1), BlockState::parse("observer[facing=east,powered=false]").unwrap());
        v
    }

    #[test]
    fn a_png_unpacks_to_the_pixels_drawn() {
        use std::io::Read;
        let pic = sections(&sample(), Axis::Y, None);
        let png = pic.png();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let size = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!((size(16), size(20)), (pic.width, pic.height));
        // The header chunk is 25 bytes, then comes the data chunk.
        let data = &png[41..41 + size(33)];
        let mut rows = Vec::new();
        flate2::read::ZlibDecoder::new(data).read_to_end(&mut rows).unwrap();
        assert_eq!(rows.len(), pic.height * (pic.width * 3 + 1));
        let (x, y) = (30, 40);
        let i = y * (pic.width * 3 + 1) + 1 + x * 3;
        assert_eq!(rows[i..i + 3], pic.at(x, y));
        // The end chunk is the same in every file.
        assert_eq!(png[png.len() - 12..], *b"\0\0\0\0IEND\xae\x42\x60\x82");
    }

    #[test]
    fn a_section_shows_each_block_in_its_cell() {
        let v = sample();
        let pic = sections(&v, Axis::Y, Some(&[1]));
        // The second cell of the second row, by its lower left corner.
        let own = colour(v.get(Pos::new(1, 1, 1)));
        assert_eq!(pic.at(26 + 26 + 1, 34 + 26 + 23), own);
        assert_eq!(pic.at(26 + 1, 34 + 23), PAPER);
        // The arrow lies on its right edge, and no other.
        assert_eq!(pic.at(26 + 26 + 24, 34 + 26 + 12), PAPER);
        assert_eq!(pic.at(26 + 26, 34 + 26 + 12), own);
    }

    /// An arrow that touched its letter would make another letter of it.
    #[test]
    fn a_letter_and_its_arrow_stay_apart() {
        for (facing, rows) in [("north", 4..5), ("south", 20..21)] {
            let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(0, 0, 0)));
            v.set(Pos::ZERO, BlockState::parse(&format!("observer[facing={facing},powered=false]")).unwrap());
            let pic = sections(&v, Axis::Y, None);
            let own = colour(v.get(Pos::ZERO));
            for y in rows {
                assert!((0..25).all(|x| pic.at(26 + x, 34 + y) == own), "{facing}");
            }
            // There is an arrow.
            let edge = if facing == "north" { 0 } else { 24 };
            assert_ne!(pic.at(26 + 12, 34 + edge), own, "{facing}");
        }
    }

    /// The front of a block shows on the side it is on, from every corner.
    #[test]
    fn a_corner_view_tells_where_a_block_faces() {
        // Which of the top, the south and the east side has the square of a front: its corners
        // are inked, where an arrow leaves some of them bare.
        let front = |facing: &str, from: Rotation| {
            let mut v = Volume::new(Area::new(Pos::ZERO, Pos::ZERO));
            v.set(Pos::ZERO, BlockState::parse(&format!("observer[facing={facing},powered=false]")).unwrap());
            let pic = oblique(&v, from);
            let bright = |x: f32, y: f32, z: f32| {
                let (dx, dy) = (36.0 * 0.866, 36.0 * 0.5);
                let (px, py) = (dx + 30.0 + (x - z) * dx, 36.0 + 30.0 + (x + z) * dy - y * 36.0);
                pic.at(px as usize, py as usize)[0] > 180
            };
            let corners = [(0.35, 0.35), (0.65, 0.35), (0.65, 0.65), (0.35, 0.65)];
            [
                corners.iter().all(|&(u, w)| bright(u, 1.0, w)),
                corners.iter().all(|&(u, w)| bright(u, w, 1.0)),
                corners.iter().all(|&(u, w)| bright(1.0, w, u)),
            ]
        };
        let (none, quarter) = (Rotation::None, Rotation::Cw90);
        assert_eq!(front("up", none), [true, false, false]);
        assert_eq!(front("south", none), [false, true, false]);
        assert_eq!(front("east", none), [false, false, true]);
        assert_eq!(front("north", none), [false; 3]);
        // Turned a quarter clockwise, north comes to the east.
        assert_eq!(front("north", quarter), [false, false, true]);
        assert_eq!(front("east", quarter), [false, true, false]);
    }

    #[test]
    fn halves_are_drawn_where_they_are() {
        let of = |t: &str| boxes(&BlockState::parse(t).unwrap());
        let (low, high) = ([0.0, 0.0, 0.0, 1.0, 0.5, 1.0], [0.0, 0.5, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(of("oak_slab[type=bottom]"), [low]);
        assert_eq!(of("oak_slab[type=top]"), [high]);
        // The back of stairs is on the side they face.
        assert_eq!(of("oak_stairs[facing=north,half=bottom]"), [low, [0.0, 0.5, 0.0, 1.0, 1.0, 0.5]]);
        assert_eq!(of("oak_stairs[facing=south,half=top]"), [high, [0.0, 0.0, 0.5, 1.0, 0.5, 1.0]]);
        assert_eq!(of("oak_stairs[facing=west,half=bottom]"), [low, [0.0, 0.5, 0.0, 0.5, 1.0, 1.0]]);
        assert_eq!(of("oak_stairs[facing=east,half=bottom]"), [low, [0.5, 0.5, 0.0, 1.0, 1.0, 1.0]]);
    }

    #[test]
    fn lit_and_powered_blocks_are_brighter() {
        let c = |t: &str| colour(&BlockState::parse(t).unwrap());
        let sum = |c: Rgb| c.iter().map(|v| *v as u32).sum::<u32>();
        assert!(sum(c("redstone_wire[power=15]")) > sum(c("redstone_wire[power=0]")) + 60);
        assert!(sum(c("redstone_lamp[lit=true]")) > sum(c("redstone_lamp[lit=false]")) + 60);
        assert!(sum(c("redstone_torch[lit=true]")) > sum(c("redstone_torch[lit=false]")) + 60);
    }

    #[test]
    fn a_corner_view_hides_what_stands_behind() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(1, 1, 1)));
        v.set(Pos::ZERO, BlockState::new("gold_block"));
        v.set(Pos::new(1, 1, 1), BlockState::new("diamond_block"));
        let count = |pic: &Picture, id: &str| {
            let c = colour(&BlockState::new(id));
            let legend = 14 * 14;
            pic.pixels.iter().filter(|p| **p == c).count() - legend
        };
        // The near block stands right before the far one, corner to corner.
        let near = oblique(&v, Rotation::None);
        assert_eq!(count(&near, "gold_block"), 0);
        assert!(count(&near, "diamond_block") > 100);
        assert!(count(&oblique(&v, Rotation::Cw90), "gold_block") > 100);
    }
}
