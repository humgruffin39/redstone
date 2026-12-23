//! The `rdk` program as an MCP client meets it: real messages in, real messages out.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
    next: u64,
    /// Whether requests carry the protocol version, as they do from 2026-07-28 on.
    modern: bool,
}

impl Client {
    fn start(modern: bool) -> Client {
        // A library of the one who runs the tests has no part in them.
        Client::with_library(modern, &std::env::temp_dir().join("rdk no such library"))
    }

    fn with_library(modern: bool, folder: &std::path::Path) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rdk"))
            .args(["--profile", "josanism", "mcp"])
            .env("RDK_LIBRARY", folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (send, output) = channel();
        let out = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| send.send(l)));
        Client { input: child.stdin.take(), child, output, next: 0, modern }
    }

    fn write(&mut self, line: &str) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
    }

    fn read(&mut self) -> Value {
        let line = self.output.recv_timeout(Duration::from_secs(120)).expect("an answer");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
    }

    /// Sends a request without waiting and returns its id.
    fn send(&mut self, method: &str, mut params: Value) -> u64 {
        self.next += 1;
        if self.modern {
            params["_meta"]["io.modelcontextprotocol/protocolVersion"] = "2026-07-28".into();
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!({});
        }
        self.write(&json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params }).to_string());
        self.next
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let answer = self.read();
        assert_eq!((&answer["id"], &answer["jsonrpc"]), (&json!(id), &json!("2.0")), "{answer}");
        answer
    }

    /// Calls a tool and returns its text and whether it is an error.
    fn tool(&mut self, name: &str, arguments: Value) -> (String, bool) {
        let a = self.ask("tools/call", json!({ "name": name, "arguments": arguments }));
        let r = &a["result"];
        let text = r["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text in {a}"));
        (text.to_string(), r["isError"].as_bool().unwrap())
    }

    fn good(&mut self, name: &str, arguments: Value) -> String {
        let (text, failed) = self.tool(name, arguments);
        assert!(!failed, "{name}: {text}");
        text
    }

    fn bad(&mut self, name: &str, arguments: Value) -> String {
        let (text, failed) = self.tool(name, arguments);
        assert!(failed, "{name} should fail: {text}");
        text
    }

    /// Closes the input, after which the server must end by itself.
    fn end(mut self) {
        drop(self.input.take());
        for _ in 0..200 {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                assert!(self.output.try_recv().is_err(), "nothing more is said");
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.child.kill().ok();
        panic!("the server goes on after its input ended");
    }
}

fn has(text: &str, parts: &[&str]) {
    for p in parts {
        assert!(text.contains(p), "no `{p}` in:\n{text}");
    }
}

/// A button, a repeater of 4 ticks and a lamp in a row, with a loaded dropper beside the lamp.
fn machine() -> Value {
    json!([
        { "do": "build", "at": [0, 64, 0],
          "legend": { "S": "stone", "b": "stone_button[face=floor]", "r": "repeater[facing=west,delay=2]",
                      "w": "redstone_wire", "L": "redstone_lamp", "D": "dropper[facing=up]" },
          "layers": [["SSSSS", "SSSSS"], ["bwrwL", "....D"]] },
        { "do": "insert", "at": [4, 65, 1], "item": "stone", "count": 3 }
    ])
}

const LIT: &str = "redstone_lamp[lit=true]";

