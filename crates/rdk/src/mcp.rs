//! The Model Context Protocol over standard input and output: one JSON-RPC message per line.
//!
//! Speaks revision 2026-07-28, where every request carries its version in `_meta`, and the ones
//! before it, which begin with `initialize`. The server offers tools and nothing else.

use crate::app::App;
use crate::tools;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const MODERN: &str = "2026-07-28";
/// The revisions with a handshake, newest first.
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

/// Which requests wait, run and are not wanted any more.
#[derive(Default)]
struct Requests {
    waiting: HashSet<String>,
    cancelled: HashSet<String>,
    running: Option<String>,
    /// Of those that want to be told how they go on: the token to name, and how far they were.
    tokens: HashMap<String, (Value, f64)>,
}

/// How long a call may take unless it says so itself. Clients give up on one after some time, and
/// Claude Code sends nothing when it does, so the next call would wait for this one.
const LIMIT: Duration = Duration::from_secs(300);
/// How often a client is told how a call goes on, at which Claude Code goes on waiting.
const EVERY: Duration = Duration::from_secs(5);

/// Tells whoever asked for `id` how it goes on.
fn beat(requests: &Mutex<Requests>, id: &str, done: u64, all: u64, message: &str) {
    let mut r = requests.lock().expect("requests");
    let Some((token, last)) = r.tokens.get_mut(id) else { return };
    // Every number has to be greater than the one before.
    *last = if done as f64 > *last { done as f64 } else { *last + 0.001 };
    let mut params = json!({ "progressToken": token, "progress": *last, "message": message });
    if all as f64 >= *last {
        params["total"] = all.into();
    }
    // Still locked, so that nothing is told of a request once it is answered.
    write(&json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": params }));
}

/// The most characters of an answer: clients cut longer ones, or put them where they are not read.
const MOST_TEXT: usize = 40_000;

struct Fault {
    code: i64,
    message: String,
    data: Option<Value>,
}

fn fault(code: i64, message: impl Into<String>) -> Fault {
    Fault { code, message: message.into(), data: None }
}

/// Answers requests until standard input ends.
pub fn serve(mut app: App) -> Result<()> {
    let requests = Arc::new(Mutex::new(Requests::default()));
    let (send, receive) = mpsc::channel::<Result<Value, (Value, Fault)>>();
    (app.limit, app.every) = (Some(LIMIT), Some(EVERY));
    let telling = requests.clone();
    app.tell = Arc::new(move |done, all, message| {
        let running = telling.lock().expect("requests").running.clone();
        if let Some(id) = running {
            beat(&telling, &id, done, all, message);
        }
    });
    let queue = requests.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let waiting: Vec<String> = queue.lock().expect("requests").waiting.iter().cloned().collect();
            for id in waiting {
                beat(&queue, &id, 0, 0, "waits for the call before it");
            }
        }
    });
    let (theirs, stop) = (requests.clone(), app.stop.clone());
    // Reading goes on while a tool runs, so that it can be cancelled.
    std::thread::spawn(move || {
        read(send, &theirs, &stop);
        // Whoever still reads waits for what was asked before the input ended. Nobody waits for
        // ticks that run on after the client is gone.
        loop {
            if nobody_reads() {
                stop.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let mut legacy = false;
    for message in receive {
        let message = match message {
            Ok(m) => m,
            Err((id, f)) => {
                write(&error(id, f));
                continue;
            }
        };
        let id = message["id"].clone();
        if !begin(&requests, &id) {
            continue;
        }
        let answer = answer(&mut app, &message, &mut legacy);
        if finish(&requests, &app.stop) {
            continue;
        }
        write(&match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(f) => error(id, f),
        });
    }
    Ok(())
}

/// Whether standard output is a pipe whose other end is closed.
#[cfg(unix)]
fn nobody_reads() -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let out = std::io::stdout();
    // macOS tells of a closed end only when asked for something.
    let mut fds = [PollFd::new(&out, PollFlags::OUT)];
    let now = Timespec { tv_sec: 0, tv_nsec: 0 };
    poll(&mut fds, Some(&now)).is_ok() && fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
}

/// Whether standard output is a pipe whose other end is closed: even writing nothing fails then.
#[cfg(windows)]
fn nobody_reads() -> bool {
    use std::os::windows::io::AsHandle;
    let out = std::io::stdout().as_handle().try_clone_to_owned();
    out.is_ok_and(|h| std::fs::File::from(h).write(&[]).is_err())
}

fn read(send: mpsc::Sender<Result<Value, (Value, Fault)>>, requests: &Mutex<Requests>, stop: &AtomicBool) {
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else { return };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let message = match serde_json::from_slice::<Value>(&line) {
            Ok(m) if m.is_object() => m,
            Ok(_) => {
                _ = send.send(Err((Value::Null, fault(INVALID_REQUEST, "a message is one JSON object"))));
                continue;
            }
            Err(e) => {
                _ = send.send(Err((Value::Null, fault(PARSE_ERROR, format!("not JSON: {e}")))));
                continue;
            }
        };
        let mut r = requests.lock().expect("requests");
        match (message.get("id"), message["method"].as_str()) {
            (None, Some("notifications/cancelled")) => {
                let id = message["params"]["requestId"].to_string();
                r.tokens.remove(&id);
                if r.running.as_ref() == Some(&id) {
                    r.cancelled.insert(id);
                    stop.store(true, Ordering::Relaxed);
                } else if r.waiting.contains(&id) {
                    r.cancelled.insert(id);
                }
            }
            (Some(id), Some(_)) => {
                r.waiting.insert(id.to_string());
                let token = &message["params"]["_meta"]["progressToken"];
                if !token.is_null() {
                    r.tokens.insert(id.to_string(), (token.clone(), 0.0));
                }
                drop(r);
                if send.send(Ok(message)).is_err() {
                    return;
                }
            }
            (Some(id), None) if message.get("result").is_none() && message.get("error").is_none() => {
                _ = send.send(Err((id.clone(), fault(INVALID_REQUEST, "`method` says what is asked"))));
            }
            // Other notifications ask nothing, and this server sends no requests to be answered.
            _ => {}
        }
    }
}

