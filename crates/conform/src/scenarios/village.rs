//! Villagers at work, raids and bells.

use super::NO_SPEED;
use crate::bench::{RaidSeen, Setup, World, abs, at, items, number, text};
use crate::report::Report;
use anyhow::{Result, ensure};
use rdk_core::nbt::path;
use rdk_core::{Area, Dir, Pos};
use std::collections::BTreeMap;

/// How far apart villagers stand to know nothing of each other's job sites, which they look for
/// within 48 blocks.
const APART: i32 = 64;
const CELLS: i32 = 12;
/// Early in the hours of work.
const WORK: i64 = 2500;

/// A cell with room for one villager at `x` and a composter to its east.
fn cell(w: &mut World, x: i32) -> Result<Pos> {
    w.fill(at(x - 1, 0, -1), at(x + 1, 3, 1), "glass")?;
    w.fill(at(x, 1, 0), at(x, 2, 0), "air")?;
    w.put(&[(at(x + 1, 1, 0), "composter[level=0]", "")])?;
    Ok(at(x + 1, 1, 0))
}

fn area() -> Area {
    Area::new(at(-2, 0, -2), at(APART * CELLS, 4, 2))
}

fn setup() -> Setup {
    let a = area();
    Setup { clock: WORK, ..Setup::new((a.min.x, a.min.y, a.min.z), (a.max.x, a.max.y, a.max.z)) }
}

/// Puts a farmer that has used up its one trade into the cell of `x`.
fn farmer(w: &mut World, x: i32, job: Pos) -> Result<()> {
    let site = abs(job).replace(' ', ",");
    let trade = r#"{buy:{id:"minecraft:wheat",count:20},sell:{id:"minecraft:emerald",count:1},uses:16,maxUses:16,rewardExp:1b,xp:2,priceMultiplier:0.05f,specialPrice:0,demand:0}"#;
    let tag = format!(
        r#"{{CustomName:"{x}",VillagerData:{{profession:"minecraft:farmer",level:1,type:"minecraft:plains"}},Offers:{{Recipes:[{trade}]}},Brain:{{memories:{{"minecraft:job_site":{{value:{{dimension:"minecraft:overworld",pos:[I;{site}]}}}}}}}},{NO_SPEED}}}"#
    );
    w.summon("villager", [x as f64 + 0.5, 1.0, 0.5], &tag)
}

fn cells() -> impl Iterator<Item = i32> {
    (0..CELLS).map(|c| c * APART)
}

/// Samples every `every` ticks for `ticks`, and gives for each cell the first tick at which `is`
/// holds of its villager, or `ticks`.
fn first(w: &mut World, ticks: u32, every: u32, is: impl Fn(&crate::bench::Seen) -> bool) -> Result<Vec<f64>> {
    let samples = w.sample(ticks, every, area(), true)?;
    let found = |x: i32| samples.iter().position(|s| s.iter().any(|e| e.name == x.to_string() && is(e)));
    Ok(cells().map(|x| found(x).map_or(ticks, |i| (i as u32 + 1) * every) as f64).collect())
}

/// When a farmer standing at its composter fills its trades up again.
pub fn restock(w: &mut World, r: &mut Report) -> Result<()> {
    let mut times = Vec::new();
    for _ in 0..3 {
        w.reset(&setup())?;
        for x in cells() {
            let job = cell(w, x)?;
            farmer(w, x, job)?;
        }
        times.extend(first(w, 200, 1, |e| {
            items(e.get(&["Offers", "Recipes"]))
                .first()
                .is_some_and(|t| number(path(t, &["uses"])).unwrap_or(0.0) == 0.0)
        })?);
        let mut restocks: Vec<_> =
            w.entities(area())?.iter().map(|e| (e.name.clone(), number(e.get(&["RestocksToday"])))).collect();
        restocks.sort_by(|a, b| a.0.cmp(&b.0));
        r.exact("how often each villager restocks in 200 ticks", restocks);
    }
    r.sample("ticks until the trades are filled up", times);
    Ok(())
}

/// When a villager gives up a job whose composter is gone, and takes it up again once it is back.
pub fn job_site(w: &mut World, r: &mut Report) -> Result<()> {
    let (mut lost, mut found) = (Vec::new(), Vec::new());
    let profession = |e: &crate::bench::Seen| text(e.get(&["VillagerData", "profession"])).unwrap_or("").to_string();
    // Enough draws to tell a shift of a few ticks from chance.
    for _ in 0..8 {
        w.reset(&setup())?;
        let mut jobs = Vec::new();
        for x in cells() {
            let job = cell(w, x)?;
            farmer(w, x, job)?;
            jobs.push(job);
        }
        w.tick(40)?;
        for &j in &jobs {
            w.set(j, "glass")?;
        }
        lost.extend(first(w, 100, 1, |e| profession(e) == "minecraft:none")?);
        for &j in &jobs {
            w.set(j, "composter[level=0]")?;
        }
        found.extend(first(w, 200, 1, |e| profession(e) == "minecraft:farmer")?);
    }
    r.sample("ticks to give up a job whose site is gone", lost);
    r.sample("ticks to take it up again", found);
    Ok(())
}

