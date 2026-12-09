# Contributing

## Commits

Commit straight to `main`, one small concern per commit. Never push without being asked.

```
<type>(<scope>): <description>
```

One line, imperative, lower case, no full stop, at most 72 characters. No body, no footers.

| Type | For |
| --- | --- |
| feat | something an agent can now do or see |
| fix | something that was wrong and now isn't |
| perf | the same result, faster or lighter |
| refactor | the same behaviour, better code |
| test | tests only |
| docs | docs and comments only |
| build | dependencies, toolchains |
| chore | anything else that ships nothing |

| Scope | Covers |
| --- | --- |
| core | `crates/core`: positions, block states, volumes |
| schematic | `crates/schematic`: file formats |
| sim | `crates/sim`: the fast simulator |
| real | `crates/real`: profiles, game servers, the mod client |
| bench | `crates/bench`: backends, scenarios, analysis |
| mcp | `crates/rdk`: the MCP server and command line |
| mod | `mod/`: the in-game mod |
| profiles | `profiles/` |
| repo | the root and `docs/` |

## Checks

`cargo test` for anything in `crates/`. A change to the simulator also runs the conformance suite against the real game (`rdk conform`), and the result goes in the commit description when it changes.

## Comments

The code says what; a comment says what the code cannot: why, what must stay true, a number the code rests on.

- `///` documents a declaration in one summary sentence, then a short paragraph only when needed. `//` explains a step, on the line above it.
- Complete sentences, present tense, full stop. British spelling. ASCII only.
- No history, no quotes, no TODO, no commented-out code. Three lines is usual; six is a lot.
- Behaviour copied from the game names the game's method: `Mirrors RedstoneWireBlock.updatePowerStrength.`

## Docs

`README.md` and `docs/` are read by agents. Keep them short and exact; say each thing once and link to it elsewhere.
