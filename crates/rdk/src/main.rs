mod app;
mod mcp;
mod show;
mod tools;

use anyhow::{Context, Result, bail};
use app::App;
use rdk_real::{Instance, Profile, accept_eula, home};
use serde_json::Value;
use std::io::Read;

const USAGE: &str = "\
rdk setup [--accept-eula]        download the game and read its data, which everything else needs;
                                 --accept-eula says that you agree to the Minecraft EULA
rdk mcp                          serve the tools over MCP on standard input and output
rdk tools                        print the instructions and every tool with its arguments
rdk call TOOL JSON [TOOL JSON].. call tools one after another; worlds last until the command ends
rdk run FILE                     the same from a file (or - for standard input): one call per line,
                                 {\"tool\": \"act\", ...arguments}

--profile NAME, before the command, chooses the game (default: the only profile there is;
for `setup`, vanilla).
RDK_HOME is the folder with profiles/ and .rdk/.";

fn main() {
    if let Err(e) = start() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

fn start() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut profile = None;
    if args.first().is_some_and(|a| a == "--profile") {
        args.remove(0);
        profile = Some(if args.is_empty() { bail!("--profile needs a name") } else { args.remove(0) });
    }
    let Some(command) = args.first() else { bail!("{USAGE}") };
    if command == "setup" {
        return setup(profile.as_deref().unwrap_or(rdk_core::standard::NAME), &args[1..]);
    }
    let mut app = App::new(profile);
    match (command.as_str(), &args[1..]) {
        ("mcp", []) => mcp::serve(app),
        ("tools", []) => {
            println!("{}\n", tools::INSTRUCTIONS);
            for t in tools::ALL {
                println!("## {}\n{}\n{}\n", t.name, t.description, serde_json::to_string_pretty(&(t.schema)())?);
            }
            Ok(())
        }
        ("call", rest) if !rest.is_empty() && rest.len() % 2 == 0 => {
            let calls = rest.chunks(2).map(|c| {
                Ok((c[0].clone(), serde_json::from_str(&c[1]).with_context(|| format!("the arguments of {}", c[0]))?))
            });
            run(&mut app, calls.collect::<Result<_>>()?)
        }
        ("run", [file]) => {
            let mut text = String::new();
            if file == "-" {
                std::io::stdin().read_to_string(&mut text)?;
            } else {
                text = std::fs::read_to_string(file).with_context(|| format!("cannot read {file}"))?;
            }
            let lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
            let calls = lines.map(|(i, line)| {
                let mut v: Value = serde_json::from_str(line).with_context(|| format!("line {}", i + 1))?;
                let tool = v.as_object_mut().and_then(|o| o.remove("tool"));
                let tool =
                    tool.as_ref().and_then(Value::as_str).with_context(|| format!("line {}: no `tool`", i + 1))?;
                Ok((tool.to_string(), v))
            });
            run(&mut app, calls.collect::<Result<_>>()?)
        }
        _ => bail!("{USAGE}"),
    }
}

fn setup(name: &str, args: &[String]) -> Result<()> {
    let home = home();
    let profile = Profile::load(&home, name)?;
    match args {
        [] => {}
        [a] if a == "--accept-eula" => accept_eula(&home, &profile)?,
        _ => bail!("{USAGE}"),
    }
    let mut say = |m: &str| eprintln!("{m}");
    Instance::prepare(&home, &profile, &mut say)?.game_data(&mut say)?;
    println!("profile `{name}` is ready");
    Ok(())
}

fn run(app: &mut App, calls: Vec<(String, Value)>) -> Result<()> {
    app.tell = std::sync::Arc::new(|_, _, m| eprintln!("{m}"));
    for (tool, args) in calls {
        println!("{}", app.call(&tool, args).with_context(|| tool)?);
    }
    Ok(())
}
