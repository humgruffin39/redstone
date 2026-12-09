use anyhow::{Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// A block state as the game writes it: `minecraft:repeater[delay=2,facing=north]`.
///
/// Properties are kept sorted by name, so two equal states compare equal. The `minecraft:`
/// namespace is added when parsing and left out when printing.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockState {
    pub name: String,
    pub props: Vec<(String, String)>,
}

impl BlockState {
    pub fn new(name: &str) -> Self {
        BlockState {
            name: full_name(name),
            props: Vec::new(),
        }
    }

    pub fn air() -> Self {
        BlockState::new("air")
    }

    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let (name, rest) = match s.find('[') {
            Some(i) => (&s[..i], Some(&s[i + 1..])),
            None => (s, None),
        };
        if name.is_empty() || name.contains(char::is_whitespace) {
            bail!("bad block state `{s}`");
        }
        let mut props = Vec::new();
        if let Some(rest) = rest {
            let Some(body) = rest.strip_suffix(']') else {
                bail!("bad block state `{s}`: missing `]`")
            };
            for kv in body.split(',').map(str::trim).filter(|kv| !kv.is_empty()) {
                let Some((k, v)) = kv.split_once('=') else {
                    bail!("bad property `{kv}` in `{s}`")
                };
                props.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        props.sort();
        props.dedup_by(|a, b| a.0 == b.0);
        Ok(BlockState {
            name: full_name(name),
            props,
        })
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn with(mut self, key: &str, value: &str) -> Self {
        match self.props.iter_mut().find(|(k, _)| k == key) {
            Some(p) => p.1 = value.to_string(),
            None => {
                self.props.push((key.to_string(), value.to_string()));
                self.props.sort();
            }
        }
        self
    }

    pub fn without(mut self, keys: &[&str]) -> Self {
        self.props.retain(|(k, _)| !keys.contains(&k.as_str()));
        self
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == full_name(name)
    }

    pub fn is_air(&self) -> bool {
        matches!(
            self.name.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    }

    /// The block id without the `minecraft:` namespace.
    pub fn short_name(&self) -> &str {
        self.name.strip_prefix("minecraft:").unwrap_or(&self.name)
    }

    /// The full form, `minecraft:` included, as the game parses it.
    pub fn full(&self) -> String {
        let mut s = self.name.clone();
        write_props(&mut s, &self.props);
        s
    }
}

fn write_props(s: &mut String, props: &[(String, String)]) {
    if props.is_empty() {
        return;
    }
    s.push('[');
    for (i, (k, v)) in props.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(k);
        s.push('=');
        s.push_str(v);
    }
    s.push(']');
}

/// Adds the `minecraft:` namespace to a bare id.
pub fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    }
}

impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut s = self.short_name().to_string();
        write_props(&mut s, &self.props);
        f.write_str(&s)
    }
}

impl fmt::Debug for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for BlockState {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        BlockState::parse(s)
    }
}

impl Serialize for BlockState {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BlockState {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        BlockState::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// A block id with some of its properties: `repeater[powered=true]` matches every powered repeater.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct StatePattern(pub BlockState);

impl StatePattern {
    pub fn parse(s: &str) -> Result<Self> {
        Ok(StatePattern(BlockState::parse(s)?))
    }

    pub fn matches(&self, state: &BlockState) -> bool {
        state.name == self.0.name && self.0.props.iter().all(|(k, v)| state.get(k) == Some(v))
    }
}

impl fmt::Display for StatePattern {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for StatePattern {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Serialize for StatePattern {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> Deserialize<'de> for StatePattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(StatePattern(BlockState::deserialize(d)?))
    }
}

/// Properties that follow the signal rather than the build: a built machine at rest may differ in
/// these from its schematic without anything being wrong.
pub const SIGNAL_PROPS: &[&str] = &["power", "powered", "lit", "triggered", "enabled", "locked"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints() {
        let s = BlockState::parse("repeater[facing=north, delay=2]").unwrap();
        assert_eq!(s.name, "minecraft:repeater");
        assert_eq!(s.to_string(), "repeater[delay=2,facing=north]");
        assert_eq!(s.full(), "minecraft:repeater[delay=2,facing=north]");
        assert_eq!(
            BlockState::parse("mod:thing").unwrap().to_string(),
            "mod:thing"
        );
        assert!(BlockState::parse("stone[a=1").is_err());
    }

    #[test]
    fn pattern_matches_subset() {
        let p = StatePattern::parse("repeater[powered=true]").unwrap();
        assert!(p.matches(&BlockState::parse("repeater[delay=1,powered=true]").unwrap()));
        assert!(!p.matches(&BlockState::parse("repeater[delay=1,powered=false]").unwrap()));
        assert!(!p.matches(&BlockState::parse("comparator[powered=true]").unwrap()));
    }
}
