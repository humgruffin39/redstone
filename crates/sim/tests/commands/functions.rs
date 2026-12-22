//! `/function`, `/return`, `/schedule`, `execute if function` and macros.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// A world with the functions given and the objective `o`.
fn world(functions: &[(&str, &str)]) -> Sim {
    let mut s = sim();
    ok(&mut s, "scoreboard objectives add o dummy");
    ok(&mut s, "scoreboard players set n o 0");
    for (id, text) in functions {
        s.add_function(id, text).unwrap();
    }
    s
}

/// The success and the result of a command, or -1 for each that is not told.
fn told_by(s: &mut Sim, command: &str) -> (i32, i32) {
    ok(s, "scoreboard players set success o -1");
    ok(s, "scoreboard players set result o -1");
    run(s, &format!("execute store success score success o store result score result o run {command}"));
    (s.score("success", "o").unwrap(), s.score("result", "o").unwrap())
}

fn n(s: &Sim) -> i32 {
    s.score("n", "o").unwrap()
}

const ADD: &str = "scoreboard players add n o 1";

#[test]
fn a_function_runs_its_lines_until_it_returns() {
    let text = format!("# a comment\n\n  {ADD}\r\nscoreboard players \\\n  add n o 1\nreturn 7\n{ADD}");
    let mut s = world(&[
        ("a:returns", &text),
        ("a:none", ADD),
        ("a:fails", &format!("return fail\n{ADD}")),
        ("a:outer", &format!("function a:returns\n{ADD}\nreturn run function a:returns\n{ADD}")),
        ("a:empty", ""),
    ]);
    assert_eq!(told_by(&mut s, "function a:returns"), (1, 7));
    assert_eq!(n(&s), 2);
    // One that ends without returning tells nothing.
    assert_eq!(told_by(&mut s, "function a:none"), (-1, -1));
    assert_eq!(told_by(&mut s, "function a:empty"), (-1, -1));
    assert_eq!(told_by(&mut s, "function a:fails"), (0, 0));
    assert_eq!(n(&s), 3);
    // A function's return ends that function only; `return run` ends its caller too.
    assert_eq!(told_by(&mut s, "function a:outer"), (1, 7));
    assert_eq!(n(&s), 3 + 2 + 1 + 2);
}

#[test]
fn return_gives_a_command_its_result() {
    let mut s = world(&[("a:none", ADD)]);
    assert_eq!(told_by(&mut s, "return 5"), (1, 5));
    assert_eq!(told_by(&mut s, "return fail"), (0, 0));
    ok(&mut s, "summon pig 5 1 5");
    ok(&mut s, "summon pig 7 1 5");
    assert_eq!(told_by(&mut s, "return run execute if entity @e[type=pig]"), (1, 2));
    // Only the first of the sources runs.
    ok(&mut s, &format!("return run execute as @e[type=pig] run {ADD}"));
    assert_eq!(n(&s), 1);
    // A function that does not return is a failure for `return run`.
    s.add_function("a:run", "return run function a:none").unwrap();
    assert_eq!(told_by(&mut s, "function a:run"), (0, 0));
    // So is no source at all.
    s.add_function("a:nobody", &format!("return run execute as @e[type=cow] run {ADD}\n{ADD}")).unwrap();
    assert_eq!(told_by(&mut s, "function a:nobody"), (0, 0));
    assert_eq!(n(&s), 2);
    assert_eq!(run(&mut s, "return run").map(|e| e.0), Some(ErrorKind::Syntax));
    // Whatever else `return run` runs, nothing comes after it.
    s.add_function("a:plain", &format!("return run {ADD}\n{ADD}")).unwrap();
    assert_eq!(told_by(&mut s, "function a:plain"), (1, 3));
    assert_eq!(n(&s), 3);
    ok(&mut s, "scoreboard players set n o 2");
    // What is left of a forked command goes with the first return.
    s.add_function("a:each", &format!("{ADD}\nexecute as @e[type=pig] run return 3\n{ADD}")).unwrap();
    assert_eq!(told_by(&mut s, "function a:each"), (1, 3));
    assert_eq!(n(&s), 3);
}

