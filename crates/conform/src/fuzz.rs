//! Random cases, and shrinking a case that disagrees down to the few blocks and steps that matter.

mod filled;

pub use filled::{LEFTOVERS, filled_case};

use crate::{Case, Step};
use rdk_core::Pos;

/// A small seeded generator (SplitMix64), so a seed always makes the same case.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];
const ALL: [&str; 6] = ["north", "east", "south", "west", "up", "down"];

/// One random redstone part, as a state text. Only parts the simulator models.
fn part(r: &mut Rng) -> String {
    let h = *r.pick(&HORIZONTAL);
    let a = *r.pick(&ALL);
    let b = *r.pick(&["true", "false"]);
    match r.below(24) {
        0..=2 => "redstone_wire".into(),
        3 => format!("repeater[facing={h},delay={}]", 1 + r.below(4)),
        4 => format!("comparator[facing={h},mode={}]", r.pick(&["compare", "subtract"])),
        5 => "redstone_torch".into(),
        6 => format!("redstone_wall_torch[facing={h}]"),
        7 => format!("lever[face={},facing={h},powered={b}]", r.pick(&["floor", "wall", "ceiling"])),
        8 => "redstone_block".into(),
        9 => (*r.pick(&["stone", "glass", "slime_block", "honey_block", "target", "obsidian", "oak_planks"])).into(),
        10 => format!("piston[facing={a}]"),
        11 => format!("sticky_piston[facing={a}]"),
        12 => format!("observer[facing={a}]"),
        13 => "redstone_lamp".into(),
        14 => format!("{}[face={},facing={h}]", r.pick(&["stone_button", "oak_button"]), r.pick(&["floor", "wall"])),
        15 => "note_block".into(),
        16 => format!("{}[facing={h}]", r.pick(&["oak_door", "iron_door"])),
        17 => format!("{}[facing={h},half={}]", r.pick(&["oak_trapdoor", "iron_trapdoor"]), r.pick(&["top", "bottom"])),
        18 => format!("oak_fence_gate[facing={h}]"),
        19 => format!(
            "{}[shape={}]",
            r.pick(&["rail", "powered_rail", "detector_rail"]),
            r.pick(&["north_south", "east_west"])
        ),
        20 => format!("hopper[facing={}]", r.pick(&["down", "north", "east", "south", "west"])),
        21 => format!("{}[facing={a}]", r.pick(&["dropper", "dispenser"])),
        22 => "waxed_copper_bulb".into(),
        _ => (*r.pick(&["stone_pressure_plate", "light_weighted_pressure_plate"])).into(),
    }
}

/// The side of the square floor random cases are built on.
const SIZE: i32 = 7;

/// A random case: a stone floor, some parts written straight in, then a few placements, clicks,
/// breaks and waits, ending with a wait long enough for most things to settle.
pub fn random_case(seed: u64, profile: &str) -> Case {
    let mut r = Rng::new(seed);
    let mut setup = Vec::new();
    for x in 0..SIZE {
        for z in 0..SIZE {
            setup.push((x, 0, z, "stone".to_string()));
        }
    }
    let cell = |r: &mut Rng| Pos::new(r.below(SIZE as u64) as i32, 1 + r.below(3) as i32, r.below(SIZE as u64) as i32);
    let mut used: Vec<Pos> = Vec::new();
    for _ in 0..4 + r.below(14) {
        let p = cell(&mut r);
        if !used.contains(&p) {
            used.push(p);
            setup.push((p.x, p.y, p.z, part(&mut r)));
        }
    }
    let mut steps = Vec::new();
    for _ in 0..2 + r.below(10) {
        match r.below(10) {
            0..=3 => {
                let p = cell(&mut r);
                if !used.contains(&p) {
                    used.push(p);
                    steps.push(Step::Place { at: p, state: part(&mut r) });
                }
            }
            4..=6 if !used.is_empty() => steps.push(Step::Use { at: *r.pick(&used), look: None }),
            7 if !used.is_empty() => {
                let i = r.below(used.len() as u64) as usize;
                steps.push(Step::Mine { at: used.remove(i) });
            }
            _ => steps.push(Step::Wait { ticks: 1 + r.below(4) as u32 }),
        }
    }
    steps.push(Step::Wait { ticks: 20 });
    Case {
        name: format!("fuzz {seed}"),
        profile: profile.into(),
        setup,
        block_entities: Vec::new(),
        steps,
        start: None,
        dimension: None,
        elsewhere: Vec::new(),
        random_tick_speed: None,
        experiments: Vec::new(),
        chunks: None,
        drift: None,
        trace: None,
        contents: None,
    }
}

/// Makes a case as small as it can while `fails` still holds: drops steps and blocks one at a time
/// and halves waits, until nothing more can go.
pub fn shrink(case: &Case, mut fails: impl FnMut(&Case) -> bool) -> Case {
    let mut best = case.clone();
    loop {
        let mut smaller = false;
        for i in (0..best.steps.len()).rev() {
            let mut c = best.clone();
            c.steps.remove(i);
            if fails(&c) {
                best = c;
                smaller = true;
            }
        }
        for i in (0..best.setup.len()).rev() {
            let mut c = best.clone();
            let (x, y, z, _) = c.setup.remove(i);
            c.block_entities.retain(|b| (b.0, b.1, b.2) != (x, y, z));
            if fails(&c) {
                best = c;
                smaller = true;
            }
        }
        for i in (0..best.block_entities.len()).rev() {
            let mut c = best.clone();
            c.block_entities.remove(i);
            if fails(&c) {
                best = c;
                smaller = true;
            }
        }
        for i in 0..best.steps.len() {
            if let Step::Wait { ticks } = best.steps[i]
                && ticks > 1
            {
                let mut c = best.clone();
                c.steps[i] = Step::Wait { ticks: ticks / 2 };
                if fails(&c) {
                    best = c;
                    smaller = true;
                }
            }
        }
        if !smaller {
            return best;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_makes_the_same_case() {
        let (a, b) = (random_case(7, "p"), random_case(7, "p"));
        assert_eq!(a.setup, b.setup);
        assert_eq!(a.steps, b.steps);
    }

    /// Seeds stand in reports and in the names of corpus files, so theirs must stay the same cases.
    #[test]
    fn the_seeds_of_old_make_the_cases_they_made() {
        let hash = |seeds: std::ops::Range<u64>| {
            seeds.fold(0xcbf2_9ce4_8422_2325_u64, |h, seed| {
                let text = serde_json::to_string(&random_case(seed, "p")).unwrap();
                text.bytes().fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
            })
        };
        assert_eq!(hash(0..500), 10926067057167695726);
    }

    #[test]
    fn shrinking_keeps_only_what_fails() {
        let case = random_case(3, "p");
        let lamp = (9, 9, 9, "redstone_lamp".to_string());
        let mut big = case.clone();
        big.setup.insert(5, lamp.clone());
        let small = shrink(&big, |c| c.setup.contains(&lamp));
        assert_eq!(small.setup, vec![lamp]);
        assert!(small.steps.is_empty());
    }
}