#[test]
fn a_machine_is_built_run_traced_tested_and_saved() {
    let mut c = Client::start(true);
    let d = c.ask("server/discover", json!({}));
    assert_eq!(d["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(d["result"]["resultType"], "complete");
    assert_eq!(d["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "rdk");
    assert!(d["result"]["instructions"].as_str().unwrap().contains("Usual way"));
    let l = c.ask("tools/list", json!({}));
    let tools = l["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["world", "blueprint", "act", "look", "trace", "test", "cost", "real"]);
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    // Clients cut longer ones off.
    assert!(d["result"]["instructions"].as_str().unwrap().len() <= 2048);
    for t in tools {
        let (name, long) = (&t["name"], t["description"].as_str().unwrap().len());
        assert!(long <= 2048, "{name}: {long}");
        let reads = ["look", "trace", "test", "cost"].contains(&name.as_str().unwrap());
        assert_eq!(t["annotations"]["destructiveHint"], !reads, "{name}");
    }
    assert!(l["result"]["ttlMs"].is_u64() && l["result"]["cacheScope"].is_string());

    c.good("world", json!({ "action": "create", "world": "w" }));
    has(
        &c.good("act", json!({ "world": "w", "ops": machine() })),
        &["2 done; tick 0 -> 0", "ops[0] build 0 64 0: 16 blocks"],
    );
    let seen = c.good("look", json!({ "world": "w", "layers": [[0, 64, 0], [4, 65, 1]], "at": [[4, 65, 1]] }));
    has(
        &seen,
        &["y=65 (x 0..4 right, z 0..1 down)", "repeater[delay=2] x1", "items: [0] 3 stone", "comparator reads 1"],
    );
    c.good("world", json!({ "action": "save", "world": "w", "name": "built" }));

    // The repeater takes twice its delay, so 4 ticks are enough and 3 are not.
    let case = |name: &str, within: u32, hold: u32| {
        json!({ "name": name, "do": [{ "do": "use", "at": [0, 65, 0] }],
                "expect": [{ "check": { "at": [4, 65, 0], "is": LIT }, "within": within, "hold": hold }] })
    };
    // A stone button stays down for 20 ticks and the lamp goes out 4 ticks after the wire.
    let cases = json!([case("in time", 4, 23), case("too early", 3, 0), case("too long", 4, 24)]);
    let told = c.good("test", json!({ "world": "w", "cases": cases }));
    has(
        &told,
        &[
            "1 of 3 cases pass",
            "PASS in time",
            "expect[0] at t+4",
            "FAIL too early",
            "not by t+3",
            "FAIL too long",
            "not at t+28",
        ],
    );
    has(&c.good("look", json!({ "world": "w", "at": [[0, 65, 0]] })), &["powered=false"]);

    let ran = c.good(
        "act",
        json!({ "world": "w", "ops": [
            { "do": "use", "at": [0, 65, 0] },
            { "do": "until", "check": { "at": [4, 65, 0], "is": LIT }, "max": 40 },
            { "do": "until", "check": { "at": [4, 65, 0], "is": "stone" }, "max": 5 }
        ] }),
    );
    has(
        &ran,
        &["1 of 3 FAILED; tick 0 -> 9", "after 4 ticks", "FAILED: not within 5 ticks", "redstone_lamp lit=false->true"],
    );
    let why = c.good("trace", json!({ "world": "w", "why_at": [4, 65, 0] }));
    has(&why, &["at 2 65 0: scheduled tick of repeater", "at 0 65 0: stone_button", "at 0 65 0: a player clicks"]);
    let short = c.good("trace", json!({ "world": "w", "why_at": [4, 65, 0], "depth": 2 }));
    has(&short, &["(it goes further back than is shown)", "ask with a `depth` above 2 for more"]);
    has(
        &c.good("trace", json!({ "world": "w", "block": "repeater[powered=true]" })),
        &["t4 block_tick 2 65 0: repeater powered=false->true"],
    );
    has(&c.good("look", json!({ "world": "w", "entities": [[0, 60, -3], [9, 70, 5]] })), &["1 entities", "1 stone"]);

    let folder = std::env::temp_dir().join(format!("rdk-mcp-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("notes.txt"), "").unwrap();
    let file = folder.join("new").join("deeper").join("machine.litematic");
    let missing = c.bad("blueprint", json!({ "action": "load", "world": "w", "path": file }));
    has(&missing, &["there is no file", "rdk-mcp-", "holds no blueprints"]);
    let save = json!({ "action": "save", "world": "w", "path": file, "in": [[0, 64, 0], [4, 67, 1]] });
    has(&c.good("blueprint", save.clone()), &["wrote 16 blocks, 1 block entities and 1 entities"]);
    has(&c.bad("blueprint", save), &["is there already", "overwrite"]);
    // An area with nothing in it does not take the place of a file, and what an area cuts off is told.
    let area = |x: i32| json!({ "action": "save", "world": "w", "path": file, "overwrite": true, "in": [[0, 64, 0], [x, 67, 1]] });
    let mut nothing = area(4);
    nothing["in"] = json!([[50, 64, 0], [54, 67, 1]]);
    has(&c.bad("blueprint", nothing), &["there is nothing in", "no file was written"]);
    has(&c.good("blueprint", area(3)), &["wrote 12 blocks", "\n4 blocks right beside that area are not in the file"]);
    assert!(!c.good("blueprint", area(4)).contains("beside"));
    assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing else is left there");
    let same = json!({ "action": "compare", "path": file, "world": "w", "in": [[-2, 62, -2], [7, 68, 4]] });
    has(&c.good("blueprint", same.clone()), &["16 blocks the same", "no differences"]);
    c.good(
        "act",
        json!({ "world": "w", "ops": [{ "do": "set", "at": [2, 65, 0], "state": "repeater[facing=west,delay=3]" }] }),
    );
    has(&c.good("blueprint", same), &["1 differences", "delay"]);
    let info = json!({ "action": "info", "path": file, "layers": [[0, 1, 0], [4, 1, 1]], "materials": true });
    has(
        &c.good("blueprint", info),
        &["10 stone, 2 redstone_wire", "y=1 (x 0..4 right", "repeater[delay=2] x1", "2 redstone"],
    );
    let picture = file.with_extension("png");
    let draw = json!({ "action": "draw", "world": "w", "in": [[0, 64, 0], [4, 67, 1]], "to": picture });
    has(&c.good("blueprint", draw), &["drew", "pixels"]);
    assert!(std::fs::read(&picture).unwrap().starts_with(b"\x89PNG"));
    std::fs::remove_file(picture).ok();
    c.good("world", json!({ "action": "restore", "world": "w", "name": "built" }));
    has(&c.good("look", json!({ "world": "w", "at": [[4, 65, 1]] })), &["items: [0] 3 stone"]);
    c.good("world", json!({ "action": "create", "world": "copy" }));
    let load = json!({ "action": "load", "world": "copy", "path": file, "at": [100, 70, 100], "rotate": "cw90" });
    has(
        &c.good("blueprint", load),
        &["pasted 16 blocks, 1 block entities and 1 entities into [[100,70,100],[101,73,104]]"],
    );
    let turned = c.good("look", json!({ "world": "copy", "find": "repeater", "in": [[90, 60, 90], [110, 80, 110]] }));
    has(&turned, &["1 repeater", "101 71 102 repeater[delay=2,powered=true]"]);
    let info = c.good("blueprint", json!({ "action": "info", "path": file.parent() }));
    assert_eq!(info.lines().skip(1).collect::<Vec<_>>(), ["machine.litematic"], "{info}");
    has(&c.good("blueprint", json!({ "action": "info", "path": folder })), &["holds:\nnew/"]);
    std::fs::remove_dir_all(folder).ok();
    c.end();
}

#[test]
fn what_is_repeated_is_told_once() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    has(
        &c.bad(
            "test",
            json!({ "world": "w", "cases": [{ "name": "a", "expect": [{ "check": { "at": [0, 0, 0] } }] }] }),
        ),
        &["asks nothing"],
    );
    let lit = json!([{ "name": "a", "expect": [{ "check": { "at": [4, 65, 0], "is": LIT } }] }]);
    has(&c.good("test", json!({ "world": "w", "cases": lit })), &["0 of 1 cases pass; the world has no blocks"]);
    c.good("act", json!({ "world": "w", "ops": machine() }));
    // Each press drops one of the three stones and each round takes one, so the second round finds none.
    let press = json!({ "do": "repeat", "times": 5, "ops": [
        { "do": "use", "at": [0, 65, 0] }, { "do": "tick", "n": 30 },
        { "do": "take", "at": [4, 65, 1], "count": 1 }
    ] });
    let ran = c.good("act", json!({ "world": "w", "changes": 0, "ops": [press] }));
    has(
        &ran,
        &[
            "4 of 15 FAILED; tick 0 -> 150;",
            "\nops[0.0] (5 times) use 0 65 0: stone_button",
            "\nops[0.2 in round 1] take 4 65 1: took 1 stone",
            "\nops[0.2] (4 times, first ops[0.2 in round 2]) take 4 65 1: FAILED: nothing there",
        ],
    );
    // Lit 4 ticks after each press; out 20 ticks and twice the repeater's delay later, and 4 more of its own.
    let lamp = c.good("trace", json!({ "world": "w", "block": "redstone_lamp", "by_block": true, "ticks": [1, 60] }));
    assert_eq!(lamp, "4 65 0 redstone_lamp lit: t4 true, t28 false, t34 true, t58 false");
    let bad = json!([{ "do": "repeat", "times": 2, "ops": [{ "do": "tick", "n": 1 }, { "do": "tick" }] }]);
    has(&c.bad("act", json!({ "world": "w", "ops": bad })), &["ops[0.1] (tick)", "Nothing was done"]);
    // Of several changes in a tick only the last is told.
    let ops = json!([{ "do": "set", "at": [9, 65, 0], "state": "stone" }, { "do": "set", "at": [9, 65, 0], "state": "air" },
                     { "do": "set", "at": [9, 65, 0], "state": "dirt" }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let one = c.good("trace", json!({ "world": "w", "in": [[9, 65, 0], [9, 65, 0]], "by_block": true }));
    assert_eq!(one, "9 65 0 block: t150 dirt");
    has(&c.good("trace", json!({ "world": "w", "limit": 200 })), &["`by_block` tells the same in"]);
    let named = json!({ "world": "w", "checks": { "floor": { "in": [[0, 64, 0], [4, 64, 1]], "is": "stone" } },
        "cases": [{ "name": "a", "expect": [{ "check": "floor", "hold": 3 }] }, { "name": "b", "expect": [{ "check": "flor" }] }] });
    has(&c.bad("test", named.clone()), &["case `b`", "no `flor`, but floor"]);
    let mut named = named;
    named["cases"][1]["expect"][0]["check"] = "floor".into();
    has(&c.good("test", named), &["2 of 2 cases pass"]);
    c.good("act", json!({ "world": "w", "ops": [{ "do": "set", "at": [0, 64, 5], "state": "barrel" },
        { "do": "insert", "at": [0, 64, 5], "item": "ender_pearl", "count": 200 }, { "do": "insert", "at": [0, 64, 5], "item": "dirt" }] }));
    let barrel = |nbt: bool| json!({ "world": "w", "at": [[0, 64, 5]], "nbt": nbt });
    has(&c.good("look", barrel(false)), &["items: 1 dirt, 200 ender_pearl in 14 slots"]);
    has(&c.good("look", barrel(true)), &["[13] 1 dirt"]);
    let much = json!([{ "do": "repeat", "times": 1_000_000, "ops": [{ "do": "tick", "n": 1 }] }]);
    has(&c.bad("act", json!({ "world": "w", "ops": much })), &["ops[0] (repeat)", "200000 steps"]);
    let seen = |power: bool| json!({ "world": "w", "layers": [[0, 64, 0], [4, 65, 1]], "power": power });
    c.good("act", json!({ "world": "w", "ops": [{ "do": "use", "at": [0, 65, 0] }] }));
    has(&c.good("look", seen(false)), &["not told apart: power, powered; `power` does"]);
    assert!(!c.good("look", seen(true)).contains("not told apart"));
    let wires = json!([{ "do": "set", "at": [9, 65, 3], "state": "redstone_wire" }, { "do": "set", "at": [9, 65, 4], "state": "redstone_wire" }]);
    let dots = c.good("act", json!({ "world": "w", "changes": 0, "ops": [{ "do": "fill", "from": [9, 64, 3], "to": [9, 64, 4], "state": "stone" }, wires[0], wires[1]] }));
    has(&dots, &["\nops[1,2] (2 times) set: a dot"]);
    c.end();
}

/// One file goes into two dimensions, and a machine in each runs while the world is in the other.
#[test]
fn a_file_is_loaded_into_each_dimension_of_a_world() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let file = std::env::temp_dir().join(format!("rdk-levels-{}.litematic", std::process::id()));
    c.good("blueprint", json!({ "action": "save", "world": "w", "path": file, "in": [[0, 64, 0], [4, 66, 1]] }));
    let enter = |world: &str, d: &str| json!({ "action": "enter", "world": world, "dimension": d });
    has(&c.bad("world", enter("w", "the_nether")), &["only", "overworld"]);

    let made = c.good("world", json!({ "action": "create", "world": "all", "levels": true }));
    has(&made, &["with the other two dimensions"]);
    let load = json!({ "action": "load", "world": "all", "path": file, "at": [0, 64, 0] });
    has(&c.good("blueprint", load.clone()), &["pasted 16 blocks"]);
    has(&c.good("world", enter("all", "the_nether")), &["the_nether now"]);
    has(&c.good("world", json!({ "action": "info", "world": "all" })), &["no blocks", "there are also", "overworld"]);
    has(&c.good("blueprint", load), &["pasted 16 blocks"]);
    std::fs::remove_file(file).ok();

    let lamp = json!({ "world": "all", "at": [[4, 65, 0]] });
    c.good("act", json!({ "world": "all", "ops": [{ "do": "use", "at": [0, 65, 0] }] }));
    c.good("world", enter("all", "overworld"));
    c.good("world", json!({ "action": "save", "world": "all", "name": "pressed" }));
    // The repeater in the Nether takes 4 ticks.
    has(&c.good("act", json!({ "world": "all", "ops": [{ "do": "tick", "n": 4 }] })), &["changes in", "the_nether"]);
    has(&c.good("look", lamp.clone()), &["lit=false"]);
    c.good("world", enter("all", "the_nether"));
    has(&c.good("look", lamp.clone()), &["lit=true"]);
    let why = c.good("trace", json!({ "world": "all", "why_at": [4, 65, 0] }));
    has(&why, &["at 2 65 0: scheduled tick of repeater", "at 0 65 0: stone_button"]);
    // A save goes back to the dimension it was made in, with the others as they were.
    c.good("world", json!({ "action": "restore", "world": "all", "name": "pressed" }));
    has(&c.good("world", json!({ "action": "info", "world": "all" })), &["in minecraft:overworld now"]);
    c.good("world", enter("all", "the_nether"));
    has(&c.good("look", lamp), &["lit=false"]);
    c.end();
}

#[test]
fn a_value_changes_from_round_to_round() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    // The lamp is lit from 4 to 28 ticks after a press.
    let test = |with: Value| {
        json!({ "world": "w", "cases": [{ "name": "lit", "with": with,
            "do": [{ "do": "use", "at": [0, 65, 0] }, { "do": "tick", "n": "$wait" }],
            "expect": [{ "check": { "at": [4, 65, 0], "is": LIT }, "hold": "$on" }] }] })
    };
    let told = c.good("test", test(json!({ "wait": [3, 4, 20, 28], "on": [0, 23, 7, 0] })));
    has(
        &told,
        &[
            "2 of 4 cases pass\nFAIL lit: 2 of 4\n  FAIL 2 cases within on=0|23|7|0, wait=3|4|20|28, in 2 ranges: on=0, wait=3; on=0, wait=28\n    \
                expect[0] not by t+0: 4 65 0 is redstone_lamp[lit=false]\n    of on=0, wait=3:\n    last changes",
            "\n  PASS on=23|7, wait=4|20 (2 cases)",
        ],
    );
    assert!(!told.contains("power="), "wire power is left out: {told}");
    has(
        &c.good("test", test(json!({ "wait": { "from": 4, "to": 8, "step": 2 }, "on": [1, 1, 1] }))),
        &["PASS lit: 3 of 3"],
    );
    has(&c.bad("test", test(json!({ "wait": [1, 2], "on": [1] }))), &["`wait` has 2 values", "side by side"]);
    let act = |with: Value, n: &str| {
        json!({ "world": "w", "changes": 0, "ops": [{ "do": "repeat", "with": with, "ops": [
            { "do": "tick", "n": n }, { "do": "set", "at": [9, 64, 9], "state": "repeater[delay=$d]" },
            { "do": "until", "check": { "at": [9, 64, 9], "is": "repeater[delay=3]" }, "max": 0 }] }] })
    };
    let told = c.good("act", act(json!({ "n": { "from": 4, "to": 2 }, "d": [2, 3, 3] }), "$n"));
    has(&told, &["1 of 9 FAILED; tick 0 -> 9;", "\nops[0.2 in round 1] until: FAILED"]);
    has(&c.bad("act", act(json!({ "d": [1] }), "$n")), &["ops[0.0] (tick)", "Nothing was done"]);
    has(&c.bad("act", act(json!({ "d": { "from": 1, "to": 3, "step": -1 } }), "1")), &["`d` does not get from 1 to 3"]);
    c.end();
}

#[test]
fn somebody_in_a_machine_is_watched() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let ops = json!([{ "do": "fill", "from": [0, 64, 0], "to": [4, 64, 4], "state": "stone" },
        { "do": "summon", "entity": "mannequin", "pos": [1.5, 65, 1.5] },
        { "do": "summon", "entity": "pig", "pos": [3.5, 65, 3.5], "nbt": "{NoAI:1b}" }, { "do": "tick", "n": 5 }]);
    has(&c.good("act", json!({ "world": "w", "ops": ops })), &["summon pig: with NoAI it does not fall when its floor goes"]);
    let well = |who: &str| json!({ "check": { "entity": who, "in": [[0, 60, 0], [4, 68, 4]], "health": 10, "feet": 65, "stuck": false }, "hold": 40 });
    let test = |who: &str, doing: Value| json!({ "world": "w", "changes": 0, "cases": [{ "name": "well", "do": [doing], "expect": [well(who)] }] });
    let set = |at: [i32; 3], state: &str| json!({ "do": "set", "at": at, "state": state });
    let quiet = c.good("test", test("mannequin", set([4, 65, 4], "stone")));
    has(&quiet, &["1 of 1 cases pass, 1 only HELD", "\nHELD well"]);
    has(&c.good("test", test("mannequin", set([1, 64, 1], "air"))), &["FAIL well", "held at t+0 but not at t+", "0 of 1 mannequin in ", "feet at 1.500 64.", ", health 20"]);
    // Its eyes are 1.62 above its feet.
    has(&c.good("test", test("mannequin", set([1, 66, 1], "stone"))), &["not by t+0: 0 of 1 mannequin", "feet at 1.500 65.000 1.500, health 20, eyes in a block"]);
    let hurt = json!({ "do": "command", "cmd": "damage @e[type=mannequin,limit=1] 15" });
    has(&c.good("test", test("mannequin", hurt)), &["FAIL well", ", health 5"]);
    // One without its AI hangs in the air.
    has(&c.good("test", test("pig", set([3, 64, 3], "air"))), &["\nHELD well"]);
    let mut moved = test("mannequin", set([4, 65, 4], "stone"));
    (moved["vary"], moved["vary_by"]) = (20.into(), json!(["move"]));
    has(&c.good("test", moved), &["varied: passes in all "]);
    let blocks = json!({ "world": "w", "cases": [{ "name": "a", "expect": [{ "check": { "at": [0, 64, 0], "feet": 3 } }] }] });
    has(&c.bad("test", blocks), &["are asked of an `entity`"]);
    has(&c.bad("test", test("player", set([4, 65, 4], "stone"))), &["such as a summoned mannequin"]);
    c.end();
}

#[test]
fn values_are_tried_each_with_each() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let grid = json!({ "do": "repeat", "with": [{ "x": { "from": 10, "to": 13 } }, { "z": [0, 5] }],
        "ops": [{ "do": "set", "at": ["$x", 64, "$z"], "state": "stone" }] });
    c.good("act", json!({ "world": "w", "ops": [grid] }));
    has(&c.good("look", json!({ "world": "w", "find": "stone" })), &["8 ", "13 64 5"]);
    c.good("act", json!({ "world": "w", "ops": machine() }));
    // The lamp is lit from 4 to 28 ticks after a press, and nothing presses the air.
    let test = |with: Value| {
        json!({ "world": "w", "cases": [{ "name": "lit", "with": with,
            "do": [{ "do": "use", "at": "$at" }, { "do": "tick", "n": "$wait" }, { "do": "tick", "n": "$more" }],
            "expect": [{ "check": { "at": [4, 65, 0], "is": LIT } }] }] })
    };
    let (wait, at) = (json!({ "wait": { "from": 1, "to": 60 } }), json!({ "at": [[0, 65, 0], [0, 80, 0]] }));
    let told = c.good("test", test(json!([wait, at, { "more": [0, 1] }])));
    has(
        &told,
        &[
            "48 of 240 cases pass; in 120 a step of `do` FAILED\nFAIL lit: 48 of 240\n",
            "\n    do[0] use 0 80 0 FAILED: ",
            "\n    of wait=1, at=[0,65,0], more=0:\n",
            "\n  FAIL wait=1..60, at=[0,80,0], more=0..1 (120 cases)\n",
            "\n  PASS 48 cases within wait=3..27, at=[0,65,0], more=0..1, in 2 ranges: wait=3..26, at=[0,65,0], more=1; wait=4..27, at=[0,65,0], more=0",
        ],
    );
    assert!(told.lines().count() < 25, "{told}");
    has(&c.bad("test", test(json!([wait, wait]))), &["gives `wait` values twice"]);
    has(&c.bad("test", test(json!([wait, at]))), &["$more"]);
    let many = json!({ "wait": { "from": 1, "to": 999 } });
    has(&c.bad("test", test(json!([many, at, { "more": { "from": 0, "to": 99 } }]))), &["more than 20000 cases"]);
    c.end();
}

#[test]
fn a_test_tells_which_kinds_of_an_item_it_counted() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let potion = |kind: &str| format!("potion[potion_contents={{potion:\"minecraft:{kind}\"}}]");
    let mut ops = vec![json!({ "do": "set", "at": [0, 64, 0], "state": "barrel" })];
    ops.extend((0..12).map(|i| json!({ "do": "insert", "at": [0, 64, 0], "item": potion(if i < 9 { "healing" } else { "water" }), "slot": i })));
    c.good("act", json!({ "world": "w", "ops": ops }));
    let test = |item: &str| json!({ "world": "w", "cases": [{ "name": "a", "expect": [{ "check": { "at": [0, 64, 0], "item": item, "count": 12 } }] }] });
    let both = format!("9 {}, 3 {}", potion("healing"), potion("water"));
    has(&c.good("test", test("potion")), &["1 of 1 cases pass", &format!("expect[0] counted {both}")]);
    has(&c.good("test", test(&potion("healing"))), &["0 of 1 cases pass", " holds 9 potion["]);
    has(&c.good("look", json!({ "world": "w", "at": [[0, 64, 0]] })), &[&format!("items: {both} in 12 slots")]);
    has(&c.bad("test", test("potion[potion_content=1]")), &["component.unknown", "written as in `/clear`"]);
    c.end();
}

#[test]
fn entities_and_double_chests_are_worked_like_a_player_does() {
    let mut c = Client::start(true);
    has(&c.bad("look", json!({ "world": "w", "find": "stone" })), &["started anew"]);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let area = json!([[0, 65, 0], [2, 66, 2]]);
    let ops = json!([{ "do": "fill", "from": [-2, 64, -2], "to": [6, 64, 6], "state": "stone" },
        { "do": "summon", "entity": "cow", "pos": [1.5, 65, 1.5], "nbt": "{NoAI:1b}" },
        { "do": "interact", "entity": "cow", "in": area, "item": "bucket" },
        { "do": "attack", "entity": "cow", "in": area, "item": "iron_sword" },
        { "do": "player", "pos": [1.5, 65, 5.5] },
        { "do": "set", "at": [5, 65, 0], "state": "chest[facing=north,type=left]" },
        { "do": "set", "at": [6, 65, 0], "state": "chest[facing=north,type=right]" },
        { "do": "insert", "at": [5, 65, 0], "item": "stone", "count": 1729 }]);
    let told = c.good("act", json!({ "world": "w", "changes": 0, "ops": ops }));
    has(
        &told,
        &["8 done", "interact cow: used on cow at 1.500", "attack cow: cow at 1.500 65.000 1.500: health 10 -> 4"],
    );
    let seen = c.good("look", json!({ "world": "w", "at": [[6, 65, 0]], "entities": [[0, 65, 0], [2, 66, 6]] }));
    has(
        &seen,
        &["items of both halves: 1729 stone in 28 slots", "1 entities:", "and the bystander at 1.500 65.000 5.500"],
    );
    let count = |n: u32| json!({ "world": "w", "cases": [{ "name": "a", "expect": [{ "check": { "at": [6, 65, 0], "count": n, "most": n } }] }] });
    has(&c.good("test", count(1729)), &["1 of 1 cases pass"]);
    has(&c.good("test", count(1)), &["6 65 0 holds 1729 items"]);
    c.end();
}

#[test]
fn a_case_is_tried_in_other_ways_too() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let press = json!({ "do": "use", "at": [0, 65, 0] });
    // A stone button comes up after 20 ticks; pressed again while it is down, it stays as it is. So
    // the second press must come at tick 18 or 19 for the check that waits until 2 ticks after it.
    let cases = json!([
        { "name": "lit", "do": [press], "expect": [{ "check": { "at": [4, 65, 0], "is": LIT }, "within": 4, "hold": 23 }] },
        { "name": "pressed twice", "do": [press, { "do": "tick", "n": 19 }, press],
          "expect": [{ "check": { "at": [0, 65, 0], "is": "stone_button[powered=false]" }, "within": 2, "hold": 3 }] }
    ]);
    let told = c.good("test", json!({ "world": "w", "vary": 200, "cases": cases }));
    has(
        &told,
        &[
            "2 of 2 cases pass, 1 only HELD (true before `do` too); 1 BREAK when varied",
            "varied: passes in all ",
            "varied: BREAKS in ",
            "  late: do[2] by -2; do[2] by +1; do[2] by +2; do[2] by +3; do[2] by +4 (5 of 6 tried)",
            "not by t+2: 0 65 0 is stone_button",
        ],
    );
    assert!(!told.contains("  turn") && !told.contains("  x"), "{told}");
    let told = c.good("test", json!({ "world": "w", "vary": 200, "vary_by": ["turn", "seed"], "cases": cases }));
    has(&told, &["2 of 2 cases pass, 1 only HELD (true before `do` too)\n", "varied: passes in all 39 ways"]);
    let named = json!([{ "name": "a", "do": [{ "do": "command", "cmd": "setblock 0 70 0 stone" }],
                         "expect": [{ "check": { "at": [0, 70, 0], "is": "stone" } }] }]);
    has(
        &c.good("test", json!({ "world": "w", "vary": 5, "cases": named })),
        &["1 of 1 cases pass; 0 BREAK when varied, 1 could not be varied", "names a place"],
    );

    // Two observers that look at each other never rest.
    c.good("world", json!({ "action": "create", "world": "clock" }));
    let ops = json!([{ "do": "set", "at": [0, 64, 0], "state": "observer[facing=east]" },
                     { "do": "set", "at": [1, 64, 0], "state": "observer[facing=west]" }, { "do": "tick", "n": 9 }]);
    c.good("act", json!({ "world": "clock", "ops": ops }));
    let on = |on: bool| json!({ "check": { "at": [0, 64, 0], "is": format!("observer[powered={on}]") }, "within": 8 });
    let cases = json!([{ "name": "ticks", "expect": [on(true), on(false)] }]);
    has(&c.good("test", json!({ "world": "clock", "vary": 60, "cases": cases })), &["varied: passes in all 60 ways"]);
    c.end();
}

/// What a case leaves untested is told, and what cannot test anything is refused.
#[test]
fn a_test_does_not_pass_for_nothing() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let press = json!({ "do": "use", "at": [0, 65, 0] });
    let lit = json!({ "check": { "at": [4, 65, 0], "is": LIT }, "within": 4 });
    let test = |case: Value, more: Value| {
        let mut a = json!({ "world": "w", "cases": [case] });
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        a
    };
    let none = json!({});

    let beside = json!({ "name": "a", "do": [{ "do": "use", "at": [0, 80, 0] }],
        "expect": [{ "check": { "at": [4, 65, 0], "is": "redstone_lamp[lit=false]" }, "hold": 9 }] });
    has(
        &c.good("test", test(beside, none.clone())),
        &["1 of 1 cases pass, 1 only HELD (true before `do` too); ", "in 1 a step of `do` FAILED\nHELD a\n", "air does not react to that"],
    );
    let late = json!({ "name": "a", "do": [press, { "do": "until", "check": lit["check"], "max": 3 }, { "do": "tick", "n": 9 }],
        "expect": [lit] });
    has(
        &c.good("test", test(late, none.clone())),
        &["0 of 1 cases pass", "FAIL a", "until FAILED: not within 3 ticks"],
    );

    let mut each = json!({ "name": "a", "with": { "k": { "from": 1, "to": 12 } }, "do": [press], "expect": [lit] });
    has(&c.bad("test", test(each.clone(), none.clone())), &["`with` gives values for `k`", "stands nowhere"]);
    each["do"] = json!([press, { "do": "tick", "n": "$k" }]);
    has(&c.good("test", test(each.clone(), none.clone())), &["\n  PASS k=4..12 (9 cases): expect[0] at t+0"]);
    let named = json!({ "name": "a", "with": { "v": ["true", "false"] }, "do": [press], "expect": [{ "check": "lamp", "within": 4 }] });
    let checks = json!({ "checks": { "lamp": { "at": [4, 65, 0], "is": "redstone_lamp[lit=$v]" }, "other": { "at": [0, 64, 0], "is": "air" } } });
    let told = c.good("test", test(named, checks));
    has(&told, &["2 of 2 cases pass, 1 only HELD (true before `do` too)\nno case asks for these `checks`: other\n"]);

    let case = json!({ "name": "a", "do": [press], "expect": [lit] });
    let by = |kind: &str| json!({ "vary": 50, "vary_by": [kind] });
    has(
        &c.good("test", test(case.clone(), by("late"))),
        &["0 BREAK when varied, 1 could not be varied", "none of the changes asked for"],
    );
    let few = c.good("test", test(case.clone(), json!({ "vary": 3 })));
    has(&few, &["passes in all 3 ways; only turn ", "tries each; the case has nothing to vary by late"]);
    let enough = few.split("`vary` ").nth(1).and_then(|s| s.split(' ').next()).unwrap().parse::<u32>().unwrap();
    for (vary, all) in [(enough, true), (enough / 2, false)] {
        let told = c.good("test", test(case.clone(), json!({ "vary": vary })));
        assert_eq!(!told.contains("; only "), all, "{vary}: {told}");
    }
    assert!(!c.good("test", test(case.clone(), by("turn"))).contains("only"));

    c.good("world", json!({ "action": "create", "world": "c", "chunks": { "forced": [[0, 0]] } }));
    c.good("act", json!({ "world": "c", "ops": machine() }));
    let mut loaded = test(case, json!({ "vary": 5 }));
    loaded["world"] = "c".into();
    has(&c.good("test", loaded), &["1 could not be varied", "without `chunks`"]);
    let steps = json!({ "world": "w", "do": [{ "do": "use", "at": [0, 80, 0] }], "ticks": 20 });
    has(&c.good("cost", steps), &["do[0] use 0 80 0 in `w` FAILED: air does not react"]);
    c.end();
}

/// A spawner runs only with someone near (`BaseSpawner.isNearPlayer`), and a detector tells the hour.
#[test]
fn a_varied_world_keeps_its_bystander_and_its_hour() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w", "clock": 6000 }));
    let ops = json!([{ "do": "fill", "from": [0, 64, 0], "to": [4, 64, 4], "state": "stone" },
        { "do": "player", "pos": [1.5, 65, 1.5] }, { "do": "command", "cmd": "time set 18000" },
        { "do": "set", "at": [4, 65, 4], "state": "daylight_detector[inverted=true]" }, { "do": "tick", "n": 40 },
        { "do": "set", "at": [2, 65, 3], "state": "spawner{Delay:5s,SpawnData:{entity:{id:\"minecraft:armor_stand\"}}}" }]);
    c.good("act", json!({ "world": "w", "changes": 0, "ops": ops }));
    let cases = json!([{ "name": "spawned",
            "expect": [{ "check": { "entity": "armor_stand", "in": [[-9, 60, -9], [14, 70, 14]] }, "within": 20 }] },
        { "name": "night", "do": [{ "do": "tick", "n": 41 }],
            "expect": [{ "check": { "at": [4, 65, 4], "is": "daylight_detector[power=11]" } }] }]);
    let told = c.good("test", json!({ "world": "w", "vary": 12, "vary_by": ["turn", "move"], "cases": cases }));
    has(&told, &["2 of 2 cases pass, 1 only HELD", "\nHELD night\n"]);
    assert_eq!(told.matches("varied: passes in all 12 ways").count(), 2, "{told}");
    c.end();
}

