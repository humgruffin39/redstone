//! The tools: what an agent reads about them, and what they do.

mod act;
mod blueprint;
mod cost;
mod library;
mod look;
mod ranges;
mod real;
mod test;
mod trace;
mod world;

use crate::app::App;
use anyhow::{Result, anyhow};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
    /// Whether it leaves worlds and files as they are.
    pub reads: bool,
    pub run: fn(&mut App, Value) -> Result<String>,
}

pub const ALL: &[Tool] =
    &[world::TOOL, blueprint::TOOL, act::TOOL, look::TOOL, trace::TOOL, test::TOOL, cost::TOOL, real::TOOL];

/// The tools whose calls may take long and so take `seconds`.
pub const LONG: &[&str] = &["blueprint", "act", "test", "cost", "real"];

/// How long a call of one of [`LONG`] may take; [`App::call`](crate::app::App::call) heeds it.
fn seconds() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "stop after so long and tell what there is by then; 300 by default, 900 for `real`" })
}

pub const INSTRUCTIONS: &str = "\
RDK designs, runs and checks Minecraft Java 26.4.1 redstone machines. A world is simulated by a port of \
the game's own code, tick by tick; the real game can repeat it as the last check.

Usual way: `blueprint` find, for machines like it that work -> `world` create -> `act` (draw the machine with `build`, or `blueprint` load a file) -> `look` at the \
layers -> `act` with a button and `tick`/`until` -> `trace` when something surprises -> `test` the cases that \
must hold, with `vary` once they pass -> `cost` when it must be cheap to run -> `real` to run the same steps on the real \
game -> `blueprint` save, and `build` when a player is to build it by hand.

- Every call names its `world`. Worlds live until the server ends; `world` save, restore and fork are cheap ways to try things.
- Positions are [x,y,z] in the world, y up, x east, z south. Areas are two corners, both included. The game orders some \
updates by position, so build where the machine will stand when that matters.
- Blocks are written as in commands: `repeater[facing=west,delay=2]`; properties left out take their defaults. A \
repeater's or comparator's `facing` points at its input side.
- Time stands still but for `tick` and `until`. 20 ticks are a second, a redstone tick is 2.
- Notes tell where the simulator drew by chance or does not copy the game. A result with a `not copied` note \
needs `real` before it is trusted.
- Random ticks are off and no mobs spawn unless the world was made with them.
- Lists are cut short; the text then says which `offset` goes on.";

pub fn find(name: &str) -> Option<&'static Tool> {
    ALL.iter().find(|t| t.name == name)
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args).map_err(|e| anyhow!("the arguments do not fit: {e}"))
}

// Pieces of the schemas.

fn pos(what: &str) -> Value {
    json!({ "type": "array", "items": { "type": "integer" }, "minItems": 3, "maxItems": 3, "description": what })
}

fn area(what: &str) -> Value {
    let corner = json!({ "type": "array", "items": { "type": "integer" }, "minItems": 3, "maxItems": 3 });
    json!({ "type": "array", "items": corner, "minItems": 2, "maxItems": 2, "description": what })
}

fn axis() -> Value {
    json!({ "type": "string", "enum": ["x", "y", "z"], "description": "the way the drawing is sliced: y (default) from above, x from the east, z from the south" })
}

fn string(what: &str) -> Value {
    json!({ "type": "string", "description": what })
}

fn integer(what: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": what })
}

fn boolean(what: &str) -> Value {
    json!({ "type": "boolean", "description": what })
}

fn object(required: &[&str], properties: Value) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

