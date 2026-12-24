# Contributing

## Commits

One small concern per commit, straight to `main`. One line, no body, no footers:

```
<type>(<scope>): <description>
```

Imperative, lower case, no full stop, at most 72 characters.

- Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs` (comments too), `build`, `chore`.
- Scopes: the crate without `rdk-` (`mcp` for `crates/rdk`), or `mod`, `corpus`, `profiles`, `repo`.

## Tests

`cargo test`. A change to the simulator is also compared with the real game: `cargo test -p rdk-conform --test live -- --ignored --test-threads=1`.

## Comments

Only what the code cannot say: why it is so, what must stay true, where a number comes from. If reading the code tells it, leave it out.

One short sentence, three lines at most. British spelling, ASCII. No history, quotes, names or TODO.
