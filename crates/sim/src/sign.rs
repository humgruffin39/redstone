//! Sign interactions as SignBlock, SignBlockEntity and SignText handle them for the bench
//! player. The side comes from where the player stands, not the face of the block clicked.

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
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Dir, Pos};
use std::collections::HashMap;

/// SignText.CODEC requires four lines. A missing or invalid side reads as SignText.EMPTY.
fn messages(text: Option<&Nbt>) -> &[Nbt] {
    match text.and_then(|t| path(t, &["messages"])) {
        Some(Nbt::List(lines)) if lines.len() == 4 => lines,
        _ => &[],
    }
}

/// SignText.CODEC writes the colour and glow even when they have their default values.
fn saved_text(text: Option<Nbt>) -> HashMap<String, Nbt> {
    let mut fields = match text {
        Some(Nbt::Compound(m)) if matches!(m.get("messages"), Some(Nbt::List(l)) if l.len() == 4) => m,
        _ => HashMap::from([("messages".into(), Nbt::List(vec![Nbt::String(String::new()); 4]))]),
    };
    fields.entry("color".into()).or_insert_with(|| Nbt::String("black".into()));
    fields.entry("has_glowing_text".into()).or_insert(Nbt::Byte(0));
    fields
}

/// ComponentSerialization uses the first component of a list as its root. NbtOps wraps
/// non-compounds in a mixed list under an empty key.
fn root(line: &Nbt) -> &Nbt {
    match line {
        Nbt::List(l) if !l.is_empty() => root(&l[0]),
        Nbt::Compound(m) if m.len() == 1 && m.contains_key("") => root(&m[""]),
        _ => line,
    }
}

/// SignText.hasMessage counts the extra components too.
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

/// SignText.hasEditableText checks the contents of each root, not its style or siblings.
fn editable(text: Option<&Nbt>) -> bool {
    messages(text).iter().all(|line| match root(line) {
        Nbt::String(_) => true,
        Nbt::Compound(m) => m.contains_key("text"),
        _ => false,
    })
}

/// SignBlockEntity.executeClickCommandsIfPresent inspects only the root style of each line.
fn action(line: &Nbt) -> Option<&str> {
    match path(root(line), &["click_event", "action"])? {
        Nbt::String(action) => Some(action),
        _ => None,
    }
}

