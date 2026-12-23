//! The commands a command block or a command block minecart runs: `Commands`, Brigadier's tree
//! and the game's execution queue. A command the simulator cannot run fails and is noted.

mod args;
mod blocks;
pub(crate) mod bossbar;
mod callback;
mod clone;
mod compute;
mod data;
mod display;
mod entities;
mod execute;
mod execution;
mod functions;
mod inventory;
mod items;
mod living;
mod loot;
mod movement;
mod path;
mod place;
mod players;
mod range;
mod reader;
mod scoreboard;
mod selector;
mod slots;
mod snbt;
mod source;
mod team;
mod text;
mod tree;
mod views;
mod world;

pub(crate) use callback::Callback;
pub(crate) use functions::Functions;
pub use items::ItemTest;
pub(crate) use data::merge_into;
pub use reader::{CommandError, ErrorKind};
pub(crate) use scoreboard::Scoreboard;
pub(crate) use source::Source;

use crate::Sim;
use rdk_core::Pos;
use std::sync::OnceLock;

fn commands() -> &'static tree::Tree {
    static TREE: OnceLock<tree::Tree> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut t = tree::Tree::new();
        blocks::register(&mut t);
        clone::register(&mut t);
        compute::register(&mut t);
        data::register(&mut t);
        entities::register(&mut t);
        execute::register(&mut t);
        functions::register(&mut t);
        inventory::register(&mut t);
        living::register(&mut t);
        loot::register(&mut t);
        movement::register(&mut t);
        scoreboard::register(&mut t);
        views::register(&mut t);
        world::register(&mut t);
        team::register(&mut t);
        players::register(&mut t);
        bossbar::register(&mut t);
        display::register(&mut t);
        place::register(&mut t);
        for name in UNSUPPORTED {
            t.command(name, 2);
            t.unsupported(0, name);
        }
        t
    })
}

/// The game's commands that a command block may run and the simulator cannot.
const UNSUPPORTED: &[&str] = &[
    "advancement", "datapack", "fetchprofile", "fillbiome", "help", "reload", "serverpack",
    "stopwatch", "test",
];

impl Sim {
    /// `Commands.performPrefixedCommand`: runs a command, notes what the simulator cannot do or
    /// read, and returns what went wrong.
    pub(crate) fn perform_prefixed_command(&mut self, command: &str, source: Source) -> Vec<CommandError> {
        let text = command.strip_prefix('/').unwrap_or(command);
        self.as_command(source.noted_at, || format!("/{text}"), |s| s.perform_stripped(command, text, source))
    }

    fn perform_stripped(&mut self, command: &str, text: &str, source: Source) -> Vec<CommandError> {
        let at = source.noted_at;
        self.note_last_output(at, text);
        let errors = match commands().parse(self, text, &source) {
            Ok(stages) => {
                let mut run = execution::Execution::new(self);
                run.run(self, stages, source);
                run.errors
            }
            Err(e) => vec![e],
        };
        self.note_errors(at, command, &errors);
        errors
    }

    /// Notes a command that may ask what a command block last said, which holds the time of day.
    fn note_last_output(&mut self, at: Pos, text: &str) {
        if text.contains("LastOutput") {
            self.note(at, "the simulator does not keep the `LastOutput` of command blocks");
        }
    }

    /// Notes what the simulator cannot do or read of a command.
    fn note_errors(&mut self, at: Pos, command: &str, errors: &[CommandError]) {
        for e in errors {
            let place = e.cursor.map_or(String::new(), |c| format!(" at character {c}"));
            match e.kind {
                ErrorKind::Syntax => self.note(at, format!("`{command}` does not parse{place}: {}", e.message)),
                ErrorKind::Unsupported => self.note(at, format!("`{command}` was not run: {}", e.message)),
                ErrorKind::Failed => {}
            }
        }
    }

    /// Runs a command as a command block at `pos` would, without its success count.
    pub fn run_command(&mut self, pos: Pos, command: &str) -> Vec<CommandError> {
        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.perform_prefixed_command(command, Source::new(self.dimension(), centre, 2, pos))
    }
}