#[test]
fn a_long_answer_is_cut_at_a_line() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let ops = json!([{ "do": "fill", "from": [0, 64, 0], "to": [19, 64, 49], "state": "barrel" }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let told = c.good("look", json!({ "world": "w", "find": "barrel", "limit": 1000 }));
    assert!(!told.contains("CUT"), "{}", told.len());
    let steps: Vec<Value> = (0..2000)
        .map(|i| {
            json!({ "name": format!("a case with a long name {i}"),
        "expect": [{ "check": { "at": [0, 64, 0], "is": "barrel" } }] })
        })
        .collect();
    let told = c.good("test", json!({ "world": "w", "cases": steps }));
    assert!(told.len() < 41_000 && told.starts_with("2000 of 2000"), "{}", told.len());
    let last: Vec<&str> = told.lines().rev().take(2).collect();
    assert!(last[0].starts_with("CUT here") && last[1].starts_with("PASS a case"), "{last:?}");
    c.end();
}

/// Two observers that face each other and never rest, for `n` ticks.
fn long_work(n: u32) -> Value {
    json!({ "name": "act", "arguments": { "world": "w", "changes": 0, "ops": [
        { "do": "set", "at": [0, 64, 0], "state": "observer[facing=east]" },
        { "do": "set", "at": [1, 64, 0], "state": "observer[facing=west]" }, { "do": "tick", "n": n }] } })
}

/// Ticks nobody waits for any more do not keep the server alive.
#[test]
fn a_server_whose_client_is_gone_ends() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rdk"))
        .args(["--profile", "josanism", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut input, mut output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
    let meta = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {} });
    let create = json!({ "name": "world", "arguments": { "action": "create", "world": "w" } });
    for (id, mut params) in [create, long_work(2_000_000_000)].into_iter().enumerate() {
        params["_meta"] = meta.clone();
        writeln!(input, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params })).unwrap();
    }
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("made `w`"), "{line}");
    drop((input, output));
    let ended = (0..600).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        child.try_wait().unwrap().is_some()
    });
    child.kill().ok();
    assert!(ended);
}

