//! `net.minecraft.commands.execution`: the queue a command and what it starts run through.

use super::functions::{self, Line, Special};
use super::reader::{CommandError, ErrorKind};
use super::source::Source;
use super::tree::Context;
use super::Callback;
use crate::Sim;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// `ChainModifiers`.
#[derive(Clone, Copy, Default)]
pub(super) struct Modifiers {
    pub(super) forked: bool,
    /// `isReturn`: what runs gives its result to the frame and ends it.
    pub(super) returns: bool,
}

/// `Frame`: one function's run, or the command it all started with at depth 0.
#[derive(Clone)]
pub(super) struct Frame {
    depth: usize,
    /// `returnValueConsumer`.
    pub(super) returns: Arc<Vec<Callback>>,
    /// The depth from which `discard` drops what is queued.
    discards: usize,
}

/// `EntryAction`.
pub(super) enum Action {
    /// `BuildContexts` from the stage `at` on, for sources that `original` led to.
    Build { stages: Arc<Vec<Context>>, at: usize, original: Source, sources: Vec<Source>, modifiers: Modifiers },
    /// `ExecuteCommand` for each source in turn, as `ContinuationTask` spreads them.
    Execute { stages: Arc<Vec<Context>>, sources: Arc<Vec<Source>>, next: usize, forked: bool },
    /// `CallFunction`: `ends_parent` is `returnParentFrame`.
    Call { lines: Arc<Vec<Line>>, source: Source, returns: Arc<Vec<Callback>>, ends_parent: bool },
    /// A function's lines in turn, as `ContinuationTask` spreads them.
    Lines { lines: Arc<Vec<Line>>, source: Source, next: usize },
    /// `FallthroughTask`.
    Fallthrough,
    /// `IsolatedCall` of `ExecuteCommand.scheduleFunctionConditionsAndTest`.
    Isolated { functions: Arc<Vec<Arc<Vec<Line>>>>, source: Source, returns: Arc<Vec<Callback>> },
    /// `BuildContexts.Continuation` for the sources in `kept`, each once for every result that
    /// passes the test.
    Kept { stages: Arc<Vec<Context>>, at: usize, original: Source, kept: Vec<(Source, Results)>, expected: bool, modifiers: Modifiers },
    /// The last task of `FunctionCommand.queueFunctionsNoReturn`: tells the sum if anything returned.
    Sum { sum: Total, callbacks: Vec<Callback> },
}

/// The sum of what functions returned, once any has.
pub(crate) type Total = Arc<Mutex<Option<i32>>>;

/// Everything functions returned, in order.
pub(crate) type Results = Arc<Mutex<Vec<i32>>>;

/// What `Commands.performCommand` says of an exception that is no command's error.
pub(super) const CRASH: &str = "command.failed";

struct Entry {
    frame: Frame,
    action: Action,
}

/// `ExecutionContext`.
pub(crate) struct Execution {
    quota: i32,
    fork_limit: usize,
    queue: VecDeque<Entry>,
    added: Vec<Entry>,
    /// Whether an exception other than a command's own error ended the run, which nothing hears.
    crashed: bool,
    /// What went wrong, in order; an error in a forked command is not told, as in the game.
    pub(crate) errors: Vec<CommandError>,
}

impl Execution {
    /// `Commands.executeCommandInContext` with the limits of the game rules.
    pub(crate) fn new(sim: &Sim) -> Execution {
        let rule = |name: &str| sim.game_rule(name).and_then(|v| v.parse::<i32>().ok()).unwrap_or(65536);
        Execution {
            quota: rule("max_command_sequence_length").max(1),
            fork_limit: rule("max_command_forks").max(0) as usize,
            queue: VecDeque::new(),
            added: Vec::new(),
            crashed: false,
            errors: Vec::new(),
        }
    }

    /// `queueInitialCommandExecution` and `runCommandQueue`.
    pub(crate) fn run(&mut self, sim: &mut Sim, stages: Vec<Context>, source: Source) {
        self.start(sim, top_level(Arc::new(stages), source));
    }

