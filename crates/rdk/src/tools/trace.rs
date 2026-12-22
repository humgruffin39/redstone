use super::{Tool, area, integer, object, parse, string};
use crate::app::App;
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_core::{Area, Pos, StatePattern};
use rdk_sim::{Change, describe};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub const TOOL: Tool = Tool {
    name: "trace",
    title: "Changes and causes",
    description: "Lists the block changes of a world, oldest first: number, tick, the phase of the tick it came in, place and \
        what changed. Filters can be combined. With `why`, tells instead what led to one change, step by step back to the action \
        that began it.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    object(
        &["world"],
        json!({
            "world": string("the world's name"),
            "in": area("only changes here"),
            "block": string("only changes from or to this block pattern, such as repeater or observer[powered=true]"),
            "phase": { "type": "string", "enum": [
                "action", "tick", "block_tick", "fluid_tick", "random_tick", "block_event", "entity", "block_entity"
            ] },
            "ticks": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2, "description": "first and last tick" },
            "why": integer("the number of a change"),
            "why_at": super::pos("in place of `why`: the last change of this block"),
            "depth": integer("how many steps of causes to tell; 12 by default"),
            "limit": integer("how many changes to list; 50 by default, 1000 at most"),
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
        let mut out = format!("#{number}\n{}", describe(&chain[..chain.len().min(depth)]).trim_end());
        if more {
            out += &format!("\n... it goes further back; ask with a `depth` above {depth}");
        } else if b.log.forgot {
            out += "\nolder causes were thrown away to save memory, so the chain may begin earlier";
        }
        return Ok(out);
    }
    let want = a.block.as_deref().map(StatePattern::parse).transpose()?;
    if let Some(w) = &want
        && data.block_index(&w.0.name).is_none()
    {
        bail!("there is no block `{}`", w.0.short_name());
    }
    let mut known = HashMap::new();
    let mut fits = |id| {
        let Some(w) = &want else { return true };
        *known.entry(id).or_insert_with(|| w.matches(&data.to_state(id)))
    };
    let (limit, offset) = (a.limit.unwrap_or(50).clamp(1, 1000), a.offset.unwrap_or(0));
    let mut found = b.log.since(offset).filter(|(_, c): &(usize, &Change)| {
        a.area.is_none_or(|x| x.contains(c.pos))
            && a.phase.as_ref().is_none_or(|p| p == c.phase.name())
            && a.ticks.is_none_or(|[lo, hi]| (lo..=hi).contains(&c.tick))
            && (fits(c.from) || fits(c.to))
    });
    let mut lines: Vec<String> = found.by_ref().take(limit).map(|(n, c)| show::change(data, n, c)).collect();
    if lines.is_empty() {
        return Ok(format!("no such changes among #{} to #{}", offset.max(b.log.dropped), b.log.end()));
    }
    if let Some((next, _)) = found.next() {
        let left = found.count() + 1;
        lines.push(format!("{left} more; go on with offset {next}"));
    }
    if offset < b.log.dropped {
        lines.push(format!("the first {} changes were thrown away to save memory", b.log.dropped));
    }
    Ok(lines.join("\n"))
}