/// A raid on a village of one villager: when each wave comes, how many, and when it is won.
pub fn raid(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: WORK, ..Setup::new((-48, 0, -48), (48, 12, 48)) };
    w.reset(&setup)?;
    w.fill(at(-48, 0, -48), at(48, 0, 48), "stone")?;
    let job = cell(w, 0)?;
    w.summon("villager", [0.5, 1.0, 0.5], &format!("{{{NO_SPEED}}}"))?;
    // Only a place some villager has claimed makes a village.
    let mut claimed = false;
    for _ in 0..20 {
        w.tick(100)?;
        let near = w.entities(Area::point(at(0, 1, 0)))?;
        claimed = near.iter().any(|e| text(e.get(&["VillagerData", "profession"])) == Some("minecraft:farmer"));
        if claimed {
            break;
        }
    }
    ensure!(claimed, "the villager never took the composter");
    w.start_raid(job, 1)?;
    r.exact("the raid at first", w.raid(job)?);
    // From one wave's death to the next wave, then to victory. `Raid.RaiderType` sets how many
    // pillagers and vindicators a wave has, and on easy chance adds up to one of each.
    let set = [[4, 0], [3, 2], [3, 0]];
    const RAIDERS: [&str; 5] = ["pillager", "vindicator", "evoker", "witch", "ravager"];
    let far = Area::new(setup.area.min - at(80, 170, 80), setup.area.max + at(80, 60, 80));
    for (k, set) in set.into_iter().enumerate() {
        let wave = k as i64 + 1;
        let (ticks, seen) = until(w, job, 290, |s| s.wave == wave)?;
        r.exact(format!("ticks to wave {wave}"), ticks);
        let mut kinds = BTreeMap::from([("pillager".to_string(), 0), ("vindicator".to_string(), 0)]);
        for e in w.entities(far)?.into_iter().filter(|e| RAIDERS.contains(&e.id.as_str())) {
            *kinds.entry(e.id).or_insert(0) += 1;
        }
        let all_seen = seen.is_some_and(|s| s.alive == kinds.values().sum::<i64>());
        for (kind, set) in ["pillager", "vindicator"].into_iter().zip(set) {
            let n = kinds.get_mut(kind).expect("a kind put in above");
            *n -= i64::from(*n == set + 1);
        }
        r.exact(format!("wave {wave} less what chance adds, and whether all are seen"), (kinds, all_seen));
        w.command("kill @e[type=#minecraft:raiders]")?;
        r.exact(format!("raiders left of wave {wave}"), w.raid(job)?.map(|s| s.alive));
    }
    let (ticks, seen) = until(w, job, 0, |s| s.victory)?;
    r.exact("ticks to victory after the last raider", (ticks, seen.is_some()));
    Ok(())
}

/// Runs `sure` ticks at once and then one at a time, until `is` holds of the raid at `p`.
fn until(w: &mut World, p: Pos, sure: u32, is: impl Fn(RaidSeen) -> bool) -> Result<(u32, Option<RaidSeen>)> {
    w.tick(sure)?;
    for t in sure..sure + 100 {
        if let Some(s) = w.raid(p)?.filter(|s| is(*s)) {
            return Ok((t, Some(s)));
        }
        w.tick(1)?;
    }
    Ok((sure + 100, None))
}

/// A bell makes the raiders about it glow, near and far, a while after it is rung.
pub fn bell(w: &mut World, r: &mut Report) -> Result<()> {
    const PLACES: [f64; 6] = [3.5, 20.5, 31.5, 40.5, 47.5, 50.5];
    // Without a raider within 32 blocks the bell does not answer at all.
    for (name, from) in [("with raiders near", 0), ("with raiders far off only", 3)] {
        let setup = Setup::new((-2, 0, -2), (56, 6, 2));
        w.reset(&setup)?;
        w.put(&[(at(0, 0, 0), "stone", ""), (at(0, 1, 0), "bell[attachment=floor,facing=north,powered=false]", "")])?;
        for x in &PLACES[from..] {
            let tag = format!(r#"{{CustomName:"{x}",NoAI:1b,NoGravity:1b}}"#);
            w.summon("pillager", [*x, 1.0, 0.5], &tag)?;
        }
        w.tick(5)?;
        w.use_block(at(0, 1, 0), Dir::North)?;
        let samples = w.sample(140, 1, setup.area, true)?;
        for x in &PLACES[from..] {
            let glows = |s: &Vec<crate::bench::Seen>| {
                let effects =
                    s.iter().find(|e| e.name == x.to_string()).map(|e| items(e.get(&["active_effects"])).to_vec());
                effects.unwrap_or_default().iter().any(|f| text(path(f, &["id"])) == Some("minecraft:glowing"))
            };
            let on: Vec<usize> = samples.iter().enumerate().filter(|(_, s)| glows(s)).map(|(t, _)| t + 1).collect();
            r.exact(format!("{name}: a pillager {x} away glows from and to"), (on.first(), on.last()));
        }
    }
    Ok(())
}
