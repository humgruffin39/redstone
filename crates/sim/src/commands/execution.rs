//! `net.minecraft.commands.execution`: the queue a command and what it starts run through.

use super::reader::{CommandError, ErrorKind};
use super::source::Source;
use super::tree::Context;
use crate::Sim;
use std::collections::VecDeque;
use std::sync::Arc;

/// `EntryAction`.
enum Action {
    /// `BuildContexts.TopLevel`.
    Build { stages: Arc<Vec<Context>>, source: Source },
    /// `ExecuteCommand` for each source in turn, as `ContinuationTask` spreads them.
    Execute { stages: Arc<Vec<Context>>, sources: Arc<Vec<Source>>, next: usize, forked: bool },
}

/// `ExecutionContext`.
pub(crate) struct Execution {
    quota: i32,
    fork_limit: usize,
    queue: VecDeque<Action>,
    added: Vec<Action>,
    /// What went wrong, in order; an error in a forked command is not told, as in the game.
    pub(crate) errors: Vec<CommandError>,
}

impl Execution {
    /// `Commands.executeCommandInContext` with the limits of the game rules.
    pub(crate) fn new(sim: &Sim) -> Execution {
        let rule = |name: &str| sim.p.data.settings.game_rule(name).and_then(|v| v.parse::<i32>().ok()).unwrap_or(65536);
        Execution {
            quota: rule("max_command_sequence_length").max(1),
            fork_limit: rule("max_command_forks").max(0) as usize,
            queue: VecDeque::new(),
            added: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// `queueInitialCommandExecution` and `runCommandQueue`.
    pub(crate) fn run(&mut self, sim: &mut Sim, stages: Vec<Context>, source: Source) {
        self.queue.push_back(Action::Build { stages: Arc::new(stages), source });
        while self.quota > 0 {
            let Some(action) = self.queue.pop_front() else { return };
            match action {
                Action::Build { stages, source } => self.build(sim, stages, source),
                Action::Execute { stages, sources, next, forked } => {
                    self.execute(sim, &stages, &sources[next], forked);
                    if next + 1 < sources.len() {
                        self.added.push(Action::Execute { stages, sources, next: next + 1, forked });
                    }
                }
            }
            // `pushNewCommands`: what was added runs before the rest, in the order it was added.
            for entry in self.added.drain(..).rev() {
                self.queue.push_front(entry);
            }
        }
    }

    /// `handleError`: a forked command keeps its failures to itself, but never what the
    /// simulator cannot do.
    fn fail(&mut self, error: CommandError, forked: bool) {
        if !forked || error.kind == ErrorKind::Unsupported {
            self.errors.push(error);
        }
    }

    /// `BuildContexts.execute`: every stage but the last turns the sources into others.
    fn build(&mut self, sim: &mut Sim, stages: Arc<Vec<Context>>, source: Source) {
        let mut forked = false;
        let mut sources = vec![source];
        for stage in &stages[..stages.len() - 1] {
            forked |= stage.forks;
            let Some(modify) = stage.modify.clone() else { continue };
            self.quota -= 1;
            let mut next = Vec::new();
            for source in sources {
                match modify(sim, &stage.with_source(source)) {
                    Ok(new) => {
                        if next.len() + new.len() >= self.fork_limit {
                            let limit = self.fork_limit;
                            self.fail(CommandError::failed(format!("command.forkLimit: {limit}")), forked);
                            return;
                        }
                        next.extend(new);
                    }
                    Err(e) => {
                        self.fail(e, forked);
                        if !forked {
                            return;
                        }
                    }
                }
            }
            sources = next;
        }
        if !sources.is_empty() {
            self.added.push(Action::Execute { stages, sources: Arc::new(sources), next: 0, forked });
        }
    }

    /// `ExecuteCommand.execute` with `ContextChain.runExecutable`: the callback hears the result
    /// or the failure.
    fn execute(&mut self, sim: &mut Sim, stages: &[Context], source: &Source, forked: bool) {
        self.quota -= 1;
        let Some((stage, run)) = stages.last().and_then(|s| Some((s, s.run.clone()?))) else { return };
        let result = run(sim, &stage.with_source(source.clone()));
        let told = result.as_ref().map_or((false, 0), |&n| (true, n));
        for callback in &source.callbacks {
            sim.command_callback(callback, told.0, told.1);
        }
        if let Err(e) = result {
            self.fail(e, forked);
        }
    }
}
