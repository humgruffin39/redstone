//! The command tree and its parser, as Brigadier's `CommandDispatcher` and `CommandNode`.

use super::args::{ArgType, Value};
use super::functions::Special;
use super::reader::{CommandError, Parsed, Reader};
use super::source::Source;
use crate::Sim;
use std::sync::Arc;

pub(crate) type NodeId = usize;
/// `Command.run`: the result, or why it failed.
pub(crate) type Run = Arc<dyn Fn(&mut Sim, &Context) -> Parsed<i32> + Send + Sync>;
/// `RedirectModifier`: the sources that go on in place of one.
pub(crate) type Modify = Arc<dyn Fn(&mut Sim, &Context) -> Parsed<Vec<Source>> + Send + Sync>;

/// What a literal or an argument node reads.
pub(crate) enum Reads {
    Root,
    Literal,
    Argument(ArgType),
}

pub(crate) struct Node {
    pub(crate) name: String,
    pub(crate) reads: Reads,
    /// The permission level `requires` asks for.
    level: u8,
    /// When the game leaves the node out of some worlds, whether this one has it.
    present: Option<Arc<dyn Fn(&Sim) -> bool + Send + Sync>>,
    children: Vec<NodeId>,
    run: Option<Run>,
    redirect: Option<NodeId>,
    modify: Option<Modify>,
    forks: bool,
    special: Option<Special>,
}

/// The nodes by id; the root is node 0.
pub(crate) struct Tree {
    nodes: Vec<Node>,
}

/// `CommandContext`: one stage of a parsed command, with the source it runs for.
#[derive(Clone)]
pub(crate) struct Context {
    pub(crate) source: Source,
    pub(crate) args: Vec<(String, Arc<Value>)>,
    pub(crate) run: Option<Run>,
    pub(crate) modify: Option<Modify>,
    pub(crate) forks: bool,
    pub(crate) special: Option<Special>,
    /// Whether any node was read, as `getRange().isEmpty()` tells.
    read_any: bool,
    child: Option<Box<Context>>,
}

impl Context {
    fn new(source: Source) -> Context {
        Context { source, args: Vec::new(), run: None, modify: None, forks: false, special: None, read_any: false, child: None }
    }

    /// The same stage for another source.
    pub(crate) fn with_source(&self, source: Source) -> Context {
        Context { source, ..self.clone() }
    }

    /// A word argument, or nothing if it is not there.
    pub(crate) fn text(&self, name: &str) -> &str {
        match self.arg(name) {
            Some(Value::Text(s)) => s,
            _ => "",
        }
    }

    pub(crate) fn int(&self, name: &str) -> i32 {
        match self.arg(name) {
            Some(Value::Int(n)) => *n,
            _ => 0,
        }
    }

    pub(crate) fn double(&self, name: &str) -> f64 {
        match self.arg(name) {
            Some(Value::Double(n)) => *n,
            _ => 0.0,
        }
    }

    pub(crate) fn arg(&self, name: &str) -> Option<&Value> {
        self.args.iter().find(|(n, _)| n == name).map(|(_, v)| &**v)
    }
}

/// `ParseResults`.
struct Parse {
    context: Context,
    reader: Reader,
    errors: Vec<CommandError>,
}

impl Tree {
    pub(crate) fn new() -> Tree {
        let mut tree = Tree { nodes: Vec::new() };
        tree.push(String::new(), Reads::Root);
        tree
    }

    fn push(&mut self, name: String, reads: Reads) -> NodeId {
        self.nodes.push(Node {
            name,
            reads,
            level: 0,
            present: None,
            children: Vec::new(),
            run: None,
            redirect: None,
            modify: None,
            forks: false,
            special: None,
        });
        self.nodes.len() - 1
    }

    /// `CommandNode.addChild`: a child of the same name is kept and added to.
    fn child(&mut self, parent: NodeId, name: &str, reads: Reads) -> NodeId {
        if let Some(&id) = self.nodes[parent].children.iter().find(|&&c| self.nodes[c].name == name) {
            return id;
        }
        let id = self.push(name.to_string(), reads);
        self.nodes[parent].children.push(id);
        id
    }

    pub(crate) fn literal(&mut self, parent: NodeId, name: &str) -> NodeId {
        self.child(parent, name, Reads::Literal)
    }

    pub(crate) fn argument(&mut self, parent: NodeId, name: &str, kind: ArgType) -> NodeId {
        self.child(parent, name, Reads::Argument(kind))
    }

    /// `Commands.literal(name).requires(Commands.hasPermission(level))` under the root.
    pub(crate) fn command(&mut self, name: &str, level: u8) -> NodeId {
        let id = self.literal(0, name);
        self.nodes[id].level = level;
        id
    }

    /// `requires(Commands.hasPermission(level))` of a node that is no command itself.
    pub(crate) fn requires(&mut self, node: NodeId, level: u8) {
        self.nodes[node].level = level;
    }

    /// Leaves a node out of the worlds `present` turns down.
    pub(crate) fn only_if(&mut self, node: NodeId, present: impl Fn(&Sim) -> bool + Send + Sync + 'static) {
        self.nodes[node].present = Some(Arc::new(present));
    }

    pub(crate) fn runs(
        &mut self,
        node: NodeId,
        run: impl Fn(&mut Sim, &Context) -> Parsed<i32> + Send + Sync + 'static,
    ) {
        self.nodes[node].run = Some(Arc::new(run));
    }

