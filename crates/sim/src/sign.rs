//! The side comes from where the player stands, not from the face of the block clicked.

use crate::Sim;
use crate::blocks::P;
use crate::held::ItemUse;
use crate::minecart::{atan2, wrap_degrees};
use crate::mob::brain::behaviors::direction_from_rotation;
use crate::mob::kinds::DYE_COLORS;
use crate::placing::{Click, direction_segment};
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, byte_value, from_snbt, path};
use rdk_core::{Dir, Pos};
use std::collections::HashMap;

/// `TagValueInput.getBooleanOr` reads the byte of any numeric tag.
pub(crate) fn nbt_flag(v: &Nbt) -> bool {
    byte_value(v).is_some_and(|b| b != 0)
}

/// `SignText.CODEC` requires four lines; a side without them reads as empty.
fn messages(text: Option<&Nbt>) -> &[Nbt] {
    match text.and_then(|t| path(t, &["messages"])) {
        Some(Nbt::List(lines)) if lines.len() == 4 => lines,
        _ => &[],
    }
}

/// `SignText.CODEC` writes the colour and glow even when they have their default values.
fn saved_text(text: Option<Nbt>) -> HashMap<String, Nbt> {
    let mut fields = match text {
        Some(Nbt::Compound(m)) if matches!(m.get("messages"), Some(Nbt::List(l)) if l.len() == 4) => m,
        _ => HashMap::from([("messages".into(), Nbt::List(vec![Nbt::String(String::new()); 4]))]),
    };
    fields.entry("color".into()).or_insert_with(|| Nbt::String("black".into()));
    fields.entry("has_glowing_text".into()).or_insert(Nbt::Byte(0));
    fields
}

/// `ComponentSerialization` uses the first component of a list as its root. `NbtOps` wraps
/// non-compounds in a mixed list under an empty key.
fn root(line: &Nbt) -> &Nbt {
    match line {
        Nbt::List(l) if !l.is_empty() => root(&l[0]),
        Nbt::Compound(m) if m.len() == 1 && m.contains_key("") => root(&m[""]),
        _ => line,
    }
}

fn empty(line: &Nbt) -> bool {
    match line {
        Nbt::String(s) => s.is_empty(),
        Nbt::List(l) => l.iter().all(empty),
        Nbt::Compound(m) if m.len() == 1 && m.contains_key("") => empty(&m[""]),
        Nbt::Compound(m) => {
            matches!(m.get("text"), Some(Nbt::String(s)) if s.is_empty())
                && m.get("extra").is_none_or(|e| matches!(e, Nbt::List(l) if l.iter().all(empty)))
        }
        _ => false,
    }
}

/// `SignText.hasEditableText` checks the contents of each line's root, not its style or siblings.
fn editable(text: Option<&Nbt>) -> bool {
    messages(text).iter().all(|line| match root(line) {
        Nbt::String(_) => true,
        Nbt::Compound(m) => m.contains_key("text"),
        _ => false,
    })
}

/// `SignBlockEntity.executeClickCommandsIfPresent` inspects only the root style of each line.
fn action(line: &Nbt) -> Option<&str> {
    match path(root(line), &["click_event", "action"])? {
        Nbt::String(action) => Some(action),
        _ => None,
    }
}

