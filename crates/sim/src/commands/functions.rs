//! `/function`, `/return`, `/schedule`, `execute if function` and the functions they run:
//! `CommandFunction`, `MacroFunction` and `ServerFunctionManager`.

use super::args::{ArgType, Value};
use super::callback::Callback;
use super::data::{Accessor, PROVIDERS, path_arg, single_tag};
use super::execution::{Action, Execution, Frame, Modifiers, tell};
use super::reader::{CommandError, Parsed};
use super::source::Source;
use super::tree::{Context, Tree};
use crate::Sim;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, to_snbt};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A parsed command, as `BuildContexts.Unbound` holds it.
pub(super) type Line = Arc<Vec<Context>>;

/// The commands and modifiers that act on the queue: `CustomCommandExecutor` and
/// `CustomModifierExecutor`.
#[derive(Clone, Copy)]
pub(crate) enum Special {
    Function(Arguments),
    ReturnValue,
    ReturnFail,
    ReturnRun,
    /// Whether the functions are to return something other than 0.
    IfFunction(bool),
}

/// Where `/function` takes a macro's arguments from.
#[derive(Clone, Copy)]
pub(crate) enum Arguments {
    None,
    Compound,
    Data,
    Path,
}

/// One line of a function, or a macro's line still to be filled in.
enum Entry {
    Plain(Line),
    /// `StringTemplate`: the text around the parameters, by their index.
    Macro { segments: Vec<String>, parameters: Vec<usize> },
}

/// `CommandFunction`.
enum Function {
    Plain(Arc<Vec<Line>>),
    Macro { parameters: Vec<String>, entries: Vec<Entry> },
}

/// `ServerFunctionManager`, and the `TimerQueue` of `/schedule`.
#[derive(Clone, Default)]
pub(crate) struct Functions {
    by_id: HashMap<String, Arc<Function>>,
    tags: HashMap<String, Vec<String>>,
    /// `postReload`: `#minecraft:load` runs in the next tick.
    loaded: bool,
    /// The time, and the function or the tag, in the order they were scheduled.
    events: Vec<(i64, String)>,
}

pub(super) fn register(t: &mut Tree) {
    let function = t.command("function", 2);
    let name = t.argument(function, "name", ArgType::Function);
    t.special(name, Special::Function(Arguments::None));
    let arguments = t.argument(name, "arguments", ArgType::Compound);
    t.special(arguments, Special::Function(Arguments::Compound));
    let with = t.literal(name, "with");
    for (kind, argument) in PROVIDERS {
        let source = t.literal(with, kind);
        let source = t.argument(source, "source", argument());
        t.special(source, Special::Function(Arguments::Data));
        let path = t.argument(source, "path", ArgType::NbtPath);
        t.special(path, Special::Function(Arguments::Path));
    }

    let returns = t.command("return", 2);
    let value = t.argument(returns, "value", ArgType::Int { min: i32::MIN, max: i32::MAX });
    t.special(value, Special::ReturnValue);
    let fail = t.literal(returns, "fail");
    t.special(fail, Special::ReturnFail);
    let run = t.literal(returns, "run");
    t.continues(run, 0);
    t.special(run, Special::ReturnRun);

    let schedule = t.command("schedule", 2);
    let function = t.literal(schedule, "function");
    let function = t.argument(function, "function", ArgType::Function);
    let time = t.argument(function, "time", ArgType::Time { min: 0 });
    t.runs(time, |sim, c| schedule_function(sim, c, true));
    let append = t.literal(time, "append");
    t.runs(append, |sim, c| schedule_function(sim, c, false));
    let replace = t.literal(time, "replace");
    t.runs(replace, |sim, c| schedule_function(sim, c, true));
    let clear = t.literal(schedule, "clear");
    let function = t.argument(clear, "function", ArgType::Id);
    t.runs(function, |sim, c| {
        let id = c.text("function");
        match sim.functions.unschedule(id) {
            0 => Err(CommandError::failed(format!("commands.schedule.cleared.failure: {id}"))),
            n => Ok(n as i32),
        }
    });
}

