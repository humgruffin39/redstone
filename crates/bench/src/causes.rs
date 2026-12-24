use crate::{Done, Op, Setup, World};
use anyhow::{Result, bail};
use rdk_real::{CauseRecord, Ended};
use rdk_sim::Split;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Recorded {
    pub done: Vec<Done>,
    /// Relative to the origin of [`World`], with ticks counted from the start.
    pub causes: CauseRecord,
}

#[derive(Clone, Debug, Serialize)]
pub struct Parted {
    /// `None` when every change and its causes are the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
    pub game: Recorded,
    pub sim: Recorded,
}

/// Records the causes of the changes in the area of `setup`, for at most `ticks` game ticks.
pub fn record(w: &mut World, setup: &Setup, ops: &[Op], ticks: u64) -> Result<Recorded> {
    w.reset(&Setup { causes: true, ..setup.clone() })?;
    let area = [setup.area.min + setup.origin, setup.area.max + setup.origin];
    if let Some(server) = w.server_mut() {
        server.start_causes(&[area], ticks, None)?;
    }
    let done = ops.iter().map(|op| w.run(op)).collect::<Result<Vec<_>>>();
    // Taken even after an op that fails, so that the game does not go on recording.
    let causes = take(w, ticks);
    let (done, mut causes) = (done?, causes?);
    causes.history = std::mem::take(&mut causes.history).relative_to(setup.origin);
    Ok(Recorded { done, causes })
}

fn take(w: &mut World, ticks: u64) -> Result<CauseRecord> {
    if let Some(server) = w.server_mut() {
        return server.take_causes();
    }
    let Some(sim) = w.simulator_mut() else { bail!("the world has neither side") };
    let mut changes = sim.take_changes();
    let over = changes.iter().any(|c| c.tick > ticks);
    changes.retain(|c| c.tick <= ticks);
    let mut history = sim.history(&changes);
    history.cut = over.then_some(ticks + 1);
    Ok(CauseRecord { history, ended: if over { Ended::Ticks } else { Ended::Taken }, gaps: Vec::new() })
}

/// Runs `ops` on the game and then on the simulator with the same start. Gaps in the game's record
/// ([`CauseRecord::gaps`]) can look like differences.
pub fn compare_causes(game: &mut World, setup: &Setup, ops: &[Op], ticks: u64) -> Result<Parted> {
    if game.is_sim() {
        bail!("the first world must be the real game");
    }
    let real = record(game, setup, ops, ticks)?;
    let start = game.starts.last().copied();
    let mut sim = World::sim(game.data().clone(), 0, start.into_iter().collect());
    let sim = record(&mut sim, setup, ops, ticks)?;
    Ok(Parted { split: rdk_sim::split(&real.causes.history, &sim.causes.history), game: real, sim })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_data;
    use rdk_core::Pos;

    fn ops(delay: u8) -> Vec<Op> {
        let text = format!(
            r#"[{{"do":"fill","from":[0,0,0],"to":[2,0,0],"state":"stone"}},
                {{"do":"set","at":[0,1,0],"state":"lever[face=floor,facing=east]"}},
                {{"do":"set","at":[1,1,0],"state":"repeater[delay={delay},facing=west]"}},
                {{"do":"set","at":[2,1,0],"state":"redstone_lamp"}},
                {{"do":"use","at":[0,1,0]}},
                {{"do":"until","check":{{"at":[2,1,0],"is":"redstone_lamp[lit=true]"}},"max":20}}]"#
        );
        serde_json::from_str(&text).unwrap()
    }

    fn run(delay: u8, ticks: u64) -> Recorded {
        let mut w = World::sim(game_data("josanism").unwrap(), 1, Vec::new());
        let r = record(&mut w, &Setup::new((-2, -1, -2), (4, 4, 2)), &ops(delay), ticks).unwrap();
        assert!(r.done.iter().all(|d| !d.failed), "{:?}", r.done);
        r
    }

    #[test]
    fn a_lamp_is_traced_back_to_the_lever() {
        let r = run(2, 100);
        let why = r.causes.history.why_changed(Pos::new(2, 1, 0), None).unwrap();
        assert!(why[0].what.ends_with("redstone_lamp[lit=true]"), "{why:?}");
        assert!(why.iter().any(|s| s.what == "scheduled tick of repeater"), "{why:?}");
        assert_eq!(why.last().unwrap().pos, Pos::new(0, 1, 0), "{why:?}");
        assert_eq!((r.causes.ended, r.causes.history.cut), (Ended::Taken, None));
        // A slower repeater is another block state, so the two part where it is set.
        let first = rdk_sim::split(&r.causes.history, &run(3, 100).causes.history).unwrap();
        assert!(first.first().unwrap().1.what.starts_with("air -> repeater"), "{first}");
        assert_eq!(rdk_sim::split(&r.causes.history, &run(2, 100).causes.history), None);
    }

    #[test]
    fn changes_after_the_last_tick_are_left_out() {
        let r = run(2, 2);
        assert_eq!((r.causes.ended, r.causes.history.cut), (Ended::Ticks, Some(3)));
        assert!(r.causes.history.changes.iter().all(|c| c.tick <= 2));
    }
}
