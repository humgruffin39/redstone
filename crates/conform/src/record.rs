//! Keeping what the game did in a comparison, to judge it again without the game.

use crate::chance::{Ruling, rule};
use crate::{Case, Event, Run};
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The file for what is kept of the case of this name, in a folder made if it is not there.
pub(crate) fn file_for(folder: &Path, case: &str, extension: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
    let plain = |c: char| if c.is_ascii_alphanumeric() || "-.".contains(c) { c } else { '_' };
    let name: Vec<char> = case.chars().map(plain).collect();
    // The end tells cases apart, and Windows takes no long paths.
    let name: String = name[name.len().saturating_sub(120)..].iter().collect();
    Ok(folder.join(format!("{name}.{extension}")))
}

/// A case with when it started, and every run of the game it was judged by.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub case: Case,
    pub runs: Vec<Vec<Event>>,
}

impl Record {
    /// Writes the record into a folder, named after its case, and returns the file.
    pub fn write(&self, folder: &Path) -> Result<PathBuf> {
        let path = file_for(folder, &self.case.name, "json")?;
        std::fs::write(&path, serde_json::to_vec(self)?).with_context(|| format!("writing {}", path.display()))?;
        Ok(path)
    }

    pub fn read(path: &Path) -> Result<Record> {
        let text = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))
    }

    /// Judges the simulator as it is now by the runs kept, as if the game had just made them.
    pub fn judge(&self, data: &Arc<GameData>) -> Result<Ruling> {
        let run = |events: &Vec<Event>| Run { events: events.clone(), ..Run::default() };
        let mut runs = self.runs.iter().map(run);
        let (Some(a), Some(b)) = (runs.next(), runs.next()) else { bail!("a record of fewer than two runs") };
        let sim = self.case.run_sim(data.clone())?;
        rule(&self.case, data, [&a, &b], &sim, &mut || Ok(runs.next()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Verdict;
    use crate::game_data;

    #[test]
    fn a_record_is_judged_again_from_its_file() {
        let data = game_data("josanism").unwrap();
        let case: Case = serde_json::from_value(serde_json::json!({
            "name": "some folder\\a lamp.litematic", "profile": "josanism",
            "setup": [[0, 0, 0, "redstone_lamp[lit=false]"], [1, 0, 0, "lever[face=wall,facing=east,powered=false]"]],
            "steps": [{ "do": "use", "at": [1, 0, 0] }, { "do": "wait", "ticks": 5 }],
        }))
        .unwrap();
        let events = case.run_sim(data.clone()).unwrap().events;
        let folder = std::env::temp_dir().join(format!("rdk-record-{}", std::process::id()));
        let mut record = Record { case, runs: vec![events.clone(), events] };
        let path = record.write(&folder).unwrap();
        assert_eq!(path.file_name().unwrap(), "some_folder_a_lamp.litematic.json");
        assert_eq!(Record::read(&path).unwrap().judge(&data).unwrap().verdict, Verdict::Agree);
        // What the game did otherwise, every time it ran, stands against the simulator.
        for run in &mut record.runs {
            run.pop();
        }
        record.write(&folder).unwrap();
        assert_eq!(Record::read(&path).unwrap().judge(&data).unwrap().verdict, Verdict::Disagree);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
