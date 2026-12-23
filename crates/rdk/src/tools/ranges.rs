//! Many cases in few words: which values they have in common, as ranges, and what they came to.

use super::act::Axis;
use crate::show;
use serde_json::Value;
use std::collections::BTreeMap;

/// The most boxes of values one line names.
const MOST_BOXES: usize = 8;

/// The most different things told of the cases that pass before the numbers in them are joined.
const MOST_ALIKE: usize = 12;

/// The first and the last place on each axis.
type Part = Vec<(usize, usize)>;

/// A case that ran, by its place among all rounds.
#[derive(Default)]
pub struct Row {
    pub good: bool,
    /// Whether what is asked held before anything was done.
    pub held: bool,
    /// Whether the time was up before it came to an end.
    pub undone: bool,
    pub lines: Vec<String>,
    /// What is told of the first of several like it only.
    pub detail: Vec<String>,
}

impl Row {
    pub fn word(&self) -> &'static str {
        if self.undone {
            return "NOT RUN";
        }
        match (self.good, self.held) {
            (false, _) => "FAIL",
            (true, true) => "HELD",
            (true, false) => "PASS",
        }
    }
}

/// What the cases of one `with` came to, those alike together; `rows` go with the last axis fastest.
pub fn grouped(axes: &[Axis], rows: &[Row]) -> Vec<String> {
    let blank = |r: &Row| r.lines.iter().map(|l| pieces(l).0.join("#")).collect::<Vec<_>>().join("\n");
    let exact: std::collections::BTreeSet<&[String]> = rows.iter().filter(|r| r.good).map(|r| &r.lines[..]).collect();
    let fine = exact.len() <= MOST_ALIKE;
    let mut groups: BTreeMap<(bool, bool, bool, String), Vec<usize>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        let key = if r.good && fine { r.lines.join("\n") } else { blank(r) };
        groups.entry((r.undone, r.good, r.held, key)).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
    groups.sort_by_key(|g| g[0]);
    let mut out = Vec::new();
    for all in groups {
        let first = &rows[all[0]];
        let word = first.word();
        let head = format!("  {word} {}", places(axes, &all));
        let mut lines: Vec<String> = (0..first.lines.len())
            .map(|k| joined(&all.iter().map(|i| rows[*i].lines[k].as_str()).collect::<Vec<_>>()))
            .collect();
        if let Some(i) = all.iter().find(|i| !rows[**i].detail.is_empty()) {
            if all.len() > 1 {
                lines.push(format!("of {}:", told(axes, &spot(axes, *i))));
            }
            lines.extend(rows[*i].detail.iter().cloned());
        }
        if let [] | [_] = lines[..] {
            out.push(head + &lines.first().map_or(String::new(), |l| format!(": {l}")));
        } else {
            out.push(head);
            out.extend(lines.iter().map(|l| format!("    {l}")));
        }
    }
    out
}

/// The values of one round.
pub fn at(axes: &[Axis], i: usize) -> String {
    told(axes, &spot(axes, i))
}

fn spot(axes: &[Axis], mut i: usize) -> Part {
    let mut out: Part = axes
        .iter()
        .rev()
        .map(|a| {
            let k = i % a.len();
            i /= a.len();
            (k, k)
        })
        .collect();
    out.reverse();
    out
}

/// The values of the rounds `all`, which go up.
fn places(axes: &[Axis], all: &[usize]) -> String {
    let mut boxes = boxes(axes, all);
    if let [one] = &boxes[..] {
        return if all.len() == 1 { told(axes, one) } else { format!("{} ({} cases)", told(axes, one), all.len()) };
    }
    let within =
        boxes.iter().cloned().reduce(|a, b| a.iter().zip(&b).map(|(a, b)| (a.0.min(b.0), a.1.max(b.1))).collect());
    let count = boxes.len();
    boxes.sort_by_key(|b| std::cmp::Reverse(size(b)));
    let some: Vec<String> = boxes.iter().take(MOST_BOXES).map(|b| told(axes, b)).collect();
    let more = if count > MOST_BOXES { format!("; and {} smaller", count - MOST_BOXES) } else { String::new() };
    let within = within.map_or(String::new(), |w| told(axes, &w));
    format!("{} cases within {within}, in {count} ranges: {}{more}", all.len(), some.join("; "))
}