    /// `queueInitialFunctionCall` and `runCommandQueue`.
    pub(super) fn run_function(&mut self, sim: &mut Sim, lines: Arc<Vec<Line>>, source: Source) {
        let returns = Arc::new(source.callbacks.clone());
        self.start(sim, Action::Call { lines, source, returns, ends_parent: false });
    }

    /// Runs everything `action` leads to, each command in the level of its source, and comes back
    /// to the level it started in.
    fn start(&mut self, sim: &mut Sim, action: Action) {
        let home = sim.dimension();
        self.run_queue(sim, action);
        sim.enter_level(home);
    }

    /// `runCommandQueue`.
    fn run_queue(&mut self, sim: &mut Sim, action: Action) {
        self.queue.push_back(Entry { frame: Frame { depth: 0, returns: Default::default(), discards: 0 }, action });
        while self.quota > 0 {
            let Some(Entry { frame, action }) = self.queue.pop_front() else { return };
            self.act(sim, &frame, action);
            if self.crashed {
                return;
            }
            // `pushNewCommands`: what was added runs before the rest, in the order it was added.
            for entry in self.added.drain(..).rev() {
                self.queue.push_front(entry);
            }
        }
    }

    /// `ExecutionControl.queueNext`.
    pub(super) fn queue_next(&mut self, frame: &Frame, action: Action) {
        self.added.push(Entry { frame: frame.clone(), action });
    }

    /// `Frame.discard`: drops what is left of the frame, and of those it called.
    pub(super) fn discard(&mut self, frame: &Frame) {
        while self.queue.front().is_some_and(|e| e.frame.depth >= frame.discards) {
            self.queue.pop_front();
        }
    }

    fn act(&mut self, sim: &mut Sim, frame: &Frame, action: Action) {
        match action {
            Action::Build { stages, at, original, sources, modifiers } => {
                self.build(sim, frame, stages, at, original, sources, modifiers);
            }
            Action::Kept { stages, at, original, kept, expected, modifiers } => {
                let mut sources = Vec::new();
                for (source, results) in kept {
                    let passed = results.lock().unwrap().iter().filter(|&&n| (n != 0) == expected).count();
                    sources.extend(std::iter::repeat_n(source, passed));
                }
                self.build(sim, frame, stages, at, original, sources, modifiers);
            }
            Action::Execute { stages, sources, next, forked } => {
                self.execute(sim, &stages, &sources[next], forked);
                if next + 1 < sources.len() {
                    self.queue_next(frame, Action::Execute { stages, sources, next: next + 1, forked });
                }
            }
            Action::Call { lines, source, returns, ends_parent } => {
                self.quota -= 1;
                let depth = frame.depth + 1;
                let discards = if ends_parent { frame.discards } else { depth };
                let inner = Frame { depth, returns, discards };
                if !lines.is_empty() {
                    self.queue_next(&inner, Action::Lines { lines, source, next: 0 });
                }
            }
            Action::Lines { lines, source, next } => {
                self.queue_next(frame, top_level(lines[next].clone(), source.clone()));
                if next + 1 < lines.len() {
                    self.queue_next(frame, Action::Lines { lines, source, next: next + 1 });
                }
            }
            Action::Fallthrough => {
                tell(sim, &frame.returns, false, 0);
                self.discard(frame);
            }
            Action::Isolated { functions, source, returns } => {
                let depth = frame.depth + 1;
                let inner = Frame { depth, returns, discards: depth };
                for lines in functions.iter() {
                    let (lines, source, returns) = (lines.clone(), source.clone(), inner.returns.clone());
                    self.queue_next(&inner, Action::Call { lines, source, returns, ends_parent: true });
                }
                self.queue_next(&inner, Action::Fallthrough);
            }
            Action::Sum { sum, callbacks } => {
                let sum = *sum.lock().unwrap();
                if let Some(sum) = sum {
                    tell(sim, &callbacks, true, sum);
                }
            }
        }
    }