/// `ScheduleCommand.schedule`.
fn schedule_function(sim: &mut Sim, c: &Context, replace: bool) -> Parsed<i32> {
    let functions = sim.functions_arg(c, "function")?;
    let time = c.int("time");
    if time == 0 {
        return Err(CommandError::failed("commands.schedule.same_tick"));
    }
    let id = c.text("function");
    if !id.starts_with('#') && matches!(*functions[0].1, Function::Macro { .. }) {
        return Err(CommandError::failed("commands.schedule.macro"));
    }
    let at = sim.game_time() as i64 + time as i64;
    if replace {
        sim.functions.unschedule(id);
    }
    // `TimerQueue.schedule`: once at each time.
    let event = (at, id.to_string());
    if !sim.functions.events.contains(&event) {
        sim.functions.events.push(event);
    }
    Ok(at.rem_euclid(i32::MAX as i64) as i32)
}

impl Functions {
    /// `TimerQueue.remove`.
    fn unschedule(&mut self, id: &str) -> usize {
        let before = self.events.len();
        self.events.retain(|(_, e)| e != id);
        before - self.events.len()
    }

    /// `ServerFunctionLibrary.getTag`: none for a tag that `TagLoader` could not build.
    fn tagged(&self, tag: &str) -> Vec<(String, Arc<Function>)> {
        let mut found = Vec::new();
        if self.build_tag(tag, &mut Vec::new(), &mut found) { found } else { Vec::new() }
    }

    /// `TagLoader.tryBuildTag`: each function once; false where one, or a tag, is missing.
    fn build_tag<'a>(&'a self, tag: &'a str, within: &mut Vec<&'a str>, found: &mut Vec<(String, Arc<Function>)>) -> bool {
        let Some(ids) = self.tags.get(tag).filter(|_| !within.contains(&tag)) else { return false };
        within.push(tag);
        for id in ids {
            if let Some(inner) = id.strip_prefix('#') {
                if !self.build_tag(inner, within, found) {
                    return false;
                }
                continue;
            }
            let Some(function) = self.by_id.get(id) else { return false };
            if !found.iter().any(|f| f.0 == *id) {
                found.push((id.clone(), function.clone()));
            }
        }
        within.pop();
        true
    }
}

impl Function {
    /// `CommandFunction.instantiate`.
    fn instantiate(&self, sim: &Sim, id: &str, arguments: Option<&Nbt>, source: &Source) -> Result<Arc<Vec<Line>>, String> {
        let (parameters, entries) = match self {
            Function::Plain(lines) => return Ok(lines.clone()),
            Function::Macro { parameters, entries } => (parameters, entries),
        };
        let Some(Nbt::Compound(given)) = arguments else {
            return Err(format!("commands.function.error.missing_arguments: {id}"));
        };
        let mut values = Vec::new();
        for name in parameters {
            let value = given.get(name).ok_or_else(|| format!("commands.function.error.missing_argument: {id} {name}"))?;
            values.push(stringify(value));
        }
        let mut lines = Vec::new();
        for entry in entries {
            lines.push(match entry {
                Entry::Plain(line) => line.clone(),
                Entry::Macro { segments, parameters } => {
                    let mut text = String::new();
                    for (k, segment) in segments.iter().enumerate() {
                        text += segment;
                        if let Some(&p) = parameters.get(k) {
                            text += &values[p];
                        }
                    }
                    let parsed = super::commands().parse(sim, &text, source);
                    Arc::new(parsed.map_err(|e| format!("commands.function.error.parse: {id} {text} {}", e.message))?)
                }
            });
        }
        Ok(Arc::new(lines))
    }
}

/// `MacroFunction.stringify`.
fn stringify(value: &Nbt) -> String {
    match value {
        Nbt::Float(n) => decimal(*n as f64),
        Nbt::Double(n) => decimal(*n),
        Nbt::Byte(n) => n.to_string(),
        Nbt::Short(n) => n.to_string(),
        Nbt::Long(n) => n.to_string(),
        Nbt::String(s) => s.clone(),
        _ => to_snbt(value),
    }
}

