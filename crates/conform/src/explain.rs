use crate::{Case, Mismatch, Run, compare};
use anyhow::Result;
use rdk_core::data::GameData;
use rdk_sim::Split;
use std::fmt;
use std::sync::Arc;

impl Case {
    /// Slower than plain runs, so it is meant for a case that is known to disagree.
    pub fn explain(&self, server: &mut rdk_real::Server, data: Arc<GameData>) -> Result<Explained> {
        let game = self.run_real_with(server, true)?;
        let sim = Case { start: Some(game.start), ..self.clone() }.run_sim_with(data, true)?;
        Ok(explain(&game, &sim))
    }
}

#[derive(Clone, Debug)]
pub struct Explained {
    /// Where the changes first differ.
    pub mismatch: Option<Mismatch>,
    /// Where the causes first differ, which can be earlier, or without any difference in the
    /// changes.
    pub split: Option<Split>,
    /// What the game's record lacks, which can explain a split.
    pub gaps: Vec<String>,
}

/// Compares only the changes if a run has no causes.
pub fn explain(game: &Run, sim: &Run) -> Explained {
    let mismatch = compare(&game.events, &sim.events);
    let (split, mut gaps) = match (&game.causes, &sim.causes) {
        (Some(g), Some(s)) => (rdk_sim::split(&g.history, &s.history), g.gaps.clone()),
        _ => (None, Vec::new()),
    };
    if let Some(c) = &game.causes
        && let Some(tick) = c.history.cut
    {
        gaps.push(format!("the record breaks off in tick {tick}; causes from there on are not compared"));
    }
    Explained { mismatch, split, gaps }
}

impl fmt::Display for Explained {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.mismatch {
            Some(m) => writeln!(f, "{m}")?,
            None if self.split.is_some() => writeln!(f, "the changes agree")?,
            None => writeln!(f, "the changes and their causes agree")?,
        }
        if let Some(s) = &self.split {
            write!(f, "{s}")?;
        }
        self.gaps.iter().try_for_each(|g| writeln!(f, "not in the game's record: {g}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_data;
    use serde_json::json;

    /// The other run has a slower repeater.
    #[test]
    fn a_mismatch_shows_what_led_to_it() {
        let run = |delay: u8| {
            let c: Case = serde_json::from_value(json!({
                "name": "piston", "profile": "josanism",
                "setup": [
                    [0, 0, 0, "stone"], [1, 0, 0, "stone"], [2, 0, 0, "stone"],
                    [0, 1, 0, "lever[face=floor,facing=east,powered=false]"],
                    [1, 1, 0, format!("repeater[delay={delay},facing=west,locked=false,powered=false]")],
                    [2, 1, 0, "piston[extended=false,facing=up]"]
                ],
                "steps": [{ "do": "use", "at": [0, 1, 0] }, { "do": "wait", "ticks": 12 }]
            }))
            .unwrap();
            c.run_sim_with(game_data("josanism").unwrap(), true).unwrap()
        };
        let (a, b) = (run(1), run(3));
        assert!(explain(&a, &a).mismatch.is_none() && explain(&a, &a).split.is_none());
        let found = explain(&a, &b);
        let (game, first) = found.split.as_ref().unwrap().first().unwrap();
        assert!(game && first.what == "scheduled tick of repeater" && first.tick == 2, "{first:?}");
        let text = found.to_string();
        assert!(
            text.contains("the traces part at change") && text.contains("first only in the game: tick 2"),
            "{text}"
        );
        assert!(text.contains("nearest in the simulator, from the same cause: tick 6"), "{text}");
        let plain = compare(&a.events, &b.events).unwrap().to_string();
        assert!(!plain.contains("cause"), "{plain}");
    }
}