#[test]
fn a_tag_runs_its_functions_and_adds_up_what_they_return() {
    let mut s = world(&[("a:two", "return 2"), ("a:three", "return 3"), ("a:none", ADD)]);
    s.add_function_tag("a:all", &["a:two", "a:none", "a:two", "#a:inner"]);
    s.add_function_tag("a:inner", &["a:three"]);
    s.add_function_tag("a:empty", &[]);
    assert_eq!(told_by(&mut s, "function #a:all"), (1, 5));
    // With `return run` the first to return ends it.
    s.add_function("a:first", "return run function #a:all").unwrap();
    assert_eq!(told_by(&mut s, "function a:first"), (1, 2));
    assert_eq!(n(&s), 1);
    assert_eq!(run(&mut s, "function #a:empty"), failed("commands.function.scheduled.no_functions: #a:empty"));
    // `TagLoader.tryBuildTag` gives up a tag that lacks one of its functions or tags.
    s.add_function_tag("a:lacks", &["a:two", "a:gone"]);
    s.add_function_tag("a:outer", &["a:two", "#a:lacks"]);
    for tag in ["a:lacks", "a:outer"] {
        let none = failed(&format!("commands.function.scheduled.no_functions: #{tag}"));
        assert_eq!(run(&mut s, &format!("function #{tag}")), none);
    }
    // The game would know what the simulator was not given, so it says so.
    let (kind, _) = run(&mut s, "function a:unknown").unwrap();
    assert_eq!(kind, ErrorKind::Unsupported);
    assert!(s.notes().iter().any(|n| n.what.contains("`a:unknown`")));
}

#[test]
fn a_macro_fills_in_its_arguments() {
    let mut s = world(&[("a:m", "$scoreboard players add $(who) o $(by)\n$return $(by)")]);
    assert_eq!(told_by(&mut s, "function a:m {who:n,by:3b}"), (1, 3));
    assert_eq!(n(&s), 3);
    ok(&mut s, "data merge storage a:s {args:{who:n,by:4L},no:1}");
    ok(&mut s, "function a:m with storage a:s args");
    assert_eq!(n(&s), 7);
    let refused = failed("commands.function.error.argument_not_compound");
    assert_eq!(run(&mut s, "function a:m with storage a:s no"), refused);
    let why = |s: &mut Sim, command: &str| run(s, command).unwrap().1;
    let missing = "commands.function.instantiationFailure: a:m commands.function.error.missing_argument";
    assert_eq!(why(&mut s, "function a:m"), format!("{missing}s: a:m"));
    assert_eq!(told_by(&mut s, "function a:m"), (0, 0));
    assert_eq!(why(&mut s, "function a:m {who:n}"), format!("{missing}: a:m by"));
    assert!(why(&mut s, "function a:m {who:n,by:x}").contains("commands.function.error.parse: a:m"));
    assert_eq!(n(&s), 7);

    // `DecimalFormat("#")` leaves out the 0 before the point, and keeps 15 decimals.
    s.add_function("a:text", "$data modify storage a:s out set value \"$(v)\"").unwrap();
    for (given, text) in [
        ("0.5d", ".5"), ("-0.5d", "-.5"), ("0.0d", "0"), ("1.0f", "1"), ("0.1f", ".100000001490116"),
        ("123456.7d", "123456.7"), ("1.0E20d", "100000000000000000000"), ("1.0E-16d", "0"), ("7s", "7"), ("true", "1"),
        ("[1,2]", "[1,2]"),
    ] {
        ok(&mut s, &format!("function a:text {{v:{given}}}"));
        let Some(Nbt::Compound(m)) = s.command_storage("a:s") else { panic!() };
        assert_eq!(m["out"], Nbt::String(text.into()), "{given}");
    }
}