/// `DecimalFormat("#")` with at most 15 decimals: 0.5 is written `.5`.
fn decimal(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n < 0.0 { "-\u{221e}" } else { "\u{221e}" }.into();
    }
    let mut text = n.to_string();
    if text.split_once('.').is_some_and(|(_, decimals)| decimals.len() > 15) {
        text = format!("{n:.15}").trim_end_matches('0').trim_end_matches('.').to_string();
    }
    let (sign, digits) = text.strip_prefix('-').map_or(("", &*text), |d| ("-", d));
    format!("{sign}{}", if digits.len() > 1 { digits.trim_start_matches('0') } else { digits })
}

/// `FunctionBuilder.getArgumentIndex` and `StringTemplate.fromString`.
fn template(text: &str, names: &mut Vec<String>) -> Result<Entry, String> {
    let (mut segments, mut parameters) = (Vec::new(), Vec::new());
    let (mut start, mut from) = (0, 0);
    while let Some(at) = text[from..].find("$(").map(|k| from + k) {
        segments.push(text[start..at].to_string());
        let end = text[at..].find(')').map(|k| at + k).ok_or("Unterminated macro variable")?;
        let name = &text[at + 2..end];
        if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!("Invalid macro variable name '{name}'"));
        }
        parameters.push(names.iter().position(|n| n == name).unwrap_or_else(|| {
            names.push(name.to_string());
            names.len() - 1
        }));
        (start, from) = (end + 1, end + 1);
    }
    if start == 0 {
        return Err("No variables in macro".into());
    }
    if start != text.len() {
        segments.push(text[start..].to_string());
    }
    Ok(Entry::Macro { segments, parameters })
}

impl Sim {
    /// `CommandFunction.fromLines`: adds the function `id` (`namespace:path`) from the text of its
    /// file; the error is the game's reason not to load it. The game data holds no functions, so
    /// commands know only those added here.
    pub fn add_function(&mut self, id: &str, text: &str) -> Result<(), String> {
        let trim = |line: &str| line.trim_matches(|c: char| c <= ' ').to_string();
        let source = self.server_source();
        self.note_last_output(source.noted_at, text);
        let mut lines = text.lines().enumerate();
        let (mut entries, mut names, mut is_macro) = (Vec::new(), Vec::new(), false);
        while let Some((at, line)) = lines.next() {
            let at = at + 1;
            let mut line = trim(line);
            while line.ends_with('\\') {
                line.pop();
                line += &trim(lines.next().ok_or("Line continuation at end of file")?.1);
            }
            match line.chars().next() {
                None | Some('#') => {}
                Some('/') => return Err(format!("Unknown or invalid command '{line}' on line {at}")),
                Some('$') => {
                    is_macro = true;
                    let entry = template(&line[1..], &mut names);
                    entries.push(entry.map_err(|e| format!("Can't parse function line {at}: '{}': {e}", &line[1..]))?);
                }
                Some(_) => {
                    let parsed = super::commands().parse(self, &line, &source);
                    let stages = parsed.map_err(|e| format!("Whilst parsing command on line {at}: {}", e.message))?;
                    entries.push(Entry::Plain(Arc::new(stages)));
                }
            }
        }
        let function = if is_macro {
            Function::Macro { parameters: names, entries }
        } else {
            let line = |e| if let Entry::Plain(line) = e { Some(line) } else { None };
            Function::Plain(Arc::new(entries.into_iter().filter_map(line).collect()))
        };
        self.functions.by_id.insert(id.to_string(), Arc::new(function));
        self.functions.loaded = true;
        Ok(())
    }

    /// Adds a tag of functions and `#tags`, all named `namespace:path`; the game does not load it
    /// if one of them is missing. `minecraft:tick` runs every tick and
    /// `minecraft:load` in the next one.
    pub fn add_function_tag(&mut self, id: &str, functions: &[&str]) {
        self.functions.tags.insert(id.to_string(), functions.iter().map(|f| f.to_string()).collect());
        self.functions.loaded = true;
    }