    /// `handleError`: a forked command keeps its failures to itself, but never what the
    /// simulator cannot do.
    pub(super) fn fail(&mut self, error: CommandError, forked: bool) {
        self.crashed |= error.message == CRASH;
        if !forked || self.crashed || error.kind == ErrorKind::Unsupported {
            self.errors.push(error);
        }
    }

    /// Whether the run ended, with all that was queued.
    pub(super) fn crashed(&self) -> bool {
        self.crashed
    }

    /// `BuildContexts.execute`: every stage but the last turns the sources into others.
    #[allow(clippy::too_many_arguments)]
    fn build(
        &mut self,
        sim: &mut Sim,
        frame: &Frame,
        stages: Arc<Vec<Context>>,
        at: usize,
        original: Source,
        mut sources: Vec<Source>,
        mut modifiers: Modifiers,
    ) {
        for at in at..stages.len() - 1 {
            let stage = &stages[at];
            modifiers.forked |= stage.forks;
            match stage.special {
                Some(Special::ReturnRun) => {
                    if !sources.is_empty() {
                        self.discard(frame);
                        modifiers.returns = true;
                        let stages = stages.clone();
                        self.queue_next(frame, Action::Build { stages, at: at + 1, original, sources, modifiers });
                    } else if modifiers.returns {
                        self.queue_next(frame, Action::Fallthrough);
                    }
                    return;
                }
                Some(Special::IfFunction(expected)) => {
                    let sources = (original, sources);
                    return functions::test_functions(self, sim, frame, &stages, at, sources, expected, modifiers);
                }
                _ => {}
            }
            let Some(modify) = stage.modify.clone() else { continue };
            let forked = modifiers.forked;
            self.quota -= 1;
            let mut next = Vec::new();
            for source in sources {
                sim.each_level(Sim::forget_scores_of_the_dead);
                sim.enter_level(source.dimension);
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
                        if !forked || self.crashed {
                            return;
                        }
                    }
                }
            }
            sources = next;
        }
        if sources.is_empty() {
            if modifiers.returns {
                self.queue_next(frame, Action::Fallthrough);
            }
            return;
        }
        let Some(last) = stages.last() else { return };
        if let Some(special) = last.special {
            for source in sources {
                sim.enter_level(source.dimension);
                functions::run_special(self, sim, frame, &last.with_source(source), special, modifiers);
                if self.crashed {
                    return;
                }
            }
            return;
        }
        if modifiers.returns {
            // Only the first source runs, and the frame hears its result.
            sources.truncate(1);
            sources[0].callbacks.extend(frame.returns.iter().cloned());
        }
        let forked = modifiers.forked;
        self.queue_next(frame, Action::Execute { stages, sources: Arc::new(sources), next: 0, forked });
    }

    /// `ExecuteCommand.execute` with `ContextChain.runExecutable`: the callback hears the result
    /// or the failure.
    fn execute(&mut self, sim: &mut Sim, stages: &[Context], source: &Source, forked: bool) {
        self.quota -= 1;
        let Some((stage, run)) = stages.last().and_then(|s| Some((s, s.run.clone()?))) else { return };
        sim.each_level(Sim::forget_scores_of_the_dead);
        sim.enter_level(source.dimension);
        let result = run(sim, &stage.with_source(source.clone()));
        let told = result.as_ref().map_or((false, 0), |&n| (true, n));
        if let Err(e) = result {
            self.fail(e, forked);
        }
        if !self.crashed {
            tell(sim, &source.callbacks, told.0, told.1);
        }
    }
}

/// `BuildContexts.TopLevel` and `Unbound`.
fn top_level(stages: Arc<Vec<Context>>, source: Source) -> Action {
    Action::Build { stages, at: 0, original: source.clone(), sources: vec![source], modifiers: Modifiers::default() }
}

/// `CommandResultCallback.onResult` of a chain.
pub(super) fn tell(sim: &mut Sim, callbacks: &[Callback], success: bool, result: i32) {
    for callback in callbacks {
        sim.command_callback(callback, success, result);
    }
}