#[test]
fn a_function_with_a_wrong_line_is_not_added() {
    let mut s = sim();
    for (text, why) in [
        ("say hi\nsetblock", "Whilst parsing command on line 2"),
        ("/kill", "Unknown or invalid command '/kill' on line 1"),
        ("$kill", "No variables in macro"),
        ("$kill $(a", "Unterminated macro variable"),
        ("$kill $(a b)", "Invalid macro variable name 'a b'"),
        ("kill \\", "Line continuation at end of file"),
    ] {
        let error = s.add_function("a:b", text).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn a_condition_asks_what_functions_return() {
    let mut s = world(&[
        ("a:yes", "return 2"),
        ("a:no", "return 0"),
        ("a:none", ADD),
        ("a:pig", "return run execute if entity @s[tag=t]"),
    ]);
    let holds = |s: &mut Sim, test: &str| told_by(s, &format!("execute {test} run return 9")) == (1, 9);
    assert!(holds(&mut s, "if function a:yes") && !holds(&mut s, "unless function a:yes"));
    assert!(!holds(&mut s, "if function a:no") && holds(&mut s, "unless function a:no"));
    // One that returns nothing counts as 0.
    assert!(!holds(&mut s, "if function a:none") && holds(&mut s, "unless function a:none"));
    // Of a tag, the first to return decides.
    s.add_function_tag("a:both", &["a:none", "a:no", "a:yes"]);
    assert!(!holds(&mut s, "if function #a:both"));
    // Each source is asked by itself.
    for tag in ["t", "u", "t"] {
        ok(&mut s, &format!("summon pig 5 1 5 {{Tags:[{tag}]}}"));
    }
    ok(&mut s, "scoreboard players set n o 0");
    run(&mut s, &format!("execute as @e[type=pig] if function a:pig run {ADD}"));
    assert_eq!(n(&s), 2);
    // Every result is tested, and the source goes on once for each that passes.
    s.add_function("a:each", "execute as @e[type=pig] run return 1").unwrap();
    s.add_function("a:mixed", "execute as @e[type=pig,tag=t] run return 1\nreturn -2").unwrap();
    for (test, times) in [("if function a:each", 3), ("unless function a:each", 0), ("if function a:mixed", 2)] {
        ok(&mut s, "scoreboard players set n o 0");
        run(&mut s, &format!("execute {test} run {ADD}"));
        assert_eq!(n(&s), times, "{test}");
    }
    // It is a condition only, not a command.
    assert_eq!(run(&mut s, "execute if function a:yes").map(|e| e.0), Some(ErrorKind::Syntax));
}

#[test]
fn schedule_runs_functions_later() {
    let mut s = world(&[("a:one", ADD), ("a:ten", "scoreboard players add n o 10"), ("a:m", "$say $(x)")]);
    s.add_function_tag("a:all", &["a:one", "a:ten"]);
    let now = s.game_time() as i32;
    assert_eq!(told_by(&mut s, "schedule function a:one 3t"), (1, now + 3));
    s.run(2);
    assert_eq!(n(&s), 0);
    s.run(1);
    assert_eq!(n(&s), 1);
    s.run(5);
    assert_eq!(n(&s), 1);
    // It replaces what is scheduled unless it is to be appended.
    ok(&mut s, "schedule function a:one 1t");
    ok(&mut s, "schedule function a:one 2t append");
    ok(&mut s, "schedule function a:one 2t append");
    s.run(3);
    assert_eq!(n(&s), 3);
    ok(&mut s, "schedule function a:one 1t");
    ok(&mut s, "schedule function a:one 2t");
    s.run(3);
    assert_eq!(n(&s), 4);
    ok(&mut s, "schedule function #a:all 1t");
    s.run(1);
    assert_eq!(n(&s), 15);
    ok(&mut s, "schedule function a:one 5t");
    ok(&mut s, "schedule function a:one 6t append");
    assert_eq!(told_by(&mut s, "schedule clear a:one"), (1, 2));
    s.run(8);
    assert_eq!(n(&s), 15);
    assert_eq!(run(&mut s, "schedule clear a:one"), failed("commands.schedule.cleared.failure: a:one"));
    assert_eq!(run(&mut s, "schedule function a:one 0"), failed("commands.schedule.same_tick"));
    assert_eq!(run(&mut s, "schedule function a:m 1"), failed("commands.schedule.macro"));
}

#[test]
fn the_tags_tick_and_load_run_by_themselves() {
    let mut s = world(&[("a:one", ADD), ("a:ten", "scoreboard players add n o 10")]);
    s.add_function_tag("minecraft:tick", &["a:one"]);
    s.add_function_tag("minecraft:load", &["a:ten"]);
    s.run(3);
    assert_eq!(n(&s), 13);
}

#[test]
fn functions_stop_at_the_most_commands() {
    let mut s = world(&[("a:loop", &format!("{ADD}\nfunction a:loop"))]);
    ok(&mut s, "gamerule max_command_sequence_length 10");
    ok(&mut s, "function a:loop");
    // Each round costs one for the call and one for the line.
    assert_eq!(n(&s), 5);
}

/// An exception that is no `CommandSyntaxException` leaves `runCommandQueue`, with all it holds.
#[test]
fn a_crash_ends_all_that_is_queued() {
    let table = r#"{pools:[{rolls:1,entries:[{type:"item",name:"stone"}]}]}"#;
    let crash = format!("execute store success score n o run loot replace block 3 1 3 container.26 2 loot {table}");
    let mut s = world(&[("a:crash", &format!("{ADD}\n{ADD}\n{crash}\n{ADD}"))]);
    put(&mut s, (3, 1, 3), "chest");
    assert_eq!(run(&mut s, "function a:crash"), failed("command.failed"));
    assert_eq!(n(&s), 2);
}

#[test]
fn asking_for_the_last_output_is_noted() {
    let mut s = sim();
    put(&mut s, (3, 1, 3), "command_block");
    run(&mut s, "data get block 3 1 3 LastOutput");
    assert!(s.notes().iter().any(|n| n.what.contains("LastOutput")));
}
