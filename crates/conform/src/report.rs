//! What a scenario measured on one side, and how two sides compare.
//!
//! A row is exact unless chance decides it: then many draws are compared as a distribution, at a
//! level where two runs of the same game differ about once in ten thousand rows.

use crate::Event;
use std::collections::BTreeMap;
use std::fmt;

/// How many standard errors two means, and how far beyond chance two distributions, may differ.
const LIMIT: f64 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// The same on both sides.
    Exact(String),
    /// Where something was tick by tick, `None` where it was gone, to within a millionth of a block.
    Track(Vec<Option<[f64; 3]>>),
    /// The same block changes in the same order.
    Events(Vec<Event>),
    /// Draws of a number, compared by their mean and by their distribution.
    Sample(Vec<f64>),
    /// How often each of several things came, compared by their shares.
    Counts(BTreeMap<String, u32>),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub what: String,
    pub value: Value,
}

/// The rows of one run.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub rows: Vec<Row>,
}

impl Report {
    fn push(&mut self, what: impl Into<String>, value: Value) {
        self.rows.push(Row { what: what.into(), value });
    }

    pub fn exact(&mut self, what: impl Into<String>, v: impl fmt::Debug) {
        self.push(what, Value::Exact(format!("{v:?}")));
    }

    pub fn track(&mut self, what: impl Into<String>, v: Vec<Option<[f64; 3]>>) {
        self.push(what, Value::Track(v));
    }

    pub fn events(&mut self, what: impl Into<String>, v: Vec<Event>) {
        self.push(what, Value::Events(v));
    }

    pub fn sample(&mut self, what: impl Into<String>, v: Vec<f64>) {
        self.push(what, Value::Sample(v));
    }

    pub fn counts(&mut self, what: impl Into<String>, v: BTreeMap<String, u32>) {
        self.push(what, Value::Counts(v));
    }
}

/// One row of a comparison.
#[derive(Clone, Debug)]
pub struct Line {
    pub what: String,
    pub same: bool,
    pub detail: String,
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} {}: {}", if self.same { "AGREE   " } else { "DISAGREE" }, self.what, self.detail)
    }
}

/// Every row of either side, matched by name in order. A row only one side has disagrees.
pub fn compare(game: &Report, sim: &Report) -> Vec<Line> {
    let mut left: Vec<&Row> = sim.rows.iter().collect();
    let mut out = Vec::new();
    for g in &game.rows {
        let (same, detail) = match left.iter().position(|s| s.what == g.what) {
            Some(i) => judge(&g.value, &left.remove(i).value),
            None => (false, "the simulator has no such row".to_string()),
        };
        out.push(Line { what: g.what.clone(), same, detail });
    }
    out.extend(left.iter().map(|s| Line {
        what: s.what.clone(),
        same: false,
        detail: "the game has no such row".to_string(),
    }));
    out
}

fn judge(game: &Value, sim: &Value) -> (bool, String) {
    match (game, sim) {
        (Value::Exact(g), Value::Exact(s)) if g == s => (true, g.clone()),
        (Value::Exact(g), Value::Exact(s)) => (false, format!("game {g}, simulator {s}")),
        (Value::Track(g), Value::Track(s)) => track(g, s),
        (Value::Events(g), Value::Events(s)) => match crate::compare(g, s) {
            None => (true, format!("{} changes", g.len())),
            Some(m) => (false, m.to_string()),
        },
        (Value::Sample(g), Value::Sample(s)) => sample(g, s),
        (Value::Counts(g), Value::Counts(s)) => counts(g, s),
        _ => (false, "the two sides measured different kinds of thing".to_string()),
    }
}

