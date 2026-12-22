//! The commands a command block or a command block minecart runs: `Commands`, Brigadier's tree
//! and the game's execution queue. A command the simulator cannot run fails and is noted.

mod args;
mod blocks;
mod callback;
mod execution;
mod reader;
mod source;
mod tree;

pub(crate) use callback::Callback;
pub use reader::{CommandError, ErrorKind};
pub(crate) use source::Source;

use crate::Sim;
use args::ArgType;
use rdk_core::Pos;
use std::sync::OnceLock;

fn commands() -> &'static tree::Tree {
    static TREE: OnceLock<tree::Tree> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut t = tree::Tree::new();
        blocks::register(&mut t);
        for name in UNSUPPORTED {
            let n = t.command(name, 2);
            t.runs(n, |_, _| Err(CommandError::unsupported("the simulator cannot run this command")));
            let rest = t.argument(n, "rest", ArgType::Greedy);
            t.runs(rest, |_, _| Err(CommandError::unsupported("the simulator cannot run this command")));
        }
        t
    })
}

/// The game's commands that a command block may run and the simulator cannot.
const UNSUPPORTED: &[&str] = &[
    "advancement", "attribute", "bossbar", "clear", "clone", "compute", "damage", "data", "datapack",
    "defaultgamemode", "dialog", "difficulty", "effect", "enchant", "execute", "experience", "fetchprofile",
    "fillbiome", "forceload", "function", "gamemode", "gamerule", "give", "help", "item", "kill", "list",
    "locate", "loot", "me", "msg", "particle", "place", "playsound", "random", "recipe", "reload", "return",
    "ride", "rotate", "say", "schedule", "scoreboard", "seed", "serverpack", "setworldspawn", "spawnpoint",
    "spectate", "spreadplayers", "stopsound", "stopwatch", "summon", "swing", "tag", "team", "teammsg",
    "teleport", "tell", "tellraw", "time", "title", "tm", "tp", "trigger", "version", "w", "waypoint",
    "weather", "worldborder", "xp",
];

impl Sim {
    /// `Commands.performPrefixedCommand`: runs a command, notes what the simulator cannot do or
    /// read, and returns what went wrong.
    pub(crate) fn perform_prefixed_command(&mut self, command: &str, source: Source) -> Vec<CommandError> {
        let text = command.strip_prefix('/').unwrap_or(command);
        let at = source.noted_at;
        let errors = match commands().parse(self, text, &source) {
            Ok(stages) => {
                let mut run = execution::Execution::new(self);
                run.run(self, stages, source);
                run.errors
            }
            Err(e) => vec![e],
        };
        for e in &errors {
            let place = e.cursor.map_or(String::new(), |c| format!(" at character {c}"));
            match e.kind {
                ErrorKind::Syntax => self.note(at, format!("`{command}` does not parse{place}: {}", e.message)),
                ErrorKind::Unsupported => self.note(at, format!("`{command}` was not run: {}", e.message)),
                ErrorKind::Failed => {}
            }
        }
        errors
    }

    /// Runs a command as a command block at `pos` would, without its success count.
    pub fn run_command(&mut self, pos: Pos, command: &str) -> Vec<CommandError> {
        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.perform_prefixed_command(command, Source::new(centre, 2, pos))
    }
}