fn check() -> Value {
    json!({
        "type": "object",
        "description": "What must hold: {at, is|not: block with some properties}; {in: area, is|not} the same of every block there; {at, changed: true|false}; {at, item, count, most} \
            items in a container, of every kind without `item`; {entity, in: area, count, most}; {entity: \"item\", item, in} items lying about; {entity, in, health, feet, stuck: false} only those unhurt, not sunk and not in a block: \
            with `hold`, and a summoned mannequin in place of a person, that tells whether a machine hurts, drops or traps somebody; {all|any: [checks]}. \
            `count` is the least (1), `most` the most; a block that holds no items never fits.",
        "properties": {
            "at": pos("the block"),
            "is": string("block pattern, such as redstone_lamp[lit=true]"),
            "not": string("block pattern it must not match"),
            "changed": boolean("whether it must differ from when the wait began, or be the same"),
            "item": string("item id; as in /clear it may ask for components: potion[potion_contents={potion:\"minecraft:water\"}], stone[!custom_name], #logs. Without them every kind counts, and the result tells which there were"),
            "entity": string("entity type"),
            "in": area("where"),
            "health": json!({ "type": "number", "description": "the least health of an entity; a mannequin has 20" }),
            "feet": json!({ "type": "number", "description": "the lowest y its feet may have" }),
            "stuck": boolean("whether its eyes are in a block that suffocates it"),
            "count": integer("at least"),
            "most": integer("at most"),
            "all": { "type": "array", "items": { "type": "object" } },
            "any": { "type": "array", "items": { "type": "object" } }
        },
        "additionalProperties": false
    })
}

/// What `ops` may hold; the fields each one takes are in the description of `act`.
fn ops() -> Value {
    json!({
        "type": "array",
        "description": "Done in order. The tool `act` describes them.",
        "items": {
            "type": "object",
            "properties": {
                "do": { "type": "string", "enum": [
                    "build", "set", "fill", "place", "use", "interact", "attack", "mine", "insert", "take", "summon", "remove", "player",
                    "open", "close", "command", "tick", "until", "repeat"
                ] },
                "at": pos("the block, or the lowest north-west corner of a drawing"),
                "state": string("block state"),
                "legend": { "type": "object", "additionalProperties": { "type": "string" }, "description": "character -> block state" },
                "layers": { "type": "array", "items": { "type": "array", "items": { "type": "string" } }, "description": "bottom up; each a list of rows going south" },
                "strict": boolean("send no updates"),
                "from": pos("one corner"),
                "to": pos("the other corner"),
                "only": string("replace only this block"),
                "face": { "type": "string", "enum": ["down", "up", "north", "south", "west", "east"] },
                "item": string("item id"),
                "tool": string("item id"),
                "count": integer("how many"),
                "slot": integer("from 0"),
                "entity": string("entity type"),
                "pos": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3, "description": "where its feet are" },
                "nbt": string("SNBT"),
                "in": area("where"),
                "creative": boolean("the bystander is in creative mode"),
                "cmd": string("a command"),
                "n": { "type": ["integer", "string"], "minimum": 0, "description": "game ticks, or \"$name\" of `with`" },
                "check": check(),
                "max": integer("game ticks at most"),
                "sneak": boolean("the player sneaks, so an item is used on the block and not the block itself"),
                "times": integer("how often to do the inner `ops`"),
                "with": with(),
                "ops": { "type": "array", "items": { "type": "object" }, "description": "what to repeat, each like these" }
            },
            "required": ["do"]
        }
    })
}

/// `{from, to, step}`.
fn range() -> Value {
    object(
        &["from", "to"],
        json!({ "from": { "type": "integer" }, "to": { "type": "integer" }, "step": { "type": "integer" } }),
    )
}

/// Numbers of ticks.
fn series(what: &str) -> Value {
    json!({ "anyOf": [{ "type": "array", "items": { "type": "integer", "minimum": 0 }, "minItems": 1 }, range()], "description": what })
}

fn with() -> Value {
    let range = range();
    let group = json!({ "type": "object", "additionalProperties": { "anyOf": [{ "type": "array", "minItems": 1 }, range] } });
    json!({
        "anyOf": [group, { "type": "array", "items": group, "minItems": 1 }],
        "description": "name -> its values, one for each round: a list or {from, to, step}; \"$name\" stands for it. \
            Several names go side by side; a list of such objects tries each with each: [{\"k\": {\"from\": 1, \"to\": 40}}, {\"gap\": [2, 5]}]"
    })
}

/// How a list goes on, when it does.
fn more(shown: usize, offset: usize, all: usize) -> String {
    let end = offset + shown;
    if end < all { format!("\n{} of {all} shown; go on with offset {end}", shown) } else { String::new() }
}