    /// `ServerFunctionManager.getGameLoopSender`.
    fn server_source(&self) -> Source {
        let at = self.world_spawn().map_or(Pos::new(0, 0, 0), |s| s.pos);
        Source::new(self.dimension(), [at.x as f64, at.y as f64, at.z as f64], 2, at)
    }

    /// `ServerFunctionManager.tick`.
    /// The senders stand in the overworld when the server has one.
    pub(crate) fn tick_functions(&mut self) {
        let home = self.dimension();
        self.enter_level(crate::Dimension::Overworld);
        if std::mem::take(&mut self.functions.loaded) {
            self.run_tagged("minecraft:load");
        }
        self.run_tagged("minecraft:tick");
        self.enter_level(home);
    }

    fn run_tagged(&mut self, tag: &str) {
        for (id, function) in self.functions.tagged(tag) {
            self.run_function(&id, &function);
        }
    }

    /// `TimerQueue.tick`: what was scheduled for `now` runs in the order of its time, then of
    /// when it was scheduled.
    pub(crate) fn run_scheduled_functions(&mut self, now: i64) {
        loop {
            let events = self.functions.events.iter().enumerate();
            let Some((k, _)) = events.filter(|(_, e)| e.0 <= now).min_by_key(|(k, e)| (e.0, *k)) else { return };
            let (_, id) = self.functions.events.remove(k);
            match id.strip_prefix('#') {
                Some(tag) => self.run_tagged(tag),
                None => {
                    if let Some(function) = self.functions.by_id.get(&id).cloned() {
                        self.run_function(&id, &function);
                    }
                }
            }
        }
    }

    /// `ServerFunctionManager.execute`: a macro does not run without arguments.
    fn run_function(&mut self, id: &str, function: &Function) {
        let source = self.server_source();
        let at = source.noted_at;
        if let Ok(lines) = function.instantiate(self, id, None, &source) {
            let mut run = Execution::new(self);
            self.as_command(at, || format!("function {id}"), |s| run.run_function(s, lines, source));
            self.note_errors(at, &format!("function {id}"), &run.errors);
        }
    }

    /// `FunctionArgument.getFunctionCollection`; at least one function, or an error.
    fn functions_arg(&self, c: &Context, name: &str) -> Parsed<Vec<(String, Arc<Function>)>> {
        let id = c.text(name);
        let unknown = |what| Err(CommandError::unsupported(format!("the simulator does not hold the {what} `{id}`")));
        if let Some(tag) = id.strip_prefix('#') {
            return if self.functions.tags.contains_key(tag) { Ok(self.functions.tagged(tag)) } else { unknown("function tag") };
        }
        match self.functions.by_id.get(id) {
            Some(f) => Ok(vec![(id.to_string(), f.clone())]),
            None => unknown("function"),
        }
    }
}

/// `FunctionCommand.modifySenderForExecution` of a source without its callbacks.
fn function_source(source: &Source) -> Source {
    Source { level: source.level.min(2), callbacks: Vec::new(), ..source.clone() }
}

/// `CustomCommandExecutor.run`.
pub(super) fn run_special(
    run: &mut Execution,
    sim: &mut Sim,
    frame: &Frame,
    c: &Context,
    special: Special,
    modifiers: Modifiers,
) {
    match special {
        Special::Function(arguments) => {
            if let Err(e) = call_functions(run, sim, frame, c, arguments, modifiers) {
                run.fail(e, modifiers.forked);
                if !run.crashed() {
                    tell(sim, &c.source.callbacks, false, 0);
                }
            }
        }
        Special::ReturnValue | Special::ReturnFail => {
            let success = matches!(special, Special::ReturnValue);
            let value = if success { c.int("value") } else { 0 };
            tell(sim, &c.source.callbacks, success, value);
            tell(sim, &frame.returns, success, value);
            run.discard(frame);
        }
        Special::ReturnRun | Special::IfFunction(_) => {}
    }
}

