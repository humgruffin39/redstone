use super::{Tool, area, boolean, integer, object, parse, string};
use crate::app::App;
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use rdk_core::{Area, Pos, StatePattern};
use rdk_sim::{Change, Via, describe};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub const TOOL: Tool = Tool {
    name: "trace",
    title: "Changes and causes",
    description: "Lists the block changes of a world, oldest first: number, tick, the phase of the tick it came in, place and \
        what changed. Filters can be combined. `by_block` gives one line per block in place of that, with only the \
        value each tick left it with: `4 65 0 redstone_lamp lit: t204 true, t308 false`. That is short, and best for timing. With `why`, tells instead what led to one change, step by step back to the action \
        that began it.",
    schema,
    reads: true,
    run,
};

const PHASES: [&str; 8] =
    ["action", "tick", "block_tick", "fluid_tick", "random_tick", "block_event", "entity", "block_entity"];

fn schema() -> Value {
    object(
        &["world"],
        json!({
            "world": string("the world's name"),
            "in": area("only changes here"),
            "block": string("only changes from or to this block pattern, such as repeater or observer[powered=true]"),
            "phase": { "type": "string", "enum": PHASES },
            "ticks": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2, "description": "first and last tick" },
            "by_block": boolean("a line for each block, with the ticks and the new values"),
            "why": integer("the number of a change"),
            "why_at": super::pos("in place of `why`: the last change of this block"),
            "depth": integer("how many steps of causes to tell; 12 by default"),
            "limit": integer("how many changes to list; 50 by default (300 with `by_block`), 1000 at most"),
            "offset": integer("the number of the change to begin with")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    world: String,
    #[serde(rename = "in")]
    area: Option<Area>,
    block: Option<String>,
    phase: Option<String>,
    ticks: Option<[u64; 2]>,
    #[serde(default)]
    by_block: bool,
    why: Option<usize>,
    why_at: Option<Pos>,
    depth: Option<usize>,
    limit: Option<usize>,
    offset: Option<usize>,
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let b = app.bench(&a.world)?;
    let sim = b.sim();
    let data = sim.data();
    if a.why.is_some() || a.why_at.is_some() {
        let (number, change) = match (a.why, a.why_at) {
            (Some(n), _) => (
                n,
                b.log.get(n).with_context(|| {
                    format!("no change #{n}: there are #{} to #{}", b.log.dropped, b.log.end().saturating_sub(1))
                })?,
            ),
            (None, Some(p)) => {
                let last = b.log.since(0).filter(|(_, c)| c.pos == p).last();
                last.with_context(|| format!("{p} never changed"))?
            }
            _ => unreachable!("one of them is there"),
        };
        let depth = a.depth.unwrap_or(12).clamp(1, 200);
        let chain = change.cause.map(|id| sim.why_upto(id, depth + 1)).unwrap_or_default();
        if chain.is_empty() {
            bail!(
                "#{number} is known, but its causes were thrown away to save memory; run less at a time, or from a later save"
            );
        }
        let more = chain.len() > depth;
        let through = |v| chain.iter().take(depth).any(|s| s.via == v);
        let mut out = format!("#{number}\n{}", describe(&chain[..chain.len().min(depth)]).trim_end());
        if more {
            out += &format!("\nask with a `depth` above {depth} for more");
        }
        if through(Via::BlockEntity) || through(Via::Entity) {
            out += "\na chain goes from the tick of an entity or a block entity to what made it: what moved it or let it act \
                now, such as items or a lock, is in the changes before that tick";
        }
        return Ok(out);
    }
    let want = a.block.as_deref().map(StatePattern::parse).transpose()?;
    if let Some(w) = &want {
        data.id_of(&w.0)?;
    }
    if let Some([first, last]) = a.ticks.filter(|[first, last]| first > last) {
        bail!("`ticks` are the first and the last: {first} comes after {last}");
    }
    if let Some(p) = a.phase.as_deref().filter(|p| !PHASES.contains(p)) {
        bail!("there is no phase `{p}`, but {}", PHASES.join(", "));
    }
    if b.log.end() == 0 {
        return Ok("nothing changed yet".into());
    }
    let mut known = HashMap::new();
    let mut fits = |id| {
        let Some(w) = &want else { return true };
        *known.entry(id).or_insert_with(|| w.matches(&data.to_state(id)))
    };
    let (limit, offset) = (a.limit.unwrap_or(if a.by_block { 300 } else { 50 }).clamp(1, 1000), a.offset.unwrap_or(0));
    let mut found = b.log.since(offset).filter(|(_, c): &(usize, &Change)| {
        a.area.is_none_or(|x| x.contains(c.pos))
            && a.phase.as_ref().is_none_or(|p| p == c.phase.name())
            && a.ticks.is_none_or(|[lo, hi]| (lo..=hi).contains(&c.tick))
            && (fits(c.from) || fits(c.to))
    });
    let shown: Vec<(usize, &Change)> = found.by_ref().take(limit).collect();
    let gathered = by_block(data, shown.iter().map(|(_, c)| *c));
    let hint = Some(gathered.len()).filter(|n| !a.by_block && shown.len() >= 30 && n * 3 < shown.len());
    let mut lines = match a.by_block {
        true => gathered,
        false => shown.iter().map(|(n, c)| show::change(data, *n, c)).collect(),
    };
    if lines.is_empty() {
        return Ok(format!("no such changes among #{} to #{}", offset.max(b.log.dropped), b.log.end() - 1));
    }
    if let Some((next, _)) = found.next() {
        let left = found.count() + 1;
        lines.push(format!("{left} more; go on with offset {next}"));
    }
    if let Some(n) = hint {
        lines.push(format!("`by_block` tells the same in {n} lines"));
    }
    if offset < b.log.dropped {
        lines.push(format!("the first {} changes were thrown away to save memory", b.log.dropped));
    }
    Ok(lines.join("\n"))
}

/// One block and one thing about it that changed.
struct Series {
    head: String,
    /// The value each tick left it with.
    values: Vec<(u64, String)>,
}

/// The changes gathered by block and by what of it changed, in the order these first come.
fn by_block<'a>(data: &GameData, changes: impl Iterator<Item = &'a Change>) -> Vec<String> {
    let mut all: Vec<Series> = Vec::new();
    let mut known: HashMap<(Pos, String), usize> = HashMap::new();
    for c in changes {
        let (from, to) = (data.to_state(c.from), data.to_state(c.to));
        let (what, now) = if from.name != to.name {
            ("block".to_string(), show::state(data, c.to))
        } else {
            let new = to.props.iter().filter(|(k, v)| from.get(k) != Some(v));
            let (keys, mut values): (Vec<&str>, Vec<&str>) = new.map(|(k, v)| (k.as_str(), v.as_str())).unzip();
            if values.iter().all(|v| *v == values[0]) {
                values.truncate(1);
            }
            (format!("{} {}", to.short_name(), keys.join(",")), values.join(","))
        };
        let i = *known.entry((c.pos, what)).or_insert_with_key(|(p, what)| {
            all.push(Series { head: format!("{p} {what}"), values: Vec::new() });
            all.len() - 1
        });
        match all[i].values.last_mut() {
            Some((t, v)) if *t == c.tick => *v = now,
            _ => all[i].values.push((c.tick, now)),
        }
    }
    let line = |s: Series| {
        let values: Vec<String> = s.values.iter().map(|(t, v)| format!("t{t} {v}")).collect();
        format!("{}: {}", s.head, values.join(", "))
    };
    all.into_iter().map(line).collect()
}
