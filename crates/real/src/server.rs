use crate::instance::Instance;
use crate::load::Load;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Bench defaults: a flat empty world nobody can join, that never pauses or saves on its own.
const PROPERTIES: &[(&str, &str)] = &[
    ("level-type", "minecraft:flat"),
    ("generator-settings", r#"{"layers":[{"block":"minecraft:air","height":1}],"biome":"minecraft:plains"}"#),
    ("generate-structures", "false"),
    ("online-mode", "false"),
    ("server-ip", "127.0.0.1"),
    ("max-players", "1"),
    ("spawn-protection", "0"),
    ("view-distance", "3"),
    ("simulation-distance", "3"),
    ("pause-when-empty-seconds", "0"),
    ("sync-chunk-writes", "false"),
    ("enable-rcon", "false"),
    ("enable-query", "false"),
    ("difficulty", "easy"),
    ("motd", "rdk bench"),
];

/// A running bench server and the connection to its mod.
pub struct Server {
    child: Child,
    stream: BufReader<TcpStream>,
    next_id: u64,
    pub game: String,
    pub log: PathBuf,
    /// The corners of what the last case may have changed, for the next one to clear.
    pub used: Option<([i32; 3], [i32; 3])>,
}

fn free_port() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

impl Server {
    /// Starts the instance on a fresh world and waits until the mod answers.
    pub fn launch(inst: &Instance, log: &mut dyn FnMut(&str)) -> Result<Server> {
        let dir = &inst.dir;
        let _ = std::fs::remove_dir_all(dir.join("world"));
        std::fs::write(dir.join("eula.txt"), "eula=true\n")?;
        let (port, rdk_port) = (free_port()?, free_port()?);
        let mut props: Vec<(String, String)> = PROPERTIES.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        props.push(("server-port".into(), port.to_string()));
        for (k, v) in &inst.profile.properties {
            props.retain(|(pk, _)| pk != k);
            props.push((k.clone(), v.clone()));
        }
        // Upgrading an old schematic full of items can take one tick more than a minute.
        props.retain(|(k, _)| k != "max-tick-time");
        props.push(("max-tick-time".into(), "-1".into()));
        let text: String = props.iter().map(|(k, v)| format!("{k}={}\n", escape(v))).collect();
        std::fs::write(dir.join("server.properties"), text)?;

        std::fs::create_dir_all(dir.join("logs"))?;
        let log_path = dir.join("logs").join("console.log");
        let out = std::fs::File::create(&log_path)?;
        let mut cmd = Command::new(&inst.java);
        cmd.current_dir(dir);
        if inst.profile.jvm.is_empty() {
            cmd.arg("-Xmx3G");
        }
        cmd.args(&inst.profile.jvm)
            .arg(format!("-Drdk.port={rdk_port}"))
            .arg(format!("-Drdk.parent={}", std::process::id()))
            .args(["-jar", "fabric-server-launch.jar", "nogui"])
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out);
        log(&format!("starting {} ({} mods)", inst.game, inst.mods.len()));
        let started = Instant::now();
        let mut child = cmd.spawn().with_context(|| format!("cannot run {}", inst.java.display()))?;
        let stream = loop {
            if let Some(status) = child.try_wait()? {
                bail!("the server stopped ({status}) before it was ready:\n{}", tail(&log_path, 40));
            }
            if let Ok(s) = TcpStream::connect(("127.0.0.1", rdk_port)) {
                break s;
            }
            if started.elapsed() > Duration::from_secs(300) {
                let _ = child.kill();
                bail!("the server did not become ready in 5 minutes:\n{}", tail(&log_path, 40));
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        stream.set_nodelay(true)?;
        let mut server =
            Server { child, stream: BufReader::new(stream), next_id: 1, game: inst.game.clone(), log: log_path, used: None };
        let hello = server.call("hello", json!({}))?;
        log(&format!("ready in {:.1} s: {}", started.elapsed().as_secs_f64(), hello["game"].as_str().unwrap_or("?")));
        for c in &inst.profile.setup {
            server.call("command", json!({ "cmd": c }))?;
        }
        Ok(server)
    }

    /// Sends one request and waits for its reply.
    pub fn call(&mut self, op: &str, args: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let line = request(id, op, args)?;
        self.stream.get_mut().write_all(line.as_bytes()).context("the server connection is closed")?;
        let mut reply = String::new();
        if self.stream.read_line(&mut reply)? == 0 {
            bail!("the server closed the connection:\n{}", tail(&self.log, 30));
        }
        let mut v: Value = serde_json::from_str(&reply).context("bad reply from the server")?;
        if let Some(e) = v.get("error") {
            bail!("{}", e.as_str().unwrap_or("error"));
        }
        Ok(v["result"].take())
    }

    /// How busy the server and the whole machine have been so far.
    pub(crate) fn load(&self) -> Option<Load> {
        Load::now(&self.child)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Stops the server, killing it if it does not stop in time.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if !self.alive() {
            return;
        }
        let _ = self.call("stop", json!({}));
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if !self.alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One request as a line. Its number and operation go beside the arguments, which therefore cannot
/// have the same names.
fn request(id: u64, op: &str, args: Value) -> Result<String> {
    let mut req = match args {
        Value::Object(m) => m,
        Value::Null => serde_json::Map::new(),
        _ => bail!("request arguments must be an object"),
    };
    for (name, value) in [("id", Value::from(id)), ("op", Value::from(op))] {
        if req.insert(name.into(), value).is_some() {
            bail!("`{op}` has an argument `{name}`, which is the request's own");
        }
    }
    Ok(serde_json::to_string(&req)? + "\n")
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace(':', "\\:").replace('=', "\\=")
}

/// The last lines of a log, for error messages.
pub fn tail(path: &std::path::Path, n: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An argument named as the request's number would be lost without a word.
    #[test]
    fn arguments_do_not_take_the_names_of_the_request() {
        let line = request(12, "restore", json!({ "snapshot": 1 })).unwrap();
        let sent: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(sent, json!({ "id": 12, "op": "restore", "snapshot": 1 }));
        for args in [json!({ "id": 1 }), json!({ "op": "x" })] {
            assert!(request(12, "restore", args).is_err());
        }
    }
}