fn strip_formatting(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        let code =
            rest.peek().is_some_and(|n| matches!(n.to_ascii_lowercase(), '0'..='9' | 'a'..='f' | 'k'..='o' | 'r'));
        if c == '\u{a7}' && code {
            rest.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// `ComponentSerialization` writes a component without style as a plain string.
fn restyled(line: Option<&Nbt>, text: String) -> Nbt {
    const STYLE: [&str; 11] = [
        "color",
        "shadow_color",
        "bold",
        "italic",
        "underlined",
        "strikethrough",
        "obfuscated",
        "click_event",
        "hover_event",
        "insertion",
        "font",
    ];
    let Some(Nbt::Compound(m)) = line.map(root) else { return Nbt::String(text) };
    let mut styled: HashMap<String, Nbt> =
        m.iter().filter(|(k, _)| STYLE.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    if styled.is_empty() {
        return Nbt::String(text);
    }
    styled.insert("text".into(), Nbt::String(text));
    Nbt::Compound(styled)
}

/// The stack's components can replace or remove the item's own dye.
pub(crate) fn dye(stack: &Stack) -> Option<String> {
    let default = stack.item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    if !DYE_COLORS.contains(&default) {
        return None;
    }
    if let Some(Nbt::Compound(patch)) = stack.components.as_deref().and_then(|s| from_snbt(s).ok()) {
        if patch.contains_key("!minecraft:dye") {
            return None;
        }
        if let Some(Nbt::String(value)) = patch.get("minecraft:dye") {
            return DYE_COLORS.contains(&value.as_str()).then(|| value.clone());
        }
    }
    Some(default.to_owned())
}

impl Sim {
    /// Without a player entity, the bench player stands 3.5 blocks back from the hit, as in
    /// `Actor.aim`.
    fn sign_side(&self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> &'static str {
        let (yaw, pitch) = Click::aim(look, 0.0);
        let v = direction_from_rotation(pitch, yaw);
        let info = self.p.info(s);
        let (rotation, cx, cz) = if info.is_a("WallSignBlock") || info.is_a("WallHangingSignBlock") {
            let f = self.p.dir(s, P::Facing);
            // A wall sign's board is two pixels thick, against the wall.
            let depth = if info.is_a("WallSignBlock") { 7.0 / 16.0 } else { 0.0 };
            (direction_segment(f) as f32 * 22.5, 0.5 - f.vec().x as f64 * depth, 0.5 - f.vec().z as f64 * depth)
        } else {
            let segment = self.p.data.get(s, "rotation").and_then(|r| r.parse::<f32>().ok()).unwrap_or(0.0);
            (wrap_degrees(segment * 22.5), 0.5, 0.5)
        };
        let at = self.actor().map_or([hit[0] - v[0] * 3.5, 0.0, hit[2] - v[2] * 3.5], |i| self.entities[i].pos);
        let dx = at[0] - (pos.x as f64 + cx);
        let dz = at[2] - (pos.z as f64 + cz);
        let player_yaw = (atan2(dz, dx) * (180.0f32 / std::f32::consts::PI) as f64) as f32 - 90.0;
        if wrap_degrees(player_yaw - rotation).abs() <= 90.0 { "front_text" } else { "back_text" }
    }

    fn sign_waxed(&self, pos: Pos) -> bool {
        self.be_tag(pos, "is_waxed").is_some_and(|v| nbt_flag(&v))
    }

    pub(crate) fn sign_runs_commands(&self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> bool {
        if !self.sign_waxed(pos) {
            return false;
        }
        let text = self.be_tag(pos, self.sign_side(pos, s, hit, look));
        messages(text.as_ref()).iter().any(|m| action(m) == Some("run_command"))
    }

    /// The click is consumed even when op features are disabled.
    fn sign_actions(&mut self, pos: Pos, text: Option<&Nbt>) -> bool {
        let mut consumed = false;
        let allowed = self.be_tag(pos, "allow_op_features").is_some_and(|v| nbt_flag(&v));
        for line in messages(text) {
            let note = match action(&line) {
                Some("run_command") => {
                    consumed = true;
                    if allowed && let Some(Nbt::String(command)) = path(root(&line), &["click_event", "command"]) {
                        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
                        let mut source = crate::commands::Source::new(self.dimension(), centre, 2, pos);
                        source.entity = self.actor().map(|i| self.entities[i].uid);
                        self.perform_prefixed_command(command, source);
                    }
                    continue;
                }
                Some("show_dialog") => "a sign's dialogue is not simulated",
                Some("custom") => "a sign's custom click action is not simulated",
                _ => continue,
            };
            consumed = true;
            if allowed {
                self.note(pos, note);
            }
        }
        consumed
    }

    pub(crate) fn sign_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, hit: [f64; 3], look: Dir) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(h) = held else { return ItemUse::TryEmptyHand };
        if self.sign_waxed(pos) || self.sign_taken(pos) || !self.actor_may_build() {
            return ItemUse::TryEmptyHand;
        }
        let key = self.sign_side(pos, s, hit, look);
        let text = self.be_tag(pos, key);
        if h.item == "minecraft:honeycomb" {
            self.set_be_tag(pos, "is_waxed", Some(Nbt::Byte(1)));
        } else {
            if messages(text.as_ref()).iter().all(empty) {
                return ItemUse::TryEmptyHand;
            }
            let (field, value) = match h.item.as_str() {
                "minecraft:glow_ink_sac" => ("has_glowing_text", Nbt::Byte(1)),
                "minecraft:ink_sac" => ("has_glowing_text", Nbt::Byte(0)),
                _ => {
                    let Some(color) = dye(h) else { return ItemUse::TryEmptyHand };
                    ("color", Nbt::String(color))
                }
            };
            let mut fields = saved_text(text);
            if fields.get(field) == Some(&value) {
                return ItemUse::TryEmptyHand;
            }
            fields.insert(field.into(), value);
            self.set_be_tag(pos, key, Some(Nbt::Compound(fields)));
        }
        // Comparators are told before the player causes a vibration.
        self.block_entity_changed(pos);
        self.sign_actions(pos, self.be_tag(pos, key).as_ref());
        self.player_event(GameEvent::BlockChange, pos, Some(s));
        self.hand_consume(1);
        ItemUse::Done(true)
    }

    pub(crate) fn sign_use_without_item(&mut self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> bool {
        if self.bes.get(pos).is_none() {
            return false;
        }
        let text = self.be_tag(pos, self.sign_side(pos, s, hit, look));
        if self.sign_actions(pos, text.as_ref()) || self.sign_waxed(pos) {
            return true;
        }
        if !self.sign_taken(pos) && self.actor_may_build() && editable(text.as_ref()) {
            self.sign_open_editor(pos);
            return true;
        }
        false
    }

    pub(crate) fn sign_placed(&mut self, pos: Pos, held: Option<&Stack>) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let patch = held.and_then(|h| h.components.as_deref()).and_then(|s| from_snbt(s).ok());
        let component = |name| patch.as_ref().and_then(|m| path(m, &[name]));
        let front = component("minecraft:sign_text_front");
        let back = component("minecraft:sign_text_back");
        let waxed = component("minecraft:waxed").is_some();
        if let Some(data) = component("minecraft:block_entity_data")
            && self.actor_game_master()
        {
            let hanging = self.p.info(self.get(pos)).has_tag("minecraft:all_hanging_signs");
            let id = if hanging { "minecraft:hanging_sign" } else { "minecraft:sign" };
            if matches!(path(data, &["id"]), Some(Nbt::String(s)) if s == id)
                && path(data, &["allow_op_features"]).is_some_and(nbt_flag)
            {
                self.set_be_tag(pos, "allow_op_features", Some(Nbt::Byte(1)));
            }
        }
        self.set_be_tag(pos, "front_text", Some(Nbt::Compound(saved_text(front.cloned()))));
        self.set_be_tag(pos, "back_text", Some(Nbt::Compound(saved_text(back.cloned()))));
        self.set_be_tag(pos, "is_waxed", Some(Nbt::Byte(waxed as i8)));
        self.block_entity_changed(pos);
        if !waxed && editable(front) {
            self.sign_open_editor(pos);
        }
    }

    fn sign_taken(&self, pos: Pos) -> bool {
        self.sign_editor(pos).is_some_and(|p| self.acting.is_none_or(|a| a.uid != p))
    }

    /// The bench player has no client to write with.
    fn sign_open_editor(&mut self, pos: Pos) {
        match (self.acting, self.bes.get(pos).map(|b| b.uid)) {
            (Some(a), Some(sign)) => {
                self.sign_editors.insert(sign, a.uid);
            }
            _ => self.note(pos, "opens the sign editor, which is not simulated"),
        }
    }

    pub fn sign_editor(&self, pos: Pos) -> Option<u64> {
        self.sign_editors.get(&self.bes.get(pos)?.uid).copied()
    }

    pub(crate) fn sign_tick(&mut self, pos: Pos) {
        let Some(player) = self.sign_editor(pos) else { return };
        if !self.index_of(player).is_some_and(|i| self.is_player(i) && self.in_container_range(i, pos, 4.0))
            && let Some(sign) = self.bes.get(pos).map(|b| b.uid)
        {
            self.sign_editors.remove(&sign);
        }
    }

    pub fn player_write_sign(&mut self, player: u64, pos: Pos, front: bool, lines: [&str; 4]) -> bool {
        if self.sign_editor(pos) != Some(player) || self.sign_waxed(pos) {
            return false;
        }
        let key = if front { "front_text" } else { "back_text" };
        let text = self.be_tag(pos, key);
        let old = messages(text.as_ref());
        let new = lines.iter().enumerate().map(|(n, l)| restyled(old.get(n), strip_formatting(l))).collect();
        let mut fields = saved_text(text);
        fields.insert("messages".into(), Nbt::List(new));
        // Equal raw and filtered lines are saved once, so both are replaced.
        fields.remove("filtered_messages");
        self.set_be_tag(pos, key, Some(Nbt::Compound(fields)));
        self.block_entity_changed(pos);
        if let Some(sign) = self.bes.get(pos).map(|b| b.uid) {
            self.sign_editors.remove(&sign);
        }
        true
    }
}
