//! Makes or continues the index of a library: `library FOLDER [PART]...`, limited to files whose
//! path contains one of the parts. It can be stopped at any time, since indexed files are skipped.
//!
//! Optional inputs in the folder: `index.jsonl`, one object per line with `path` and any of
//! `title`, `author`, `page_url`, `license`, `category`, `description`; and `verdicts.tsv`, lines
//! of an id, a space and the result of a comparison with the real game.

use rdk_bench::library::{INDEX, Library, Origin, entry, id_of};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

const WORKERS: usize = 8;
const EACH: Duration = Duration::from_secs(20);

fn files(root: &Path, at: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(root, &p, out);
        } else if rdk_schematic::Format::from_path(&p).is_some()
            // macOS puts such a companion beside each file.
            && !e.file_name().to_string_lossy().starts_with("._")
            && let Ok(rest) = p.strip_prefix(root)
        {
            out.push(rest.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = Path::new(args.first().expect("the library's folder"));
    let data = rdk_core::standard::data();
    let library = Library::open(folder)?;
    let paths: HashSet<String> = library.entries.iter().map(|e| e.path.clone()).collect();
    let ids = Mutex::new(library.entries.iter().map(|e| e.id.clone()).collect::<HashSet<String>>());
    let mut origins: HashMap<String, Origin> = HashMap::new();
    for line in std::fs::read_to_string(folder.join("index.jsonl")).unwrap_or_default().lines() {
        let v: Value = serde_json::from_str(line)?;
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let o = Origin {
            title: text("title"),
            author: text("author"),
            page: text("page_url"),
            license: text("license"),
            category: text("category"),
            about: text("description"),
            game: None,
        };
        origins.insert(text("path"), o);
    }
    let verdicts = std::fs::read_to_string(folder.join("verdicts.tsv")).unwrap_or_default();
    let verdicts: HashMap<&str, &str> =
        verdicts.lines().filter_map(|l| l.split_once(char::is_whitespace)).map(|(id, v)| (id, v.trim())).collect();
    let mut all = Vec::new();
    files(folder, folder, &mut all);
    all.retain(|p| !paths.contains(p) && (args.len() < 2 || args[1..].iter().any(|a| p.contains(a.as_str()))));
    // Of identical files, the first is indexed, so those with a known origin come first.
    all.sort_by_cached_key(|p| (!origins.contains_key(p), p.clone()));
    eprintln!("{} files to look at, {} known", all.len(), paths.len());
    let (next, begun) = (AtomicUsize::new(0), Instant::now());
    let (send, take) = mpsc::channel();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|s| {
        for _ in 0..WORKERS {
            let send = send.clone();
            let work = || {
                let send = send;
                while let Some(path) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(bytes) = std::fs::read(folder.join(path)) else { continue };
                    let id = id_of(&bytes);
                    if !ids.lock().expect("no panics here").insert(id.clone()) {
                        continue;
                    }
                    let mut from = origins.get(path).cloned().unwrap_or_default();
                    from.game = verdicts.get(id.as_str()).map(|v| v.to_string());
                    let start = Instant::now();
                    let e = entry(&data, folder, path, &id, from, EACH);
                    if send.send((e, start.elapsed())).is_err() {
                        break;
                    }
                }
            };
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
        }
        drop(send);
        let mut library = library;
        for (n, (e, took)) in take.into_iter().enumerate() {
            if took > EACH * 2 {
                eprintln!("{} s: {}", took.as_secs(), e.path);
            }
            library.add(e).expect("the index can be written");
            if n % 200 == 199 {
                eprintln!("{} done in {} s", n + 1, begun.elapsed().as_secs());
            }
        }
        eprintln!("{} designs in {}", library.entries.len(), folder.join(INDEX).display());
    });
    Ok(())
}
