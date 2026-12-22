//! Plans many designs from files, which takes long, so ignored by default.

use rdk_bench::build::{Options, plan, replay};
use rdk_core::data::GameData;
use std::sync::{Arc, OnceLock};

fn data() -> &'static Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
}

/// Plans the designs in the folder `RDK_DESIGNS`, those of up to `RDK_MOST` blocks, `RDK_COUNT` of
/// them spread over all, and tells how each went. `RDK_ONLY` takes only paths with one of its parts,
/// split by `|`, and `RDK_STEPS` shows the plans.
#[test]
#[ignore]
fn designs_of_a_folder_are_planned() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "litematic") {
                out.push(p);
            }
        }
    }
    let number = |k: &str, or: usize| std::env::var(k).map_or(or, |n| n.parse().unwrap());
    let (most, count) = (number("RDK_MOST", 300), number("RDK_COUNT", 40));
    let mut files = Vec::new();
    walk(std::path::Path::new(&std::env::var("RDK_DESIGNS").expect("RDK_DESIGNS names a folder")), &mut files);
    if let Ok(only) = std::env::var("RDK_ONLY") {
        let only: Vec<String> = only.to_lowercase().split('|').map(str::to_string).collect();
        files.retain(|f| only.iter().any(|n| f.to_string_lossy().to_lowercase().contains(n)));
    }
    files.sort();
    let step = (files.len() / (count * 6)).max(1);
    let (mut tried, mut clean, mut same, mut wrong) = (0, 0, 0, 0);
    for f in files.iter().step_by(step) {
        if tried == count {
            break;
        }
        let Ok(mut s) = rdk_schematic::read(f) else { continue };
        if rdk_schematic::upgrade(&mut s).is_err() {
            continue;
        }
        let v = s.volume;
        if !(10..=most).contains(&v.count_solid()) || v.area.volume() > 200_000 {
            continue;
        }
        let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
        let name = part(f.parent().and_then(|d| d.file_name())) + "/" + &part(f.file_name());
        eprintln!("-- {name}: {} blocks in {:?}", v.count_solid(), v.area.size());
        let start = std::time::Instant::now();
        // A design from another version may hold blocks this game does not know.
        let Ok(p) = plan(data(), &v, &Options::default()) else { continue };
        let took = start.elapsed();
        let r = replay(data(), &v, &p.steps, &Options::default()).unwrap();
        tried += 1;
        clean += usize::from(p.is_clean());
        same += usize::from(p.is_clean() && r.is_same());
        wrong += usize::from(p.is_clean() && !r.is_same());
        eprintln!("== {name}: {} blocks, {took:?}, clean {}, same {}", v.count_solid(), p.is_clean(), r.is_same());
        for t in p.troubles.iter().take(number("RDK_TROUBLES", 6)) {
            eprintln!("  PLAN {} {}", t.at, t.what);
        }
        if std::env::var("RDK_STEPS").is_ok() {
            eprintln!("{}", p.text());
        }
        if !r.is_same() {
            eprintln!("{}", r.text().lines().take(12).collect::<Vec<_>>().join("\n"));
        }
    }
    eprintln!("{tried} tried, {clean} clean, {same} the same after, {wrong} called clean but not");
}