fn size(b: &Part) -> usize {
    b.iter().map(|(a, z)| z - a + 1).product()
}

/// Boxes that hold `all` and nothing else, each as large as it gets from its first corner.
fn boxes(axes: &[Axis], all: &[usize]) -> Vec<Part> {
    let mut left = vec![false; axes.iter().map(|a| a.len()).product()];
    all.iter().for_each(|i| left[*i] = true);
    let mut out = Vec::new();
    for i in all {
        if !left[*i] {
            continue;
        }
        let from = spot(axes, *i);
        let grown = |order: &mut dyn Iterator<Item = usize>| {
            let mut b = from.clone();
            for a in order {
                while b[a].1 + 1 < axes[a].len() {
                    let mut side = b.clone();
                    side[a] = (b[a].1 + 1, b[a].1 + 1);
                    if !inside(axes, &side).all(|i| left[i]) {
                        break;
                    }
                    b[a].1 += 1;
                }
            }
            b
        };
        let (a, b) = (grown(&mut (0..axes.len())), grown(&mut (0..axes.len()).rev()));
        let best = if size(&b) > size(&a) { b } else { a };
        inside(axes, &best).for_each(|i| left[i] = false);
        out.push(best);
    }
    out
}

/// The rounds in a box.
fn inside<'a>(axes: &'a [Axis], b: &'a Part) -> impl Iterator<Item = usize> + 'a {
    (0..size(b)).map(move |mut n| {
        let (mut at, mut step) = (0, 1);
        for (a, (from, to)) in axes.iter().zip(b).rev() {
            let long = to - from + 1;
            at += (from + n % long) * step;
            n /= long;
            step *= a.len();
        }
        at
    })
}

/// A box in words: `k=1356..1374, gap=26..56`.
fn told(axes: &[Axis], b: &Part) -> String {
    let mut out = Vec::new();
    for (axis, (from, to)) in axes.iter().zip(b) {
        for (n, (name, _)) in axis[0].iter().enumerate() {
            let values: Vec<&Value> = axis[*from..=*to].iter().map(|round| &round[n].1).collect();
            out.push(format!("{name}={}", span(&values)));
        }
    }
    out.join(", ")
}

fn span(values: &[&Value]) -> String {
    let word = |v: &Value| show::cut(&v.as_str().map_or_else(|| v.to_string(), str::to_string), 60);
    let (first, last) = (values[0], values[values.len() - 1]);
    if values.iter().all(|v| *v == first) {
        return word(first);
    }
    let numbers: Option<Vec<i64>> = values.iter().map(|v| v.as_i64()).collect();
    let step = numbers.and_then(|n| {
        let step = n[1].checked_sub(n[0])?;
        n.windows(2).all(|w| w[1].checked_sub(w[0]) == Some(step)).then_some(step)
    });
    match step {
        Some(1 | -1) => format!("{first}..{last}"),
        Some(by) if values.len() > 2 => format!("{first}..{last} by {by}"),
        _ if values.len() <= 4 => values.iter().map(|v| word(v)).collect::<Vec<_>>().join("|"),
        _ => format!("{}..{} ({} values)", word(first), word(last), values.len()),
    }
}

/// The text between the numbers of a line, and the numbers.
fn pieces(line: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut text, mut numbers, mut from, mut i) = (Vec::new(), Vec::new(), 0, 0);
    let b = line.as_bytes();
    let digits = |i: usize| b.iter().skip(i).take_while(|c| c.is_ascii_digit()).count();
    while i < b.len() {
        let minus = b[i] == b'-' && (i == 0 || !b[i - 1].is_ascii_alphanumeric());
        let mut end = i + minus as usize;
        let whole = digits(end);
        if whole == 0 {
            i += 1;
            continue;
        }
        end += whole;
        if b.get(end) == Some(&b'.') && digits(end + 1) > 0 {
            end += 1 + digits(end + 1);
        }
        text.push(&line[from..i]);
        numbers.push(&line[i..end]);
        (from, i) = (end, end);
    }
    text.push(&line[from..]);
    (text, numbers)
}