/// Marks a request as running, unless it was cancelled before its turn came.
fn begin(requests: &Mutex<Requests>, id: &Value) -> bool {
    let mut r = requests.lock().expect("requests");
    let id = id.to_string();
    r.waiting.remove(&id);
    if r.cancelled.remove(&id) {
        return false;
    }
    r.running = Some(id);
    true
}

/// Ends the running request and tells whether it was cancelled, which leaves it unanswered.
fn finish(requests: &Mutex<Requests>, stop: &AtomicBool) -> bool {
    let mut r = requests.lock().expect("requests");
    stop.store(false, Ordering::Relaxed);
    r.running.take().is_some_and(|id| {
        r.tokens.remove(&id);
        r.cancelled.remove(&id)
    })
}

fn write(message: &Value) {
    let mut out = std::io::stdout().lock();
    // A client that is gone has closed standard input too, which ends the server.
    _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

fn error(id: Value, f: Fault) -> Value {
    let mut e = json!({ "code": f.code, "message": f.message });
    if let Some(data) = f.data {
        e["data"] = data;
    }
    let mut out = json!({ "jsonrpc": "2.0", "error": e });
    if !id.is_null() {
        out["id"] = id;
    }
    out
}

fn server_info() -> Value {
    json!({ "name": "rdk", "title": "Redstone Development Kit", "version": env!("CARGO_PKG_VERSION") })
}

fn answer(app: &mut App, message: &Value, legacy: &mut bool) -> Result<Value, Fault> {
    let method = message["method"].as_str().unwrap_or_default();
    let params = &message["params"];
    if method == "initialize" {
        *legacy = true;
        let asked = params["protocolVersion"].as_str().unwrap_or_default();
        let version = LEGACY.iter().find(|v| **v == asked).unwrap_or(&LEGACY[0]);
        return Ok(json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": server_info(),
            "instructions": tools::INSTRUCTIONS,
        }));
    }
    let meta = &params["_meta"];
    let modern = match meta[VERSION_KEY].as_str() {
        Some(MODERN) if meta[CAPABILITIES_KEY].is_object() => true,
        Some(MODERN) => return Err(fault(INVALID_PARAMS, format!("`_meta` lacks `{CAPABILITIES_KEY}`"))),
        Some(other) => {
            return Err(Fault {
                code: UNSUPPORTED_VERSION,
                message: "Unsupported protocol version".into(),
                data: Some(json!({ "supported": [MODERN], "requested": other })),
            });
        }
        None if *legacy => false,
        None => return Err(fault(INVALID_PARAMS, format!("`_meta` lacks `{VERSION_KEY}`"))),
    };
    let mut result = match method {
        "server/discover" if modern => json!({
            "supportedVersions": [MODERN],
            "capabilities": { "tools": {} },
            "instructions": tools::INSTRUCTIONS,
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        }),
        "ping" if !modern => json!({}),
        "tools/list" => {
            let list: Vec<Value> = tools::ALL
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "title": t.title,
                        "description": t.description,
                        "inputSchema": (t.schema)(),
                        "annotations": {
                            "readOnlyHint": t.reads,
                            "destructiveHint": !t.reads,
                            "openWorldHint": false,
                        },
                    })
                })
                .collect();
            let mut v = json!({ "tools": list });
            if modern {
                v["ttlMs"] = 3_600_000.into();
                v["cacheScope"] = "public".into();
            }
            v
        }
        "tools/call" => call(app, params)?,
        _ => return Err(fault(NO_METHOD, format!("no method `{method}`"))),
    };
    if modern {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": server_info() });
    }
    Ok(result)
}

/// `text` up to the last line that fits, and how much was left out.
fn shortened(mut text: String) -> String {
    let Some((end, _)) = text.char_indices().nth(MOST_TEXT) else { return text };
    let left = text[end..].lines().count();
    let end = text[..end].rfind('\n').filter(|n| *n > end / 2).unwrap_or(end);
    text.truncate(end);
    text + &format!(
        "\nCUT here, with about {left} more lines: ask for less at a time, by a smaller area, `limit` or fewer cases"
    )
}

fn call(app: &mut App, params: &Value) -> Result<Value, Fault> {
    let name = params["name"].as_str().ok_or_else(|| fault(INVALID_PARAMS, "`name` says which tool to call"))?;
    if tools::find(name).is_none() {
        let names: Vec<&str> = tools::ALL.iter().map(|t| t.name).collect();
        return Err(fault(INVALID_PARAMS, format!("no tool `{name}`; there are {}", names.join(", "))));
    }
    let args = match &params["arguments"] {
        Value::Null => json!({}),
        a => a.clone(),
    };
    let (text, failed) = match app.call(name, args) {
        Ok(text) => (text, false),
        Err(e) => (format!("{e:#}"), true),
    };
    Ok(json!({ "content": [{ "type": "text", "text": shortened(text) }], "isError": failed }))
}