fn track(g: &[Option<[f64; 3]>], s: &[Option<[f64; 3]>]) -> (bool, String) {
    let near = |a: &Option<[f64; 3]>, b: &Option<[f64; 3]>| match (a, b) {
        (Some(a), Some(b)) => (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6),
        (a, b) => a.is_none() && b.is_none(),
    };
    let first = g.iter().zip(s).position(|(a, b)| !near(a, b));
    match first {
        Some(i) => (false, format!("part at sample {}: game {:?}, simulator {:?}", i + 1, g[i], s[i])),
        None if g.len() != s.len() => (false, format!("game has {} samples, simulator {}", g.len(), s.len())),
        None => (true, format!("{} samples, ending at {:?}", g.len(), g.last().copied().flatten())),
    }
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

fn sample(g: &[f64], s: &[f64]) -> (bool, String) {
    if g.is_empty() || s.is_empty() {
        return (g.len() == s.len(), format!("game has {} draws, simulator {}", g.len(), s.len()));
    }
    let (n, m) = (g.len() as f64, s.len() as f64);
    let (a, b) = (mean(g), mean(s));
    let spread = |v: &[f64], a: f64| v.iter().map(|x| (x - a).powi(2)).sum::<f64>() / (v.len() as f64 - 1.0).max(1.0);
    let error = (spread(g, a) / n + spread(s, b) / m).sqrt();
    // Two-sample Kolmogorov-Smirnov: the most the shares below any value differ by.
    let below = |v: &[f64], x: f64| v.iter().filter(|y| **y <= x).count() as f64 / v.len() as f64;
    let gap = g.iter().chain(s).map(|&x| (below(g, x) - below(s, x)).abs()).fold(0.0, f64::max);
    let allowed = 2.2 * ((n + m) / (n * m)).sqrt();
    let same = (a - b).abs() <= LIMIT * error + 1e-9 && gap <= allowed;
    (
        same,
        format!(
            "game mean {a:.3} of {n}, simulator {b:.3} of {m}, distributions {gap:.2} apart (allowed {allowed:.2})"
        ),
    )
}

fn counts(g: &BTreeMap<String, u32>, s: &BTreeMap<String, u32>) -> (bool, String) {
    let total = |v: &BTreeMap<String, u32>| v.values().sum::<u32>() as f64;
    let (n, m) = (total(g), total(s));
    let shown = format!("game {g:?}, simulator {s:?}");
    if n == 0.0 || m == 0.0 {
        return (n == m, shown);
    }
    let mut keys: Vec<&String> = g.keys().chain(s.keys()).collect();
    keys.sort();
    keys.dedup();
    // Chi-squared over the kinds; those too rare for it are taken together.
    let (mut cells, mut rare) = (Vec::new(), (0.0, 0.0));
    for k in keys {
        let (a, b) = (g.get(k).copied().unwrap_or(0) as f64, s.get(k).copied().unwrap_or(0) as f64);
        if (a + b) * n.min(m) / (n + m) < 4.0 {
            rare = (rare.0 + a, rare.1 + b);
        } else {
            cells.push((a, b));
        }
    }
    if rare != (0.0, 0.0) {
        cells.push(rare);
    }
    let chi: f64 = cells
        .iter()
        .map(|&(a, b)| {
            let (x, y) = ((a + b) * n / (n + m), (a + b) * m / (n + m));
            (a - x).powi(2) / x + (b - y).powi(2) / y
        })
        .sum();
    let free = cells.len() as f64 - 1.0;
    // Wilson and Hilferty's approximation turns the sum into standard errors.
    let z =
        if free < 1.0 { 0.0 } else { ((chi / free).cbrt() - (1.0 - 2.0 / (9.0 * free))) / (2.0 / (9.0 * free)).sqrt() };
    (z <= LIMIT, format!("{shown}, {z:.1} standard errors apart"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(v: &[(&str, u32)]) -> BTreeMap<String, u32> {
        v.iter().map(|(k, n)| (k.to_string(), *n)).collect()
    }

    #[test]
    fn distributions_are_told_apart_only_beyond_chance() {
        let even: Vec<f64> = (0..200).map(|i| (i % 20) as f64).collect();
        let near: Vec<f64> = (0..150).map(|i| ((i * 7) % 20) as f64).collect();
        let off: Vec<f64> = even.iter().map(|x| x + 4.0).collect();
        // The same mean, all in the middle.
        let narrow = vec![9.5; 200];
        assert!(sample(&even, &near).0);
        assert!(!sample(&even, &off).0);
        assert!(!sample(&even, &narrow).0);
        assert!(!sample(&even, &[]).0 && sample(&[], &[]).0);
    }

    #[test]
    fn shares_are_told_apart_only_beyond_chance() {
        let a = counted(&[("zombie", 100), ("creeper", 100), ("witch", 5)]);
        assert!(counts(&a, &counted(&[("zombie", 55), ("creeper", 45), ("witch", 2)])).0);
        assert!(!counts(&a, &counted(&[("zombie", 160), ("creeper", 40), ("witch", 5)])).0);
        assert!(!counts(&a, &counted(&[("zombie", 100), ("creeper", 100), ("husk", 60)])).0);
    }

    #[test]
    fn a_row_only_one_side_has_disagrees() {
        let (mut a, mut b) = (Report::default(), Report::default());
        a.exact("x", 1);
        a.track("t", vec![Some([0.0; 3]), None]);
        b.track("t", vec![Some([0.0; 3]), Some([0.0; 3])]);
        b.exact("y", 1);
        let same: Vec<bool> = compare(&a, &b).iter().map(|l| l.same).collect();
        assert_eq!(same, [false, false, false]);
        assert!(compare(&a, &a).iter().all(|l| l.same));
    }
}
