//! What each property of a block state says about a build: which way a part was put, how it was
//! set, what its neighbours make of it, or only what it happens to be doing.

use crate::BlockState;

/// What a property stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// It follows the signal or the clock, and a machine at rest gets it back by itself: `powered`.
    Passing,
    /// The block works it out from its neighbours: a fence's sides, a stair's corner.
    Shaped,
    /// Which way the part was placed: `facing`, `half`, a rail's `shape`.
    Turned,
    /// What was chosen for it: a repeater's `delay`, `waterlogged`, how many candles.
    Set,
}

/// The role of property `key` of `state`.
pub fn role(state: &BlockState, key: &str) -> Role {
    let id = state.short_name();
    let ends = |tails: &[&str]| tails.iter().any(|t| id.ends_with(t));
    match key {
        "power" | "powered" | "triggered" | "enabled" | "locked" | "extended" | "crafting" | "sculk_sensor_phase"
        | "shrieking" | "short" | "occupied" | "trial_spawner_state" | "vault_state" | "creaking_heart_state"
        | "moisture" | "tilt" | "potent_sulfur_state" | "age" | "stage" | "hatch" | "bloom" | "hydration" | "leaves"
        | "honey_level" | "drag" => Role::Passing,
        "lit" if ends(&["candle", "candle_cake", "campfire"]) => Role::Set,
        "lit" => Role::Passing,
        "attached" | "disarmed" if id.starts_with("tripwire") => Role::Passing,
        "open" if id == "barrel" || id.starts_with("iron_") || state.get("powered") == Some("true") => Role::Passing,
        "level" if matches!(id, "water" | "lava") => Role::Passing,
        "snowy" | "in_wall" | "distance" | "instrument" | "bottom" | "side_chain" | "thickness" | "tip"
        | "signal_fire" | "has_record" | "has_book" => Role::Shaped,
        _ if key.starts_with("has_bottle_") || key.starts_with("slot_") => Role::Shaped,
        // These grow on the sides they were put on, or keep the sides that were cut open.
        "north" | "east" | "south" | "west" | "up" | "down" => {
            if ends(&["vine", "sculk_vein", "lichen", "resin_clump", "mushroom_block", "mushroom_stem"]) {
                Role::Turned
            } else {
                Role::Shaped
            }
        }
        "shape" if ends(&["_stairs"]) => Role::Shaped,
        "type" if ends(&["_slab"]) => Role::Turned,
        "facing" | "axis" | "rotation" | "orientation" | "half" | "face" | "hinge" | "vertical_direction" | "hanging"
        | "attachment" | "part" | "shape" => Role::Turned,
        _ => Role::Set,
    }
}

/// The state with only what a builder decides: the properties that are [`Role::Turned`] or
/// [`Role::Set`].
pub fn built(state: &BlockState) -> BlockState {
    let mut s = state.clone();
    s.props.retain(|(k, _)| matches!(role(state, k), Role::Turned | Role::Set));
    s
}

/// Whether nothing was built here: air, the head or the moving part of a piston, or water and lava
/// that flowed in from elsewhere.
pub fn is_unbuilt(state: &BlockState) -> bool {
    state.is_air()
        || matches!(state.short_name(), "piston_head" | "moving_piston")
        || matches!(state.short_name(), "water" | "lava") && state.get("level").is_some_and(|l| l != "0")
}

/// How redstone dust with nothing to connect to was left: `Some(true)` for the cross it is placed
/// as, `Some(false)` for the dot a click makes of it, `None` when it runs somewhere.
pub fn wire_cross(state: &BlockState) -> Option<bool> {
    if !state.is("redstone_wire") {
        return None;
    }
    let sides = ["north", "east", "south", "west"].map(|d| state.get(d).unwrap_or("none") != "none");
    match sides {
        [true, true, true, true] => Some(true),
        [false, false, false, false] => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> BlockState {
        BlockState::parse(t).unwrap()
    }

    #[test]
    fn keeps_what_a_builder_decides() {
        let b = |t: &str| built(&s(t)).to_string();
        assert_eq!(b("repeater[delay=3,facing=east,locked=true,powered=true]"), "repeater[delay=3,facing=east]");
        assert_eq!(b("oak_stairs[facing=east,half=top,shape=inner_left]"), "oak_stairs[facing=east,half=top]");
        assert_eq!(b("rail[shape=north_east]"), "rail[shape=north_east]");
        assert_eq!(b("oak_fence[east=true,waterlogged=true]"), "oak_fence[waterlogged=true]");
        assert_eq!(b("vine[east=true]"), "vine[east=true]");
        assert_eq!(b("redstone_lamp[lit=true]"), "redstone_lamp");
        assert_eq!(b("campfire[lit=false]"), "campfire[lit=false]");
    }

    #[test]
    fn an_open_door_is_a_setting_only_without_power() {
        assert_eq!(role(&s("oak_trapdoor[open=true,powered=false]"), "open"), Role::Set);
        assert_eq!(role(&s("oak_trapdoor[open=true,powered=true]"), "open"), Role::Passing);
        assert_eq!(role(&s("iron_door[open=true,powered=false]"), "open"), Role::Passing);
    }

    #[test]
    fn flowing_water_is_not_built_but_its_source_is() {
        assert!(is_unbuilt(&s("water[level=3]")));
        assert!(!is_unbuilt(&s("water[level=0]")));
        assert!(is_unbuilt(&s("piston_head[facing=up]")));
    }
}