/// DyeItem.tryApplyToSign reads the dye component, which the stack can replace or remove.
fn dye(stack: &Stack) -> Option<String> {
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
    /// SignBlockEntity.getSlotPlayerIsFacing uses the bench player's position from Actor.aim.
    fn sign_side(&self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> &'static str {
        let (yaw, pitch) = Click::aim(look, 0.0);
        let v = direction_from_rotation(pitch, yaw);
        let info = self.p.info(s);
        let (rotation, cx, cz) = if info.is_a("WallSignBlock") || info.is_a("WallHangingSignBlock") {
            let f = self.p.dir(s, P::Facing);
            // WallSignBlock.getSignHitboxCenterPosition centres a two-pixel board against the wall.
            let depth = if info.is_a("WallSignBlock") { 7.0 / 16.0 } else { 0.0 };
            (direction_segment(f) as f32 * 22.5, 0.5 - f.vec().x as f64 * depth, 0.5 - f.vec().z as f64 * depth)
        } else {
            let segment = self.p.data.get(s, "rotation").and_then(|r| r.parse::<f32>().ok()).unwrap_or(0.0);
            (wrap_degrees(segment * 22.5), 0.5, 0.5)
        };
        let dx = hit[0] - v[0] * 3.5 - (pos.x as f64 + cx);
        let dz = hit[2] - v[2] * 3.5 - (pos.z as f64 + cz);
        let player_yaw = (atan2(dz, dx) * (180.0f32 / std::f32::consts::PI) as f64) as f32 - 90.0;
        if wrap_degrees(player_yaw - rotation).abs() <= 90.0 { "front_text" } else { "back_text" }
    }

    /// `TagValueInput.getBooleanOr` reads the low byte of any numeric tag.
    fn sign_waxed(&self, pos: Pos) -> bool {
        let byte_of_float = |v: f64| {
            let i = v as i32;
            (if v < f64::from(i) { i.wrapping_sub(1) } else { i }) as i8
        };
        let byte = match self.be_tag(pos, "is_waxed") {
            Some(Nbt::Byte(v)) => v,
            Some(Nbt::Short(v)) => v as i8,
            Some(Nbt::Int(v)) => v as i8,
            Some(Nbt::Long(v)) => v as i8,
            Some(Nbt::Float(v)) => byte_of_float(f64::from(v)),
            Some(Nbt::Double(v)) => byte_of_float(v),
            _ => 0,
        };
        byte != 0
    }

    /// SignBlockEntity.canExecuteClickCommands blocks chaining only for a waxed run command.
    pub(crate) fn sign_runs_commands(&self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> bool {
        if !self.sign_waxed(pos) {
            return false;
        }
        let text = self.be_tag(pos, self.sign_side(pos, s, hit, look));
        messages(text.as_ref()).iter().any(|m| action(m) == Some("run_command"))
    }

    /// SignBlockEntity.executeClickCommandsIfPresent consumes the click even when op features
    /// are disabled. The simulator never executes commands, opens dialogues or calls plugins.
    fn sign_actions(&mut self, pos: Pos, text: Option<&Nbt>) -> bool {
        let mut consumed = false;
        for event in messages(text).iter().filter_map(action) {
            let note = match event {
                "run_command" => "a sign's click commands are not simulated",
                "show_dialog" => "a sign's dialogue is not simulated",
                "custom" => "a sign's custom click action is not simulated",
                _ => continue,
            };
            consumed = true;
            if matches!(self.be_tag(pos, "allow_op_features"), Some(Nbt::Byte(b)) if b != 0) {
                self.note(pos, note);
            }
        }
        consumed
    }

    /// SignBlock.useItemOn changes one side with dye or ink, or waxes both sides with honeycomb.
    pub(crate) fn sign_use(&mut self, pos: Pos, s: StateId, held: Option<&Stack>, hit: [f64; 3], look: Dir) -> ItemUse {
        if self.bes.get(pos).is_none() {
            return ItemUse::Done(false);
        }
        let Some(h) = held else { return ItemUse::TryEmptyHand };
        if self.sign_waxed(pos) {
            return ItemUse::TryEmptyHand;
        }
        let key = self.sign_side(pos, s, hit, look);
        let text = self.be_tag(pos, key);
        if h.item == "minecraft:honeycomb" {
            self.set_be_tag(pos, "is_waxed", Some(Nbt::Byte(1)));
        } else {
            // SignApplicator.canApplyToSign needs a non-empty line on the side being changed.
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
            // SignBlockEntity.updateText rejects an unchanged side.
            if fields.get(field) == Some(&value) {
                return ItemUse::TryEmptyHand;
            }
            fields.insert(field.into(), value);
            self.set_be_tag(pos, key, Some(Nbt::Compound(fields)));
        }
        // SignBlockEntity.markUpdated tells comparators before the player causes a vibration.
        self.block_entity_changed(pos);
        self.sign_actions(pos, self.be_tag(pos, key).as_ref());
        self.player_event(GameEvent::BlockChange, pos, Some(s));
        ItemUse::Done(true)
    }

    /// SignBlock.useWithoutItem offers the editor only after click actions have declined.
    pub(crate) fn sign_use_without_item(&mut self, pos: Pos, s: StateId, hit: [f64; 3], look: Dir) -> bool {
        if self.bes.get(pos).is_none() {
            return false;
        }
        let text = self.be_tag(pos, self.sign_side(pos, s, hit, look));
        if self.sign_actions(pos, text.as_ref()) || self.sign_waxed(pos) {
            return true;
        }
        if editable(text.as_ref()) {
            self.note(pos, "opens the sign editor, which is not simulated");
            return true;
        }
        false
    }

    /// StandingAndWallBlockItem.useOn places a sign after the block passes the click through.
    pub(crate) fn sign_item_use_on(
        &mut self,
        pos: Pos,
        held: &Stack,
        face: Dir,
        hit: [f64; 3],
        look: Dir,
    ) -> Option<bool> {
        let block = self.held_block(Some(held))?;
        if !self.p.info(self.p.default_of(block)).is_a("SignBlock") {
            return None;
        }
        let click = Click { clicked: pos, face, hit, look, pitch: 0.0, sneak: false, supported: true };
        Some(self.place_held_click(block, &click, Some(held)).is_some())
    }

    /// SignBlockEntity.applyImplicitComponents takes both sides and the wax from the item.
    /// SignBlock.setPlacedBy offers the editor for the front only.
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
            && self.player.game_master
        {
            let hanging = self.p.info(self.get(pos)).has_tag("minecraft:all_hanging_signs");
            let id = if hanging { "minecraft:hanging_sign" } else { "minecraft:sign" };
            if matches!(path(data, &["id"]), Some(Nbt::String(s)) if s == id)
                && matches!(path(data, &["allow_op_features"]), Some(Nbt::Byte(b)) if *b != 0)
            {
                self.set_be_tag(pos, "allow_op_features", Some(Nbt::Byte(1)));
            }
        }
        self.set_be_tag(pos, "front_text", Some(Nbt::Compound(saved_text(front.cloned()))));
        self.set_be_tag(pos, "back_text", Some(Nbt::Compound(saved_text(back.cloned()))));
        self.set_be_tag(pos, "is_waxed", Some(Nbt::Byte(waxed as i8)));
        self.block_entity_changed(pos);
        if !waxed && editable(front) {
            self.note(pos, "opens the sign editor, which is not simulated");
        }
    }
}