/// Lines that differ in their numbers only as one, with the least and the most of each.
fn joined(lines: &[&str]) -> String {
    let (text, first) = pieces(lines[0]);
    let value = |n: &str| n.parse::<f64>().unwrap_or(0.0);
    let mut spans: Vec<(&str, &str)> = first.iter().map(|n| (*n, *n)).collect();
    for l in &lines[1..] {
        for (s, n) in spans.iter_mut().zip(pieces(l).1) {
            if value(n) < value(s.0) {
                s.0 = n;
            }
            if value(n) > value(s.1) {
                s.1 = n;
            }
        }
    }
    let numbers = spans.iter().map(|(a, z)| if a == z { a.to_string() } else { format!("{a}..{z}") });
    text.iter().map(|t| t.to_string()).zip(numbers.chain([String::new()])).map(|(t, n)| t + &n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn axis(name: &str, values: Vec<Value>) -> Axis {
        values.into_iter().map(|v| vec![(name.to_string(), v)]).collect()
    }

    fn numbers(name: &str, values: impl Iterator<Item = i64>) -> Axis {
        axis(name, values.map(Value::from).collect())
    }

    fn rows(axes: &[Axis], fails: impl Fn(i64, i64) -> bool) -> Vec<String> {
        let value = |a: usize, k: usize| axes[a][k][0].1.as_i64().unwrap();
        let rows: Vec<Row> = (0..axes[0].len() * axes[1].len())
            .map(|i| {
                let s = spot(axes, i);
                let (a, b) = (value(0, s[0].0), value(1, s[1].0));
                let good = !fails(a, b);
                let lines = vec![if good { "met".into() } else { format!("not by t+{b}: 4 -65 0 is off") }];
                Row { good, lines, ..Row::default() }
            })
            .collect();
        grouped(axes, &rows)
    }

    #[test]
    fn cases_that_fail_are_told_as_ranges() {
        let axes = [numbers("k", 1340..=1390), numbers("gap", (20..=60).step_by(2))];
        let told = rows(&axes, |k, gap| (1356..=1374).contains(&k) && (26..=56).contains(&gap));
        let fails = "  FAIL k=1356..1374, gap=26..56 by 2 (304 cases): not by t+26..56: 4 -65 0 is off";
        assert!(told.contains(&fails.to_string()), "{told:?}");
        assert!(
            told[0].starts_with("  PASS 767 cases within k=1340..1390, gap=20..60 by 2, in 4 ranges: "),
            "{told:?}"
        );
        assert_eq!(told.len(), 2);
    }

    #[test]
    fn ranges_hold_each_case_once() {
        let axes = [numbers("a", 0..9), numbers("b", 0..7), numbers("c", 0..5)];
        let all: Vec<usize> = (0..9 * 7 * 5).filter(|i| i * i % 11 < 6).collect();
        let mut held: Vec<usize> =
            boxes(&axes, &all).iter().flat_map(|b| inside(&axes, b).collect::<Vec<_>>()).collect();
        held.sort();
        assert_eq!(held, all);
        // What fails along a slope is told by its largest parts and all it lies within.
        let axes = [numbers("a", 0..40), numbers("b", 0..40)];
        let told = rows(&axes, |a, b| a + b > 60);
        assert!(told[1].starts_with("  FAIL 171 cases within a=22..39, b=22..39, in "), "{told:?}");
        assert!(told[1].contains(" smaller: not by t+22..39: ") && told[1].len() < 400, "{told:?}");
    }

    #[test]
    fn values_and_numbers_are_told_short() {
        let of = |v: Value| span(&v.as_array().unwrap().iter().collect::<Vec<_>>());
        assert_eq!(of(json!([3, 3, 3])), "3");
        assert_eq!(of(json!([9, 8, 7])), "9..7");
        assert_eq!(of(json!([1, 5])), "1|5");
        assert_eq!(of(json!([[0, 1, 2], "a"])), "[0,1,2]|a");
        assert_eq!(of(json!([1, 5, 6, 9, 20])), "1..20 (5 values)");
        assert_eq!(joined(&["at -3 x-2 t+9", "at 4 x-2 t+7"]), "at -3..4 x-2 t+7..9");
        assert_eq!(joined(&["health 1.500", "health 20"]), "health 1.500..20");
        assert_eq!(pieces("é-- 12-a").0, ["é-- ", "-a"]);
    }
}