/// A client that has asked all it wants may close its end and still read the answers.
#[test]
fn what_was_asked_before_the_input_ended_is_answered() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let begun = std::time::Instant::now();
    has(&c.good("act", long_work(20_000)["arguments"].clone()), &["3 done"]);
    // About eight seconds, more than a client that is gone would be waited for.
    let n = 20_000.0 * 8.0 / begun.elapsed().as_secs_f64().max(0.001);
    let asked = [c.send("tools/call", long_work(n as u32)), c.send("tools/call", long_work(1))];
    drop(c.input.take());
    for id in asked {
        let answer = c.read();
        assert_eq!((&answer["id"], &answer["result"]["isError"]), (&json!(id), &json!(false)), "{answer}");
    }
    c.end();
}

#[test]
fn a_design_is_built_by_hand() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    // The wire put last sets the observer off, and the piston throws the glass.
    let ops = json!([{ "do": "build", "at": [0, 64, 0],
        "legend": { "S": "stone", "O": "observer[facing=south]", "w": "redstone_wire", "P": "piston[facing=east]", "g": "glass" },
        "layers": [["SS", "S.", "S."], ["Pg", "O.", "w."]] }, { "do": "tick", "n": 40 }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let build = |order: &str, limit: u32| json!({ "action": "build", "world": "w", "in": [[0, 64, 0], [1, 65, 2]], "order": order, "limit": limit });
    let found = c.good("blueprint", build("find", 100));
    has(&found, &["FINE: it ends up and works as designed", " steps", "put observer[facing=south"]);
    has(&c.good("blueprint", build("find", 1)), &["1 of ", "go on with offset 1"]);
    let by_layer = c.good("blueprint", build("layers", 100));
    has(&by_layer, &["NOT as designed", "piston moves at 0 65 0", "scheduled tick of observer"]);
    c.good("blueprint", build("paste", 100));
    c.end();
}

#[test]
fn weak_points_are_told_where_they_are() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let ops = json!([{ "do": "build", "at": [0, 64, 0], "strict": true,
        "legend": { "S": "stone", "B": "barrel", "t": "redstone_wall_torch[facing=north]", "c": "comparator[facing=west]" },
        "layers": [["StS", ".S."], ["BSc", "..."]] }, { "do": "tick", "n": 10 }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let lint = |z: i32| json!({ "action": "lint", "world": "w", "in": [[0, 64, 0], [2, 65, z]] });
    let told = c.good("blueprint", lint(1));
    has(&told, &["1 weak point", "covered-reading (to check) at [2,65,0]", "the barrel at [0,65,0]", "torch at [1,64,0]", "`test`"]);
    let area = json!({ "action": "lint", "world": "w", "in": [[0, 64, 0], [0, 65, 0]] });
    has(&c.good("blueprint", area), &["nothing found", "test it all the same"]);
    c.end();
}

#[test]
fn a_design_is_tidied_into_another_file() {
    let mut c = Client::start(true);
    let dir = std::env::temp_dir().join(format!("rdk-format-{}", std::process::id()));
    let file = |name: &str| dir.join(name).to_string_lossy().into_owned();
    c.good("world", json!({ "action": "create", "world": "w" }));
    // A lever and a lamp, on stone but for a block of diamond below the dust.
    let ops = json!([{ "do": "build", "at": [0, 64, 0], "strict": true,
        "legend": { "S": "stone", "D": "diamond_block", "v": "lever[face=floor]", "w": "redstone_wire", "L": "redstone_lamp" },
        "layers": [["SDS"], ["vwL"], ["..."]] }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    c.good(
        "blueprint",
        json!({ "action": "save", "world": "w", "in": [[0, 64, 0], [2, 66, 0]], "path": file("a.litematic") }),
    );
    let was = std::fs::read(file("a.litematic")).unwrap();
    let told = c.good("blueprint", json!({ "action": "format", "path": file("a.litematic") }));
    has(
        &told,
        &[
            "a-formatted.litematic",
            "1 diamond_block became stone",
            "cut from 3 x 3 x 1 to 3 x 2 x 1",
            "it did the same",
        ],
    );
    assert_eq!(std::fs::read(file("a.litematic")).unwrap(), was);
    has(&c.good("blueprint", json!({ "action": "info", "path": file("a-formatted.litematic") })), &["3 x 2 x 1"]);
    let onto = json!({ "action": "format", "path": file("a.litematic"), "to": file("a.litematic"), "overwrite": true });
    has(&c.bad("blueprint", onto), &["never replaced"]);
    let again = json!({ "action": "format", "path": file("a-formatted.litematic"), "to": file("b.schem") });
    has(&c.good("blueprint", again), &["nothing to tidy"]);
    c.end();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_way_is_tried_by_itself_and_one_dimension_at_a_time() {
    let mut c = Client::start(true);
    let case = |world: &str, by: &str| {
        json!({ "world": world, "vary": 30, "vary_by": [by], "cases": [{ "name": "lit", "do": [{ "do": "use", "at": [0, 65, 0] }],
            "expect": [{ "check": { "at": [4, 65, 0], "is": LIT }, "within": 60 }] }] })
    };
    for (world, levels) in [("w", false), ("all", true)] {
        c.good("world", json!({ "action": "create", "world": world, "levels": levels }));
        c.good("act", json!({ "world": world, "ops": machine() }));
    }
    // The button comes up while the chunks with the lamp do not run.
    has(&c.good("test", case("w", "unload")), &["1 of 1 cases pass; 1 BREAK", "    away, with or without Moonrise: after tick 2 for 40 but for chunk +2 +0"]);
    let mut few = case("w", "unload");
    has(&c.good("test", few.clone()), &["; left after tick 0..3 of 4, for 40 ticks (`unload` sets both)"]);
    // Held on to, the case lasts past the lamp.
    few["cases"][0]["expect"][0]["hold"] = 20.into();
    has(&c.good("test", few.clone()), &["; left only after tick 0..1, 8, 16 of 24, for 40 ticks"]);
    (few["vary"], few["unload"]) = (2000.into(), json!({ "at": { "from": 0, "to": 20 }, "ticks": [5, 20] }));
    has(&c.good("test", few.clone()), &["; left only after tick 0..20 of 24, for 5, 20 ticks (", " of 546 ways"]);
    few["vary"] = 100.into();
    has(&c.good("test", few.clone()), &["; only unload ", " of 546 were tried"]);
    few["unload"]["at"] = json!([5, 9999]);
    has(&c.good("test", few.clone()), &["could not be varied", "cannot be left after tick 9999"]);
    few["vary_by"] = json!(["seed"]);
    has(&c.bad("test", few), &["`vary_by`"]);
    has(&c.good("test", case("w", "seed")), &["1 of 1 cases pass\n", "varied: passes in all "]);
    has(&c.good("test", case("all", "unload")), &["1 could not be varied", "without `levels`"]);
    for action in ["causes", "time"] {
        has(&c.bad("real", json!({ "action": action, "world": "all" })), &["without `levels`"]);
    }
    c.end();
}

#[test]
fn work_is_counted_and_compared() {
    let mut c = Client::start(true);
    let hopper = |n: i32| json!([{ "do": "fill", "from": [0, 64, 0], "to": [n - 1, 64, 0], "state": "hopper" }]);
    for (world, n) in [("one", 1), ("three", 3)] {
        c.good("world", json!({ "action": "create", "world": world }));
        c.good("act", json!({ "world": world, "ops": hopper(n) }));
    }
    let told = c.good("cost", json!({ "world": "three", "ticks": 80 }));
    // Every tick of a hopper is one of a block entity, and an empty one looks for items above it.
    has(
        &told,
        &[
            "3 blocks in 3 x 1 x 1; 80 ticks counted: working in 0, waiting in 80, full in 0",
            "\nnot seen working or full:",
            "\nblock_entity_tick 3.0 (working -, waiting 3.0, full -; most 3 at +0)",
            "hopper 100% in 3 places",
        ],
    );
    let beside = c.good("cost", json!({ "world": "one", "with": "three", "ticks": 80 }));
    has(&beside, &["the first is LIGHTER", "1 / 3 blocks", "\nblock_entity_tick 1.0 / 3.0, most 1 / 3: hopper 1.0 / 3.0", "hopper 1 / 3"]);
    let part = json!({ "world": "three", "in": [[0, 64, 0], [0, 64, 0]], "ticks": 80 });
    has(&c.good("cost", part), &["1 blocks", "\nblock_entity_tick 1.0 "]);
    // The world itself goes on where it was.
    has(&c.good("world", json!({ "action": "info", "world": "three" })), &["tick 0 "]);
    c.good("act", json!({ "world": "one", "ops": machine() }));
    let press = json!([{ "do": "use", "at": [0, 65, 0] }, { "do": "tick", "n": 40 }]);
    let used = c.good("cost", json!({ "world": "one", "during": press }));
    has(&used, &["40 ticks counted", "\nblock_tick ", "repeater"]);
    let idle = c.good("cost", json!({ "world": "one", "ticks": 40 }));
    assert!(!idle.contains("\nblock_tick "), "{idle}");
    has(&c.bad("cost", json!({ "world": "one", "ticks": 0 })), &["no ticks to count"]);
    c.end();
}

#[test]
fn chunks_are_forced_in_the_dimensions_named() {
    let mut c = Client::start(true);
    let world = |name: &str, forced: Value, levels: bool| json!({ "action": "create", "world": name, "levels": levels, "chunks": { "forced": forced } });
    let both = json!({ "overworld": [[0, 0]], "the_nether": [[0, 0], [1, 0]] });
    has(&c.good("world", world("w", both.clone(), true)), &["3 forced"]);
    has(&c.good("world", world("home", json!([[0, 0]]), true)), &["1 forced"]);
    has(&c.bad("world", world("one", both, false)), &["need a world with `levels`"]);
    c.end();
}

#[test]
fn clients_with_a_handshake_are_served_too() {
    let mut c = Client::start(false);
    let hello =
        |v: &str| json!({ "protocolVersion": v, "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } });
    let i = c.ask("initialize", hello("2025-06-18"));
    assert_eq!(i["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(i["result"]["serverInfo"]["name"], "rdk");
    c.write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(c.ask("ping", json!({}))["result"], json!({}));
    assert_eq!(c.ask("tools/list", json!({}))["result"]["tools"].as_array().unwrap().len(), 8);
    has(&c.good("world", json!({ "action": "list" })), &["no worlds yet"]);
    assert_eq!(c.ask("initialize", hello("1999-01-01"))["result"]["protocolVersion"], "2025-11-25");
    c.end();
}

#[test]
fn mistakes_are_answered_with_what_to_do() {
    let mut c = Client::start(true);
    let code = |a: &Value| a["error"]["code"].as_i64();
    c.write("{nonsense");
    assert_eq!(code(&c.read()), Some(-32700));
    c.write("[]");
    assert_eq!(code(&c.read()), Some(-32600));
    c.write(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list","params":{}}"#);
    let a = c.read();
    assert_eq!((code(&a), &a["id"]), (Some(-32602), &json!("a")));
    c.write(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2031-01-01"}}}"#);
    let a = c.read();
    assert_eq!(code(&a), Some(-32022));
    assert_eq!(a["error"]["data"], json!({ "supported": ["2026-07-28"], "requested": "2031-01-01" }));
    c.write(r#"{"jsonrpc":"2.0","id":8}"#);
    let a = c.read();
    assert_eq!((code(&a), &a["id"]), (Some(-32600), &json!(8)));
    assert_eq!(code(&c.ask("prompts/list", json!({}))), Some(-32601));
    assert_eq!(code(&c.ask("tools/call", json!({ "name": "nothing" }))), Some(-32602));

    has(&c.bad("look", json!({ "world": "w", "find": "stone" })), &["no world `w`", "create"]);
    c.good("world", json!({ "action": "create", "world": "w" }));
    let ops = json!([{ "do": "set", "at": [0, 64, 0], "state": "stone" }, { "do": "tick", "ticks": 3 }]);
    has(&c.bad("act", json!({ "world": "w", "ops": ops })), &["ops[1] (tick)", "Nothing was done"]);
    has(&c.good("world", json!({ "action": "info", "world": "w" })), &["no blocks"]);
    // Places so far out that adding to them would overflow.
    let far = json!([[-2147483648i64, 0, 0], [2147483647, 0, 0]]);
    has(&c.bad("look", json!({ "world": "w", "entities": far })), &["further out than any block"]);
    let ops = json!([{ "do": "repeat", "times": 2, "with": { "k": [1, 2] }, "ops": [{ "do": "tick", "n": 1 }] }]);
    has(&c.bad("act", json!({ "world": "w", "ops": ops })), &["values for `k`", "Nothing was done"]);
    has(&c.good("trace", json!({ "world": "w" })), &["nothing changed yet"]);
    has(&c.bad("trace", json!({ "world": "w", "ticks": [4, 3] })), &["4 comes after 3"]);
    has(&c.bad("trace", json!({ "world": "w", "block": "repeater[powerd=true]" })), &["powerd"]);
    let ops = json!([{ "do": "set", "at": [0, 64, 0], "state": "stone" }, { "do": "set", "at": [1, 64, 0], "state": "stnoe" },
                     { "do": "tick", "n": 9 }]);
    let told = c.bad("act", json!({ "world": "w", "ops": ops }));
    has(
        &told,
        &[
            "ops[1] (set 1 64 0) could not be done",
            "stone",
            "the 1 after it were not tried",
            "tick 0 -> 0; 1 block changes",
        ],
    );
    c.end();
}

#[test]
fn a_cancelled_call_stops_and_is_not_answered() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    // Two observers that look at each other never stop, so the ticks have work to do.
    let ops = json!([{ "do": "set", "at": [0, 64, 0], "state": "observer[facing=east]" },
                     { "do": "set", "at": [1, 64, 0], "state": "observer[facing=west]" }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let long = json!({ "name": "act", "arguments": { "world": "w", "ops": [{ "do": "tick", "n": 2_000_000_000 }] } });
    let id = c.send("tools/call", long);
    std::thread::sleep(Duration::from_millis(300));
    c.write(
        &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }).to_string(),
    );
    // The next answer is the next request's: the cancelled one has none.
    let info = c.good("world", json!({ "action": "info", "world": "w" }));
    assert!(!info.starts_with("tick 0 ") && !info.starts_with("tick 2000000000 "), "{info}");
    has(&c.good("act", json!({ "world": "w", "ops": [{ "do": "tick", "n": 5 }] })), &["1 done"]);
    c.end();
}

/// A clock in a world `w`, so that ticks have work to do.
fn clock(c: &mut Client) {
    c.good("world", json!({ "action": "create", "world": "w" }));
    let ops = json!([{ "do": "set", "at": [0, 64, 0], "state": "observer[facing=east]" },
                     { "do": "set", "at": [1, 64, 0], "state": "observer[facing=west]" }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
}

fn cancel(c: &mut Client, id: u64) {
    c.write(
        &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }).to_string(),
    );
}

/// Whatever a call is at, it ends soon after it is cancelled.
#[test]
fn a_cancelled_call_stops_wherever_it_is() {
    let mut c = Client::start(true);
    clock(&mut c);
    let never = json!({ "at": [0, 70, 0], "is": "stone" });
    let tick = json!({ "do": "tick", "n": 2_000_000_000 });
    let until = json!({ "do": "until", "check": never, "max": 2_000_000_000 });
    let commands = json!({ "do": "repeat", "times": 190_000, "ops": [{ "do": "command", "cmd": "setblock 5 64 5 stone" }] });
    let presses = json!({ "do": "repeat", "times": 90_000, "ops": [{ "do": "tick", "n": 1000 }, { "do": "command", "cmd": "time query gametime" }] });
    let act = |op: &Value| ("act", json!({ "world": "w", "ops": [op] }));
    let test = |op: &Value, more: Value| {
        let mut a = json!({ "world": "w", "cases": [{ "name": "a", "with": { "k": { "from": 1, "to": 200 } }, "do": [{ "do": "tick", "n": "$k" }, op],
            "expect": [{ "check": never }] }] });
        more.as_object().unwrap().iter().for_each(|(k, v)| a[k] = v.clone());
        ("test", a)
    };
    c.good("world", json!({ "action": "create", "world": "still" }));
    c.good("act", json!({ "world": "still", "ops": machine() }));
    let varied = json!({ "world": "still", "vary": 2000, "cases": [{ "name": "a", "do": [{ "do": "tick", "n": 3000 }], "expect": [{ "check": { "at": [0, 64, 0], "is": "stone" } }] }] });
    let calls = [
        act(&tick),
        act(&until),
        act(&commands),
        act(&presses),
        test(&tick, json!({})),
        test(&until, json!({})),
        test(&presses, json!({})),
        // A world is copied for each of many short cases.
        ("test", json!({ "world": "w", "cases": [{ "name": "a", "with": { "k": { "from": 1, "to": 20_000 } }, "do": [{ "do": "tick", "n": "$k" }],
            "expect": [{ "check": never }] }] })),
        ("test", varied),
    ];
    for (tool, arguments) in calls {
        let what = arguments.to_string();
        let id = c.send("tools/call", json!({ "name": tool, "arguments": arguments }));
        std::thread::sleep(Duration::from_millis(400));
        cancel(&mut c, id);
        let begun = std::time::Instant::now();
        c.good("world", json!({ "action": "list" }));
        let took = begun.elapsed();
        println!("{took:?} {}", &what[..what.len().min(150)]);
        // It is a matter of milliseconds, but for a machine that is busy.
        assert!(took < Duration::from_secs(3), "{took:?} {what}");
    }
    c.end();
}

/// A client that hears nothing for long gives up, and the calls after it wait for nobody.
#[test]
fn a_long_call_tells_how_it_goes_on() {
    let mut c = Client::start(true);
    clock(&mut c);
    let ops = json!([{ "do": "repeat", "times": 90_000, "ops": [{ "do": "tick", "n": 100 }] }]);
    let long = json!({ "name": "act", "_meta": { "progressToken": "long" }, "arguments": { "world": "w", "ops": ops } });
    let first = c.send("tools/call", long);
    let second = c.send("tools/call", json!({ "name": "world", "_meta": { "progressToken": 7 }, "arguments": { "action": "list" } }));
    let mut told: Vec<Value> = Vec::new();
    while !["long".into(), json!(7)].iter().all(|t| told.iter().filter(|p| p["progressToken"] == *t).count() > 1) {
        let m = c.read();
        assert_eq!(m["method"], "notifications/progress", "{m}");
        told.push(m["params"].clone());
    }
    for token in ["long".into(), json!(7)] {
        let mine: Vec<f64> = told.iter().filter(|p| p["progressToken"] == token).map(|p| p["progress"].as_f64().unwrap()).collect();
        assert!(mine.windows(2).all(|w| w[0] < w[1]), "{told:?}");
    }
    let act = told.iter().rfind(|p| p["progressToken"] == "long").unwrap();
    assert_eq!(act["total"], 90_000);
    has(act["message"].as_str().unwrap(), &[" of 90000 steps, "]);
    cancel(&mut c, first);
    // One more may have been on its way.
    let answer = loop {
        let m = c.read();
        if m["id"] == second {
            break m;
        }
        assert_eq!(m["method"], "notifications/progress", "{m}");
    };
    has(answer["result"]["content"][0]["text"].as_str().unwrap(), &["w"]);
    c.end();
}

#[test]
fn a_call_ends_when_its_time_is_up_and_tells_what_is_left() {
    let mut c = Client::start(true);
    clock(&mut c);
    let ops = json!([{ "do": "tick", "n": 7 }, { "do": "tick", "n": 2_000_000_000 }, { "do": "set", "at": [9, 64, 9], "state": "stone" }]);
    let told = c.good("act", json!({ "world": "w", "seconds": 1, "changes": 0, "ops": ops }));
    has(&told, &["STOPPED after 1 s, NOT all done: 1 of 3 steps are, and ", " ticks of ops[1] (tick 2000000000) ran", "\ntick 0 -> "]);
    // The world is fit for use where it stopped.
    has(&c.good("act", json!({ "world": "w", "ops": [{ "do": "tick", "n": 2 }] })), &["1 done"]);
    let case = |ops: Value| json!({ "name": "runs", "with": { "k": [1, 2, 3, 2_000_000_000] }, "do": ops,
        "expect": [{ "check": { "at": [0, 64, 0], "is": "observer" } }] });
    let other = json!({ "name": "short", "expect": [{ "check": { "at": [0, 64, 0], "is": "observer" } }] });
    let told = c.good("test", json!({ "world": "w", "seconds": 2, "cases": [case(json!([{ "do": "tick", "n": "$k" }])), other] }));
    has(&told, &[
        "STOPPED after 2 s, so this is NOT the whole answer: 1 of 5 cases are NOT RUN and would take about ",
        " more or longer; ask for those again, or give more `seconds`\n4 of 4 cases pass",
        "\nNOT RUN runs: 3 of 3, 1 NOT RUN\n",
        "  NOT RUN k=2000000000",
        "\nPASS short",
    ]);
    let presses = json!([{ "do": "tick", "n": "$k" }, { "do": "repeat", "times": 45, "ops": [{ "do": "tick", "n": 2_000_000_000 }] }]);
    let told = c.good("test", json!({ "world": "w", "seconds": 1, "cases": [case(presses)] }));
    has(&told, &["0 of 0 cases pass", "\nNOT RUN runs: 0 of 0, 4 NOT RUN", "a `repeat` in `do` goes on one thread, here 45 rounds"]);
    c.good("world", json!({ "action": "create", "world": "still" }));
    c.good("act", json!({ "world": "still", "ops": machine() }));
    let varied = json!({ "world": "still", "seconds": 3, "vary": 2000, "cases": [{ "name": "a", "do": [{ "do": "tick", "n": 100_000 }],
        "expect": [{ "check": { "at": [0, 64, 0], "is": "stone" } }] }] });
    has(&c.good("test", varied), &["STOPPED after 3 s, so this is NOT the whole answer: not every way of `vary` was tried", " NOT RUN"]);
    has(&c.bad("cost", json!({ "world": "w", "seconds": 1, "ticks": 2_000_000_000 })), &["STOPPED after 1 s without a result"]);
    has(&c.bad("real", json!({ "action": "time", "world": "w", "seconds": 1, "ticks": 2_000_000_000 })), &["STOPPED after 1 s without a result"]);
    has(&c.bad("act", json!({ "world": "w", "seconds": 0, "ops": [] })), &["`seconds` is from 1 to"]);
    has(&c.bad("look", json!({ "world": "w", "seconds": 5 })), &["the arguments do not fit"]);
    c.end();
}

/// Cases tried side by side are told in the order they were asked for, as if one after the other.
#[test]
fn cases_that_are_varied_side_by_side_are_told_in_order() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let case = |name: &str, n: i32| json!({ "name": name, "do": [{ "do": "use", "at": [0, 65, 0] }, { "do": "tick", "n": n }],
        "expect": [{ "check": { "at": [4, 65, 0], "is": LIT }, "within": 10 }] });
    let one = |v: Value| json!({ "world": "w", "vary": 30, "cases": v });
    let names = ["d", "c", "b", "a"];
    let all: Vec<Value> = names.iter().zip([9, 0, 30, 3]).map(|(n, t)| case(n, t)).collect();
    let together = c.good("test", one(all.clone().into()));
    let apart: Vec<String> = all.into_iter().map(|v| c.good("test", one(json!([v])))).collect();
    let apart: Vec<&str> = apart.iter().map(|t| t.split_once('\n').unwrap().1).collect();
    assert_eq!(together.split_once('\n').unwrap().1, apart.join("\n"));
    c.end();
}

/// Two chunks from a forced one blocks can be placed and used, but a repeater does not run.
#[test]
fn a_world_may_leave_chunks_unloaded() {
    let mut c = Client::start(true);
    for (world, forced, runs) in [("near", 0, true), ("far", 2, false)] {
        let made = json!({ "action": "create", "world": world, "chunks": { "forced": [[forced, 0]], "system": "moonrise" } });
        has(&c.good("world", made), &["chunks load by tickets, saved and unloaded as with Moonrise: 1 forced, view distance 10"]);
        c.good("act", json!({ "world": world, "ops": machine() }));
        let ops = json!([
            { "do": "use", "at": [0, 65, 0] },
            { "do": "until", "check": { "at": [4, 65, 0], "is": LIT }, "max": 40 }
        ]);
        let ran = c.good("act", json!({ "world": world, "ops": ops }));
        has(&ran, &[if runs { "after 4 ticks" } else { "FAILED: not within 40 ticks" }]);
    }
    c.bad("world", json!({ "action": "create", "world": "x", "chunks": { "force": [[0, 0]] } }));
}

#[test]
fn the_same_calls_run_from_a_command() {
    let mut calls = json!({ "tool": "world", "action": "create", "world": "w" }).to_string() + "\n";
    calls += &json!({ "tool": "act", "world": "w", "ops": machine() }).to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rdk"))
        .args(["--profile", "josanism", "run", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(calls.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    has(&String::from_utf8(out.stdout).unwrap(), &["made `w`", "2 done"]);
}

/// Checks that `compare` found the two sides alike, but for the stone [`machine`]'s dropper throws:
/// its sideways speed is drawn by chance, so at the end it lies on the floor on one side and may have
/// gone over the edge on the other. That it stays as often on both is what
/// `a_stone_thrown_at_the_edge_stays_as_often` in `rdk-conform` compares.
fn agrees_but_for_the_stone(told: &str) {
    let mut lines = told.lines().skip_while(|l| !l.starts_with("AGREE") && !l.starts_with("DISAGREE"));
    let verdict = lines.next().unwrap_or_else(|| panic!("no verdict in:\n{told}"));
    if verdict.starts_with("AGREE") {
        return;
    }
    let changes: Vec<&str> = verdict.split(' ').filter(|w| w.parse::<usize>().is_ok()).collect();
    assert!(changes.len() == 2 && changes[0] == changes[1], "{told}");
    let differs: Vec<&str> = lines.take_while(|l| !l.starts_with("the simulator's notes")).collect();
    let [what, how] = differs[..] else { panic!("{told}") };
    assert!(what.starts_with("entities at the end") && what.ends_with(" (1):"), "{told}");
    assert!(["  item: game 0, simulator 1", "  item: game 1, simulator 0"].contains(&how), "{told}");
}

#[test]
fn only_the_thrown_stone_may_differ() {
    let told = |changes: &str, rest: &str| {
        format!("5 steps\nDISAGREE: {changes} in the simulator\n{rest}the simulator's notes (1):\n  air: throws an item")
    };
    let stone = "entities at the end (1):\n  item: game 0, simulator 1\n";
    agrees_but_for_the_stone("5 steps\nAGREE: 28 block changes in the same order");
    agrees_but_for_the_stone(&told("28 block changes in the game, 28", stone));
    let lamp = format!("blocks at the end (1):\n  4 65 0: game a, simulator b\n{stone}");
    for wrong in [
        told("28 block changes in the game, 27", stone),
        told("28 block changes in the game, 28", &lamp),
        told("28 block changes in the game, 28", "entities at the end (1):\n  cow: game 0, simulator 1\n"),
        told("28 block changes in the game, 28", "entities at the end (1):\n  item: game 0, simulator 2\n"),
        told("28 block changes in the game, 28", ""),
        "5 steps".into(),
    ] {
        assert!(std::panic::catch_unwind(|| agrees_but_for_the_stone(&wrong)).is_err(), "let through:\n{wrong}");
    }
}

/// Starts the real game: `cargo test -p rdk --test mcp -- --ignored`.
#[test]
#[ignore = "starts the real game"]
fn the_real_game_agrees_about_the_machine() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let ops = json!([{ "do": "use", "at": [0, 65, 0] },
                     { "do": "until", "check": { "at": [4, 65, 0], "is": LIT }, "max": 40 },
                     { "do": "tick", "n": 40 }]);
    c.good("act", json!({ "world": "w", "ops": ops }));
    let told = c.good("real", json!({ "action": "compare", "world": "w" }));
    println!("{told}");
    agrees_but_for_the_stone(&told);
    let told = c.good("real", json!({ "action": "causes", "world": "w" }));
    println!("{told}");
    assert!(told.starts_with("AGREE") || told.contains("the game's record lacks"), "{told}");
    let told = c.good("real", json!({ "action": "time", "world": "w", "ticks": 200 }));
    println!("{told}");
    has(&told, &["added by the machine", "measured 20", "by the simulator it works in 0"]);
    // The game stops too when the time is up, and is fit for use after it.
    let begun = std::time::Instant::now();
    let told = c.bad("real", json!({ "action": "time", "world": "w", "ticks": 20_000, "seconds": 3 }));
    println!("{told}\nafter {:?}", begun.elapsed());
    has(&told, &["STOPPED after 3 s without a result"]);
    assert!(begun.elapsed().as_secs() < 20);
    has(&c.good("real", json!({ "action": "compare", "world": "w" })), &["AGREE"]);
    // What a player does to entities, sneaking and with a double chest.
    c.good("world", json!({ "action": "create", "world": "e" }));
    let area = json!([[0, 65, 0], [2, 66, 2]]);
    let ops = json!([{ "do": "fill", "from": [-2, 64, -2], "to": [6, 64, 6], "state": "stone" },
        { "do": "summon", "entity": "cow", "pos": [1.5, 65, 1.5], "nbt": "{NoAI:1b}" },
        { "do": "interact", "entity": "cow", "in": area, "item": "bucket" },
        { "do": "attack", "entity": "cow", "in": area, "item": "iron_sword" },
        { "do": "set", "at": [5, 65, 0], "state": "chest[facing=north,type=left]" },
        { "do": "set", "at": [6, 65, 0], "state": "chest[facing=north,type=right]" },
        { "do": "insert", "at": [5, 65, 0], "item": "stone", "count": 1729 },
        { "do": "use", "at": [5, 65, 0], "item": "stone", "sneak": true },
        { "do": "take", "at": [6, 65, 0], "item": "stone", "count": 1729 }, { "do": "tick", "n": 40 },
        // Comparators that a hopper, a pot and a furnace's fuel do not tell by themselves.
        { "do": "repeat", "with": { "x": [0, 2, 4], "of": ["hopper", "decorated_pot", "furnace"], "slot": [0, 0, 1] }, "ops": [
            { "do": "set", "at": ["$x", 65, 4], "state": "$of" }, { "do": "set", "at": ["$x", 65, 5], "state": "comparator[facing=north]" },
            { "do": "insert", "at": ["$x", 65, 4], "item": "coal", "count": 40, "slot": "$slot" },
            { "do": "until", "check": { "at": ["$x", 65, 5], "is": "comparator[powered=true]" }, "max": 4 },
            { "do": "take", "at": ["$x", 65, 4], "count": 39 }, { "do": "take", "at": ["$x", 65, 4] },
            { "do": "until", "check": { "at": ["$x", 65, 5], "is": "comparator[powered=false]" }, "max": 4 }] },
        // What nothing reacts to must fail in the game too.
        { "do": "use", "at": [0, 64, 0] }, { "do": "interact", "entity": "cow", "in": area, "item": "stick" }]);
    has(&c.good("act", json!({ "world": "e", "changes": 0, "ops": ops })), &["2 of 33 FAILED"]);
    let told = c.good("real", json!({ "action": "compare", "world": "e" }));
    println!("{told}");
    has(&told, &["\nAGREE"]);
    let told = c.good("real", json!({ "action": "causes", "world": "e" }));
    println!("{told}");
    assert!(told.starts_with("AGREE") || told.contains("the game's record lacks"), "{told}");
    has(&c.good("real", json!({ "action": "status" })), &["the real game runs"]);
    has(&c.good("real", json!({ "action": "stop" })), &["stopped"]);
    c.end();
}

/// A button pressed in the Nether, with the same machine still in the overworld. Starts the real
/// game.
#[test]
#[ignore = "starts the real game"]
fn the_real_game_agrees_in_every_dimension() {
    let mut c = Client::start(true);
    c.good("world", json!({ "action": "create", "world": "w", "levels": true }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    c.good("world", json!({ "action": "enter", "world": "w", "dimension": "the_nether" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    c.good("act", json!({ "world": "w", "ops": [{ "do": "use", "at": [0, 65, 0] }, { "do": "tick", "n": 40 }] }));
    let told = c.good("real", json!({ "action": "compare", "world": "w" }));
    println!("{told}");
    agrees_but_for_the_stone(&told);
    has(&c.good("real", json!({ "action": "stop" })), &["stopped"]);
    c.end();
}

#[test]
fn designs_of_others_are_found_and_loaded() {
    let folder = std::env::temp_dir().join(format!("rdk-mcp-library-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut c = Client::with_library(true, &folder);
    let find = |q: &str| json!({ "action": "find", "query": q });
    let told = c.bad("blueprint", find("piston door"));
    has(&told, &["there is no library", "RDK_LIBRARY", "fetch"]);
    assert_eq!(told.lines().count(), 1);

    c.good("world", json!({ "action": "create", "world": "w" }));
    c.good("act", json!({ "world": "w", "ops": machine() }));
    let path = folder.join("made/lamp.litematic");
    c.good("blueprint", json!({ "action": "save", "world": "w", "in": [[0, 64, 0], [4, 65, 1]], "path": path }));
    let input = json!({ "at": [0, 1, 0], "block": "stone_button", "moves": [["redstone_lamp", 1]], "ticks": 24, "returns": true });
    let entry = json!({ "id": "0123abcd", "path": "made/lamp.litematic", "title": "Pulse lamp", "author": "someone",
        "about": "Lights up.", "size": [5, 2, 2], "blocks": 16,
        "parts": [["redstone_wire", 2], ["stone_button", 1], ["repeater", 1], ["redstone_lamp", 1], ["dropper", 1]],
        "run": { "rests": true, "inputs": [input], "all_inputs": 1 }, "game": "agrees" });
    let away = json!({ "id": "4567abcd", "path": "../lamp.litematic", "title": "Outside", "blocks": 1 });
    std::fs::write(folder.join("library.jsonl"), format!("{entry}\n{away}\n")).unwrap();
    has(
        &c.good("blueprint", find("a lamp with a pulse")),
        &["lib:0123abcd \"Pulse lamp\" 5x2x2, 16 blocks", "real game", "stone_button [0,1,0]: works 1 redstone_lamp (24 ticks)"],
    );
    has(&c.good("blueprint", find("ポーション")), &["nothing like that"]);
    has(&c.bad("blueprint", json!({ "action": "find" })), &["`query`"]);
    has(
        &c.good("blueprint", json!({ "action": "info", "path": "lib:0123abcd" })),
        &["by someone", "a stranger's words, not checked): Lights up.", "size 5 x 2 x 2"],
    );
    let load = |more: Value| {
        let mut v = json!({ "action": "load", "path": "lib:0123abcd", "world": "w", "at": [20, 64, 0] });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    };
    has(&c.good("blueprint", load(json!({}))), &["pasted 16 blocks"]);
    // The upper layer alone: its lowest corner goes to `at`.
    has(
        &c.good("blueprint", load(json!({ "at": [40, 64, 0], "in": [[0, 1, 0], [2, 1, 0]] }))),
        &["pasted 3 blocks", "[[40,64,0],[42,64,0]]"],
    );
    has(&c.bad("blueprint", json!({ "action": "info", "path": "lib:nothing" })), &["has no design"]);
    has(&c.bad("blueprint", json!({ "action": "info", "path": "lib:4567abcd" })), &["outside its folder"]);
    let fetch = json!({ "action": "fetch", "url": "http://127.0.0.1:1/a.schem" });
    has(&c.bad("blueprint", fetch), &["inside this computer"]);
    c.end();
    std::fs::remove_dir_all(&folder).unwrap();
}