    /// `executes` or `fork` with what acts on the queue itself.
    pub(crate) fn special(&mut self, node: NodeId, special: Special) {
        self.nodes[node].special = Some(special);
    }

    /// `redirect` without a modifier: what follows is read as after `to`.
    pub(crate) fn continues(&mut self, node: NodeId, to: NodeId) {
        self.nodes[node].redirect = Some(to);
    }

    /// `redirect` with a modifier that gives one source.
    pub(crate) fn redirects(
        &mut self,
        node: NodeId,
        to: NodeId,
        modify: impl Fn(&mut Sim, &Context) -> Parsed<Source> + Send + Sync + 'static,
    ) {
        self.nodes[node].redirect = Some(to);
        self.nodes[node].modify = Some(Arc::new(move |sim, c| modify(sim, c).map(|s| vec![s])));
    }

    /// `fork`: any number of sources, whose failures are not told.
    pub(crate) fn forks(
        &mut self,
        node: NodeId,
        to: NodeId,
        modify: impl Fn(&mut Sim, &Context) -> Parsed<Vec<Source>> + Send + Sync + 'static,
    ) {
        let n = &mut self.nodes[node];
        (n.redirect, n.forks) = (Some(to), true);
        n.modify = Some(Arc::new(modify));
    }

    /// A branch of the game's that the simulator cannot run, whatever follows it.
    pub(crate) fn unsupported(&mut self, parent: NodeId, name: &str) {
        let n = self.literal(parent, name);
        let what = name.to_string();
        let refuse = move || Err(CommandError::unsupported(format!("the simulator cannot run `{what}`")));
        let again = refuse.clone();
        self.runs(n, move |_, _| refuse());
        let rest = self.argument(n, "rest", ArgType::Greedy);
        self.runs(rest, move |_, _| again());
    }

    /// `getRelevantNodes`: the literal that is the next word, or else every argument.
    fn relevant(&self, node: NodeId, reader: &Reader) -> Vec<NodeId> {
        let word = reader.clone().read_while(|c| c != ' ');
        let children = &self.nodes[node].children;
        let is_literal = |id: NodeId| matches!(self.nodes[id].reads, Reads::Literal);
        match children.iter().find(|&&c| is_literal(c) && self.nodes[c].name == word) {
            Some(&c) => vec![c],
            None => children.iter().copied().filter(|&c| !is_literal(c)).collect(),
        }
    }

    /// `parseNodes`.
    fn parse_nodes(&self, sim: &Sim, node: NodeId, reader: &Reader, so_far: &Context) -> Parse {
        let mut errors = Vec::new();
        let mut potentials: Vec<Parse> = Vec::new();
        for id in self.relevant(node, reader) {
            let child = &self.nodes[id];
            if so_far.source.level < child.level || child.present.as_ref().is_some_and(|here| !here(sim)) {
                continue;
            }
            let (mut context, mut reader) = (so_far.clone(), reader.clone());
            let value = match &child.reads {
                Reads::Argument(kind) => kind.parse(sim, &mut reader, &context.source).map(Some),
                _ => {
                    reader.cursor += child.name.chars().count();
                    Ok(None)
                }
            };
            let value = value.and_then(|v| match reader.peek() {
                None | Some(' ') => Ok(v),
                _ => Err(reader.error("command.expected.separator")),
            });
            match value {
                Ok(Some(v)) => context.args.push((child.name.clone(), Arc::new(v))),
                Ok(None) => {}
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            }
            context.read_any = true;
            (context.run, context.modify, context.forks) = (child.run.clone(), child.modify.clone(), child.forks);
            context.special = child.special;
            if !reader.can_read(if child.redirect.is_none() { 2 } else { 1 }) {
                potentials.push(Parse { context, reader, errors: Vec::new() });
                continue;
            }
            reader.skip();
            if let Some(to) = child.redirect {
                let inner = self.parse_nodes(sim, to, &reader, &Context::new(context.source.clone()));
                context.child = Some(Box::new(inner.context));
                return Parse { context, reader: inner.reader, errors: inner.errors };
            }
            potentials.push(self.parse_nodes(sim, id, &reader, &context));
        }
        if potentials.is_empty() {
            return Parse { context: so_far.clone(), reader: reader.clone(), errors };
        }
        // Read to the end first, then without errors; the sort is stable.
        potentials.sort_by_key(|p| (p.reader.can_read(1), !p.errors.is_empty()));
        potentials.swap_remove(0)
    }

    /// `Commands.finishParsing`: the stages of the command, the last of which runs.
    pub(crate) fn parse(&self, sim: &Sim, text: &str, source: &Source) -> Parsed<Vec<Context>> {
        let reader = Reader::new(text);
        let mut done = self.parse_nodes(sim, 0, &reader, &Context::new(source.clone()));
        if done.reader.can_read(1) {
            return Err(match done.errors.len() {
                1 => done.errors.remove(0),
                _ if !done.context.read_any => done.reader.error("command.unknown.command"),
                _ => done.reader.error("command.unknown.argument"),
            });
        }
        let mut stages = Vec::new();
        let mut next = Some(Box::new(done.context));
        while let Some(mut stage) = next {
            next = stage.child.take();
            stages.push(*stage);
        }
        let runs = |s: &Context| match s.special {
            Some(special) => !matches!(special, Special::ReturnRun | Special::IfFunction(_)),
            None => s.run.is_some(),
        };
        if !stages.last().is_some_and(runs) {
            return Err(done.reader.error("command.unknown.command"));
        }
        Ok(stages)
    }
}