/// `FunctionCustomExecutor.arguments`.
fn arguments_of(sim: &mut Sim, c: &Context, from: Arguments) -> Parsed<Option<Nbt>> {
    Ok(Some(match from {
        Arguments::None => return Ok(None),
        Arguments::Compound => match c.arg("arguments") {
            Some(Value::Nbt(tag)) => tag.clone(),
            _ => return Ok(None),
        },
        Arguments::Data => Accessor::find(sim, c, "source")?.read(sim),
        Arguments::Path => {
            let data = Accessor::find(sim, c, "source")?.read(sim);
            match single_tag(path_arg(c, "path")?, &data)? {
                tag @ Nbt::Compound(_) => tag,
                _ => return Err(CommandError::failed("commands.function.error.argument_not_compound")),
            }
        }
    }))
}

/// `FunctionCustomExecutor.runGuarded` and `queueFunctions`.
fn call_functions(
    run: &mut Execution,
    sim: &mut Sim,
    frame: &Frame,
    c: &Context,
    arguments: Arguments,
    modifiers: Modifiers,
) -> Parsed<()> {
    let functions = sim.functions_arg(c, "name")?;
    if functions.is_empty() {
        return Err(CommandError::failed(format!("commands.function.scheduled.no_functions: {}", c.text("name"))));
    }
    let arguments = arguments_of(sim, c, arguments)?;
    let source = function_source(&c.source);
    let mut callbacks = c.source.callbacks.clone();
    let mut sum = None;
    if modifiers.returns {
        callbacks.extend(frame.returns.iter().cloned());
    } else if functions.len() > 1 && !callbacks.is_empty() {
        let total = Arc::new(Mutex::new(None));
        sum = Some((total.clone(), std::mem::replace(&mut callbacks, vec![Callback::Sum(total)])));
    }
    let returns = Arc::new(callbacks);
    // The functions before one that cannot be filled in are queued all the same.
    for (id, function) in functions {
        let lines = function
            .instantiate(sim, &id, arguments.as_ref(), &source)
            .map_err(|why| CommandError::failed(format!("commands.function.instantiationFailure: {id} {why}")))?;
        let (source, returns) = (source.clone(), returns.clone());
        run.queue_next(frame, Action::Call { lines, source, returns, ends_parent: modifiers.returns });
    }
    if modifiers.returns {
        run.queue_next(frame, Action::Fallthrough);
    } else if let Some((sum, callbacks)) = sum {
        run.queue_next(frame, Action::Sum { sum, callbacks });
    }
    Ok(())
}

/// `ExecuteCommand.scheduleFunctionConditionsAndTest` for the stage `at`; `sources` are the
/// original one and those it led to.
#[allow(clippy::too_many_arguments)]
pub(super) fn test_functions(
    run: &mut Execution,
    sim: &mut Sim,
    frame: &Frame,
    stages: &Arc<Vec<Context>>,
    at: usize,
    (original, sources): (Source, Vec<Source>),
    expected: bool,
    modifiers: Modifiers,
) {
    let functions = match sim.functions_arg(&stages[at].with_source(original.clone()), "name") {
        Ok(functions) => functions,
        Err(e) => return run.fail(e, modifiers.forked),
    };
    if functions.is_empty() {
        return;
    }
    let mut ready = Vec::new();
    for (id, function) in functions {
        match function.instantiate(sim, &id, None, &original) {
            Ok(lines) => ready.push(lines),
            // The game tells of it and goes on with the functions before it.
            Err(why) => {
                let why = format!("commands.execute.function.instantiationFailure: {id} {why}");
                run.fail(CommandError::failed(why), modifiers.forked);
                break;
            }
        }
    }
    let ready = Arc::new(ready);
    let mut kept = Vec::new();
    for source in sources {
        let test = Arc::new(Mutex::new(Vec::new()));
        let returns = Arc::new(vec![Callback::Each(test.clone())]);
        run.queue_next(frame, Action::Isolated { functions: ready.clone(), source: function_source(&source), returns });
        kept.push((source, test));
    }
    let stages = stages.clone();
    run.queue_next(frame, Action::Kept { stages, at: at + 1, original, kept, expected, modifiers });
}
