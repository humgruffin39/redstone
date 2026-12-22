//! `ComponentSerialization` and `ComponentUtils.resolve`: whether a value is a text, and the errors
//! that putting in its selectors and scores can give. What it says is only shown.

use super::args::Value;
use super::reader::{CommandError, ErrorKind, Parsed, Reader};
use super::scoreboard::COLOURS;
use super::selector::Selector;
use super::source::Source;
use super::tree::Context;
use crate::Sim;
use crate::load::Map;
use rdk_core::nbt::Nbt;

/// The kinds of contents in the order they are tried, by the field that holds each.
const CONTENTS: &[(&str, &str)] = &[
    ("text", "text"),
    ("translatable", "translate"),
    ("keybind", "keybind"),
    ("score", "score"),
    ("selector", "selector"),
    ("nbt", "nbt"),
    ("object", "object"),
];

fn is_string(v: Option<&Nbt>) -> bool {
    matches!(v, Some(Nbt::String(_)))
}

fn is_number(v: &Nbt) -> bool {
    matches!(v, Nbt::Byte(_) | Nbt::Short(_) | Nbt::Int(_) | Nbt::Long(_) | Nbt::Float(_) | Nbt::Double(_))
}

/// `EntitySelector.COMPILABLE_CODEC`: a selector, or a player's name or UUID. What the simulator
/// cannot follow is an error of its own.
fn selector(sim: &Sim, v: Option<&Nbt>) -> Parsed<Option<Selector>> {
    let Some(Nbt::String(text)) = v else { return Ok(None) };
    let mut r = Reader::new(text);
    match Selector::parse(sim, &mut r) {
        Ok(s) if r.peek().is_none() => Ok(Some(s)),
        Err(e) if e.kind == ErrorKind::Unsupported => Err(e),
        _ => Ok(None),
    }
}

/// The field that holds a text's contents.
fn contents(sim: &Sim, m: &Map) -> Parsed<Option<&'static str>> {
    let kinds: Vec<&(&str, &str)> = match m.get("type") {
        Some(Nbt::String(kind)) => CONTENTS.iter().filter(|c| c.0 == kind).collect(),
        Some(_) => return Ok(None),
        None => CONTENTS.iter().collect(),
    };
    for (_, field) in kinds {
        let good = match *field {
            "translate" => is_string(m.get("translate")) && match m.get("with") {
                Some(Nbt::List(l)) => {
                    let mut good = true;
                    for v in l {
                        good &= is_number(v) || is_text(sim, v)?;
                    }
                    good
                }
                other => other.is_none(),
            },
            "score" => match m.get("score") {
                Some(Nbt::Compound(s)) => is_string(s.get("name")) && is_string(s.get("objective")),
                _ => false,
            },
            "selector" => selector(sim, m.get("selector"))?.is_some() && optional_text(sim, m, "separator")?,
            "nbt" => {
                let flag = |name: &str| matches!(m.get(name), Some(Nbt::Byte(1)));
                let source = is_string(m.get("block"))
                    || is_string(m.get("storage"))
                    || selector(sim, m.get("entity"))?.is_some();
                is_string(m.get("nbt")) && source && !(flag("interpret") && flag("plain"))
            }
            "object" => (is_string(m.get("sprite")) || m.contains_key("player")) && optional_text(sim, m, "fallback")?,
            field => is_string(m.get(field)),
        };
        if good {
            return Ok(Some(field));
        }
    }
    Ok(None)
}

fn optional_text(sim: &Sim, m: &Map, field: &str) -> Parsed<bool> {
    m.get(field).map_or(Ok(true), |v| is_text(sim, v))
}

/// `Style.Serializer.MAP_CODEC`. Of an event only its action is looked at.
fn good_style(m: &Map) -> bool {
    let colour = |v: &Nbt| match v {
        Nbt::String(s) => match s.strip_prefix('#') {
            Some(hex) => i32::from_str_radix(hex, 16).is_ok_and(|n| (0..=0xff_ffff).contains(&n)),
            None => COLOURS.contains(&s.as_str()),
        },
        _ => false,
    };
    m.iter().all(|(field, v)| match field.as_str() {
        "color" => colour(v),
        "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated" => is_number(v),
        "shadow_color" => is_number(v) || matches!(v, Nbt::List(l) if l.len() == 4 && l.iter().all(is_number)),
        "insertion" => is_string(Some(v)),
        "click_event" | "hover_event" => matches!(v, Nbt::Compound(e) if is_string(e.get("action"))),
        _ => true,
    })
}

/// `ComponentSerialization.CODEC`: whether a value reads as a text.
pub(super) fn is_text(sim: &Sim, v: &Nbt) -> Parsed<bool> {
    match v {
        Nbt::String(_) => Ok(true),
        Nbt::List(l) => are_texts(sim, l),
        Nbt::Compound(m) => {
            let extra = match m.get("extra") {
                Some(Nbt::List(l)) => are_texts(sim, l)?,
                other => other.is_none(),
            };
            Ok(extra && contents(sim, m)?.is_some() && good_style(m))
        }
        _ => Ok(false),
    }
}

fn are_texts(sim: &Sim, l: &[Nbt]) -> Parsed<bool> {
    for v in l {
        if !is_text(sim, v)? {
            return Ok(false);
        }
    }
    Ok(!l.is_empty())
}

/// `Component.equals`, near enough: a text that is nothing but a string is that string.
pub(super) fn plain(v: &Nbt) -> &Nbt {
    match v {
        Nbt::Compound(m) if m.len() == 1 && is_string(m.get("text")) => &m["text"],
        Nbt::List(l) if l.len() == 1 => plain(&l[0]),
        _ => v,
    }
}

impl Sim {
    /// `ComponentArgument.getResolvedComponent`.
    pub(super) fn text_arg(&mut self, c: &Context, name: &str) -> Parsed<Nbt> {
        let Some(Value::Nbt(text)) = c.arg(name) else { return Err(CommandError::unsupported(name)) };
        self.resolve_component(text, &c.source)?;
        Ok(text.clone())
    }

    /// `ComponentUtils.resolve`: only a score of more than one entity is refused.
    pub(super) fn resolve_component(&mut self, v: &Nbt, source: &Source) -> Parsed<()> {
        match v {
            Nbt::List(l) => l.iter().try_for_each(|v| self.resolve_component(v, source)),
            Nbt::Compound(m) => {
                if contents(self, m)? == Some("score")
                    && let Some(Nbt::Compound(score)) = m.get("score")
                    && let Some(found) = selector(self, score.get("name"))?
                    && found.find(self, source)?.len() > 1
                {
                    return Err(CommandError::failed("argument.entity.toomany"));
                }
                for part in ["with", "extra", "separator"] {
                    if let Some(v) = m.get(part) {
                        self.resolve_component(v, source)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
