//! Trial spawners (`TrialSpawner`, `TrialSpawnerState`, `TrialSpawnerStateData`): a spawner waits
//! for players it can see, spawns its mobs for them, ejects a reward for each player once the
//! mobs are dead, then cools down. A player with Bad Omen or Trial Omen makes it ominous. Its
//! state data lives in the block entity's saved tag, read at the start of each tick and written
//! back at its end.

use crate::Sim;
use crate::entity::{ClipBlock, ClipFluid, CollCtx};
use crate::level::flag;
use crate::loot::LootParams;
use crate::mob::SpawnReason;
use crate::spawner::{light_range, nbt_f64, nbt_int};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::data::StateId;
use rdk_core::nbt::{IntArray, Nbt};
use rdk_core::{Dir, Pos};
use serde_json::Value;

/// `TrialSpawner.DETECT_PLAYER_SPAWN_BUFFER`.
const DETECT_PLAYER_SPAWN_BUFFER: i64 = 40;
/// `TrialSpawner.MAX_MOB_TRACKING_DISTANCE_SQR`.
const MAX_MOB_TRACKING_DISTANCE_SQR: i64 = 47 * 47;
/// `TrialSpawnerConfig.ticksBetweenItemSpawners`.
const TICKS_BETWEEN_ITEM_SPAWNERS: i64 = 160;
/// `TrialSpawnerStateData.TRIAL_OMEN_PER_BAD_OMEN_LEVEL`.
const TRIAL_OMEN_PER_BAD_OMEN_LEVEL: i32 = 18000;
/// `TrialSpawnerState.TIME_BETWEEN_EACH_EJECTION`.
const TIME_BETWEEN_EACH_EJECTION: f32 = 30.0;
/// `TrialSpawnerState.DELAY_BEFORE_EJECT_AFTER_KILLING_LAST_MOB`.
const DELAY_BEFORE_EJECT: f32 = 40.0;

/// An entity's UUID as the game saves it (`UUIDUtil.CODEC`, four ints). The simulator's
/// entities have no UUID; their id stands in the low half, so a saved one finds its entity.
pub(crate) fn uuid_nbt(uid: u64) -> Nbt {
    Nbt::IntArray(IntArray::new(vec![0, 0, (uid >> 32) as i32, uid as i32]))
}

/// The entity id a UUID of [`uuid_nbt`] stands for; [`Sim::entity_by_uuid`] knows the others.
pub(crate) fn uuid_uid(n: &Nbt) -> Option<u64> {
    let Nbt::IntArray(a) = n else { return None };
    let v: Vec<i32> = a.iter().copied().collect();
    match v.as_slice() {
        [0, 0, hi, lo] => Some(((*hi as u32 as u64) << 32) | *lo as u32 as u64),
        _ => None,
    }
}

/// A saved list of UUIDs (`UUIDUtil.CODEC_SET`).
pub(crate) fn uuid_list(n: Option<Nbt>) -> Vec<Nbt> {
    match n {
        Some(Nbt::List(l)) => l.into_iter().filter(|u| matches!(u, Nbt::IntArray(_))).collect(),
        _ => Vec::new(),
    }
}

/// `BlockPos.distSqr` between two block positions.
pub(crate) fn block_dist_sqr(a: Pos, b: Pos) -> f64 {
    let (x, y, z) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
    x * x + y * y + z * z
}

/// `CollisionContext.empty()`.
pub(crate) const NO_ENTITY: CollCtx = CollCtx::EMPTY;

fn centre(pos: Pos) -> [f64; 3] {
    [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5]
}

fn containing(at: [f64; 3]) -> Pos {
    Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32)
}

fn long(n: Option<Nbt>) -> i64 {
    match n {
        Some(Nbt::Long(v)) => v,
        Some(ref v) => nbt_int(v).map_or(0, |v| v as i64),
        None => 0,
    }
}

/// The entries of a `WeightedList` as its codec writes them, `{data, weight}`.
fn weighted<T>(v: Option<&Value>, f: impl Fn(&Value) -> Option<T>) -> Vec<(T, i32)> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let w = e.get("weight").and_then(Value::as_i64).unwrap_or(1) as i32;
            f(e.get("data")?).map(|d| (d, w))
        })
        .collect()
}

/// `WeightedList.getRandom`: no draw for a list weighing nothing, else `nextInt(totalWeight)`.
fn pick<T: Clone>(sim: &mut Sim, list: &[(T, i32)]) -> Option<T> {
    let total: i32 = list.iter().map(|(_, w)| *w).sum();
    if total <= 0 {
        return None;
    }
    // RANDOM: `random.nextInt(totalWeight)` on the level's generator.
    let mut n = sim.random.next_int(total);
    for (d, w) in list {
        n -= w;
        if n < 0 {
            return Some(d.clone());
        }
    }
    None
}

/// `TrialSpawnerConfig`; a missing field is its builder's default.
#[derive(Clone, Debug)]
struct Config {
    spawn_range: i32,
    total_mobs: f32,
    simultaneous_mobs: f32,
    total_mobs_added_per_player: f32,
    simultaneous_mobs_added_per_player: f32,
    ticks_between_spawn: i64,
    /// Each `SpawnData` as its codec saves it, `{entity, custom_spawn_rules, equipment}`.
    spawn_potentials: Vec<(Nbt, i32)>,
    loot_tables_to_eject: Vec<(String, i32)>,
    items_to_drop_when_ominous: String,
}

impl Config {
    fn from_json(v: &Value) -> Config {
        let f = |k: &str, d: f32| v.get(k).and_then(Value::as_f64).map_or(d, |n| n as f32);
        let i = |k: &str, d: i64| v.get(k).and_then(Value::as_i64).unwrap_or(d);
        let tables = match v.get("loot_tables_to_eject") {
            Some(t) => weighted(Some(t), |d| d.as_str().map(str::to_string)),
            None => vec![
                ("minecraft:spawners/trial_chamber/consumables".to_string(), 1),
                ("minecraft:spawners/trial_chamber/key".to_string(), 1),
            ],
        };
        Config {
            spawn_range: i("spawn_range", 4) as i32,
            total_mobs: f("total_mobs", 6.0),
            simultaneous_mobs: f("simultaneous_mobs", 2.0),
            total_mobs_added_per_player: f("total_mobs_added_per_player", 2.0),
            simultaneous_mobs_added_per_player: f("simultaneous_mobs_added_per_player", 1.0),
            ticks_between_spawn: i("ticks_between_spawn", 40),
            spawn_potentials: weighted(v.get("spawn_potentials"), |d| Some(rdk_core::brewing::json_to_nbt(d))),
            loot_tables_to_eject: tables,
            items_to_drop_when_ominous: v
                .get("items_to_drop_when_ominous")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:spawners/trial_chamber/items_to_drop_when_ominous")
                .to_string(),
        }
    }

    /// `calculateTargetTotalMobs`.
    fn target_total_mobs(&self, additional_players: i32) -> i32 {
        (self.total_mobs + self.total_mobs_added_per_player * additional_players as f32).floor() as i32
    }

    /// `calculateTargetSimultaneousMobs`.
    fn target_simultaneous_mobs(&self, additional_players: i32) -> i32 {
        (self.simultaneous_mobs + self.simultaneous_mobs_added_per_player * additional_players as f32).floor() as i32
    }

    /// `spawnPotentialsDefinition().isEmpty()`: nothing to draw.
    fn no_potentials(&self) -> bool {
        self.spawn_potentials.iter().map(|(_, w)| *w).sum::<i32>() <= 0
    }
}

/// `TrialSpawnerStateData`, as `TrialSpawnerStateData.Packed` saves it.
#[derive(Clone, Debug, Default, PartialEq)]
struct StateData {
    detected_players: Vec<Nbt>,
    current_mobs: Vec<Nbt>,
    cooldown_ends_at: i64,
    next_mob_spawns_at: i64,
    total_mobs_spawned: i32,
    next_spawn_data: Option<Nbt>,
    ejecting_loot_table: Option<String>,
}

/// A trial spawner while it ticks: `TrialSpawner` with its full configuration and state data.
struct Spawner {
    pos: Pos,
    ominous: bool,
    normal: Config,
    ominous_config: Config,
    target_cooldown_length: i64,
    required_player_range: i32,
    data: StateData,
}

impl Spawner {
    /// `activeConfig`.
    fn active(&self) -> &Config {
        if self.ominous { &self.ominous_config } else { &self.normal }
    }
}

/// `SpawnData` with no entity: `new SpawnData()`.
fn empty_spawn_data() -> Nbt {
    Nbt::Compound([("entity".to_string(), Nbt::Compound(Default::default()))].into_iter().collect())
}

/// The entity tag of a `SpawnData`.
fn spawn_entity(d: &Nbt) -> std::collections::HashMap<String, Nbt> {
    match d {
        Nbt::Compound(m) => match m.get("entity") {
            Some(Nbt::Compound(e)) => e.clone(),
            _ => Default::default(),
        },
        _ => Default::default(),
    }
}

/// The type a `SpawnData` names, if any.
fn spawn_id(d: &Nbt) -> Option<String> {
    match spawn_entity(d).get("id") {
        Some(Nbt::String(id)) => Some(id.clone()),
        _ => None,
    }
}

impl Sim {
    /// The trial spawner's configuration `key`, `normal_config` or `ominous_config`: a name in
    /// the registry or written out; `TrialSpawnerConfig.DEFAULT` when missing.
    fn trial_config(&self, pos: Pos, key: &str) -> Config {
        let v = match self.be_tag(pos, key) {
            Some(Nbt::String(id)) => self.p.data.trial_spawners.get(&id).cloned().unwrap_or(Value::Null),
            Some(n @ Nbt::Compound(_)) => nbt_json(&n),
            _ => Value::Null,
        };
        Config::from_json(&v)
    }

    /// `TrialSpawner.load`: the full configuration and `TrialSpawnerStateData.apply`.
    fn trial_load(&self, pos: Pos, ominous: bool) -> Spawner {
        let ejecting = match self.be_tag(pos, "ejecting_loot_table") {
            Some(Nbt::String(t)) => Some(t),
            _ => None,
        };
        Spawner {
            pos,
            ominous,
            normal: self.trial_config(pos, "normal_config"),
            ominous_config: self.trial_config(pos, "ominous_config"),
            target_cooldown_length: self
                .be_tag(pos, "target_cooldown_length")
                .as_ref()
                .and_then(nbt_int)
                .unwrap_or(36000) as i64,
            required_player_range: self.be_tag(pos, "required_player_range").as_ref().and_then(nbt_int).unwrap_or(14),
            data: StateData {
                detected_players: uuid_list(self.be_tag(pos, "registered_players")),
                current_mobs: uuid_list(self.be_tag(pos, "current_mobs")),
                cooldown_ends_at: long(self.be_tag(pos, "cooldown_ends_at")),
                next_mob_spawns_at: long(self.be_tag(pos, "next_mob_spawns_at")),
                total_mobs_spawned: self.be_tag(pos, "total_mobs_spawned").as_ref().and_then(nbt_int).unwrap_or(0),
                next_spawn_data: self.be_tag(pos, "spawn_data").filter(|d| matches!(d, Nbt::Compound(_))),
                ejecting_loot_table: ejecting,
            },
        }
    }

    /// `TrialSpawner.store` of the state data: a field at its default is left out, as the
    /// codec writes it; a field that has not changed is not touched.
    fn trial_store(&mut self, sp: &Spawner) {
        let d = &sp.data;
        let list = |l: &Vec<Nbt>| (!l.is_empty()).then(|| Nbt::List(l.clone()));
        let fields = [
            ("registered_players", list(&d.detected_players)),
            ("current_mobs", list(&d.current_mobs)),
            ("cooldown_ends_at", (d.cooldown_ends_at != 0).then_some(Nbt::Long(d.cooldown_ends_at))),
            ("next_mob_spawns_at", (d.next_mob_spawns_at != 0).then_some(Nbt::Long(d.next_mob_spawns_at))),
            ("total_mobs_spawned", (d.total_mobs_spawned != 0).then_some(Nbt::Int(d.total_mobs_spawned))),
            ("spawn_data", d.next_spawn_data.clone()),
            ("ejecting_loot_table", d.ejecting_loot_table.clone().map(Nbt::String)),
        ];
        for (k, v) in fields {
            let same = match (self.be_tag(sp.pos, k), &v) {
                (None, None) => true,
                (Some(Nbt::Int(a)), Some(Nbt::Long(b))) => a as i64 == *b,
                (a, b) => a.as_ref() == b.as_ref(),
            };
            if !same {
                self.set_be_tag(sp.pos, k, v);
            }
        }
    }

    /// `TrialSpawner.tickServer`: the mobs it no longer tracks are let go, then
    /// `TrialSpawnerState.tickAndGetNext` gives the next state.
    pub(crate) fn trial_spawner_tick(&mut self, pos: Pos, s: StateId) {
        let ominous = self.p.data.get(s, "ominous") == Some("true");
        let mut sp = self.trial_load(pos, ominous);
        let now = self.time as i64;
        let before = sp.data.current_mobs.len();
        let mobs = std::mem::take(&mut sp.data.current_mobs);
        sp.data.current_mobs = mobs.into_iter().filter(|m| !self.trial_mob_untracked(pos, m)).collect();
        if sp.data.current_mobs.len() != before {
            sp.data.next_mob_spawns_at = now + sp.active().ticks_between_spawn;
        }
        let state = self.p.data.get(s, "trial_spawner_state").unwrap_or("inactive").to_string();
        let next = self.trial_tick_and_get_next(&mut sp, &state);
        self.trial_store(&sp);
        self.trial_set_state(pos, &state, next);
    }

    /// `TrialSpawner.shouldMobBeUntracked`: gone, dead, or more than 47 blocks off.
    fn trial_mob_untracked(&self, pos: Pos, id: &Nbt) -> bool {
        let Some(i) = self.entity_by_uuid(id).and_then(|u| self.index_of(u)) else { return true };
        !self.is_alive(i) || block_dist_sqr(self.entities[i].block_pos(), pos) > MAX_MOB_TRACKING_DISTANCE_SQR as f64
    }

    /// `TrialSpawnerBlockEntity.markUpdated`: `setChanged`; the update sent to clients aside.
    fn trial_mark_updated(&mut self, pos: Pos) {
        self.block_entity_changed(pos);
    }

    /// `TrialSpawner.canSpawnInLevel`.
    fn trial_can_spawn_in_level(&self) -> bool {
        let rule_on = |k: &str| self.game_rule(k) != Some("false");
        rule_on("spawner_blocks_work") && self.difficulty_id() != 0 && rule_on("spawn_mobs")
    }

    /// `TrialSpawnerState.tickAndGetNext`.
    fn trial_tick_and_get_next(&mut self, sp: &mut Spawner, state: &str) -> &'static str {
        let config = sp.active().clone();
        let now = self.time as i64;
        let pos = sp.pos;
        match state {
            // `getOrCreateDisplayEntity`: a mob to show moves it on.
            "inactive" => {
                let d = self.trial_next_spawn_data(sp);
                let made = spawn_id(&d).and_then(|id| self.known_entity_type(&id)).is_some();
                if made { "waiting_for_players" } else { "inactive" }
            }
            "waiting_for_players" => {
                if !self.trial_can_spawn_in_level() {
                    trial_reset_statistics(&mut sp.data);
                    "waiting_for_players"
                } else if !self.trial_has_mob_to_spawn(sp) {
                    "inactive"
                } else {
                    self.trial_try_detect_players(sp, state);
                    if sp.data.detected_players.is_empty() { "waiting_for_players" } else { "active" }
                }
            }
            "active" => {
                if !self.trial_can_spawn_in_level() {
                    trial_reset_statistics(&mut sp.data);
                    return "waiting_for_players";
                }
                if !self.trial_has_mob_to_spawn(sp) {
                    return "inactive";
                }
                // `countAdditionalPlayers`, before this tick's players join.
                let additional = (sp.data.detected_players.len() as i32 - 1).max(0);
                self.trial_try_detect_players(sp, state);
                if sp.ominous {
                    self.trial_spawn_ominous_item_spawner(sp);
                }
                if sp.data.total_mobs_spawned >= config.target_total_mobs(additional) {
                    if sp.data.current_mobs.is_empty() {
                        sp.data.cooldown_ends_at = now + sp.target_cooldown_length;
                        sp.data.total_mobs_spawned = 0;
                        sp.data.next_mob_spawns_at = 0;
                        return "waiting_for_reward_ejection";
                    }
                } else if now >= sp.data.next_mob_spawns_at
                    && (sp.data.current_mobs.len() as i32) < config.target_simultaneous_mobs(additional)
                    && let Some(uid) = self.trial_spawn_mob(sp)
                {
                    sp.data.current_mobs.push(self.saved_uuid(uid));
                    sp.data.total_mobs_spawned += 1;
                    sp.data.next_mob_spawns_at = now + config.ticks_between_spawn;
                    let n = config.spawn_potentials.len();
                    if let Some(d) = pick(self, &config.spawn_potentials) {
                        if n > 1 {
                            self.chance(pos, "the mob a trial spawner spawns next is drawn by chance");
                        }
                        sp.data.next_spawn_data = Some(d);
                        self.trial_mark_updated(pos);
                    }
                }
                "active"
            }
            "waiting_for_reward_ejection" => {
                // `isReadyToOpenShutter`, in floats as the game has it.
                let started = sp.data.cooldown_ends_at - sp.target_cooldown_length;
                if now as f32 >= started as f32 + DELAY_BEFORE_EJECT {
                    "ejecting_reward"
                } else {
                    "waiting_for_reward_ejection"
                }
            }
            "ejecting_reward" => {
                // `isReadyToEjectItems`.
                let started = sp.data.cooldown_ends_at - sp.target_cooldown_length;
                if (now - started) as f32 % TIME_BETWEEN_EACH_EJECTION != 0.0 {
                    return "ejecting_reward";
                }
                if sp.data.detected_players.is_empty() {
                    sp.data.ejecting_loot_table = None;
                    return "cooldown";
                }
                if sp.data.ejecting_loot_table.is_none() {
                    let n = config.loot_tables_to_eject.len();
                    sp.data.ejecting_loot_table = pick(self, &config.loot_tables_to_eject);
                    if n > 1 {
                        self.chance(pos, "which loot table a trial spawner ejects its rewards from is drawn by chance");
                    }
                }
                if let Some(table) = sp.data.ejecting_loot_table.clone() {
                    self.trial_eject_reward(pos, &table);
                }
                // One reward for each player it saw; the game takes the first in its hash order.
                sp.data.detected_players.remove(0);
                "ejecting_reward"
            }
            "cooldown" => {
                self.trial_try_detect_players(sp, state);
                if !sp.data.detected_players.is_empty() {
                    sp.data.total_mobs_spawned = 0;
                    sp.data.next_mob_spawns_at = 0;
                    "active"
                } else if now >= sp.data.cooldown_ends_at {
                    // `removeOminous`, then `TrialSpawnerStateData.reset`.
                    let now_state = self.get(pos);
                    self.set_block(pos, self.p.data.with(now_state, "ominous", "false"), flag::ALL);
                    sp.ominous = false;
                    sp.data.current_mobs.clear();
                    sp.data.next_spawn_data = None;
                    trial_reset_statistics(&mut sp.data);
                    "waiting_for_players"
                } else {
                    "cooldown"
                }
            }
            _ => "inactive",
        }
    }

    /// `TrialSpawnerBlockEntity.setState`: `setChanged`, then the block's state.
    fn trial_set_state(&mut self, pos: Pos, from: &str, to: &str) {
        if from != to {
            self.block_entity_changed(pos);
            let now = self.get(pos);
            self.set_block(pos, self.p.data.with(now, "trial_spawner_state", to), flag::ALL);
        }
    }

    /// `TrialSpawnerBlockEntity.setEntityId`, as a spawn egg used on a trial spawner does: its
    /// state data starts again, both configurations spawn only the type, and it is inactive.
    /// `setEntityData` spawns it with `extra`.
    pub(crate) fn trial_set_entity(&mut self, pos: Pos, type_id: &str, extra: &Nbt) {
        for key in ["current_mobs", "registered_players", "spawn_data", "total_mobs_spawned", "next_mob_spawns_at", "cooldown_ends_at"] {
            self.set_be_tag(pos, key, None);
        }
        let mut entity = Nbt::Compound([("id".to_string(), Nbt::String(type_id.to_string()))].into_iter().collect());
        crate::commands::merge_into(&mut entity, extra);
        for key in ["normal_config", "ominous_config"] {
            // `TrialSpawnerConfig.withSpawning(type)`.
            let mut config = match self.be_tag(pos, key) {
                Some(Nbt::String(id)) => self.p.data.trial_spawners.get(&id).map(rdk_core::brewing::json_to_nbt),
                n => n,
            };
            if !matches!(config, Some(Nbt::Compound(_))) {
                config = Some(Nbt::Compound(Default::default()));
            }
            if let Some(Nbt::Compound(m)) = &mut config {
                let data = [("entity".to_string(), entity.clone())];
                let entry = [("data".to_string(), Nbt::Compound(data.into_iter().collect())), ("weight".to_string(), Nbt::Int(1))];
                m.insert("spawn_potentials".to_string(), Nbt::List(vec![Nbt::Compound(entry.into_iter().collect())]));
            }
            self.set_be_tag(pos, key, config);
        }
        let from = self.p.data.get(self.get(pos), "trial_spawner_state").unwrap_or("inactive").to_string();
        self.trial_set_state(pos, &from, "inactive");
        self.block_entity_changed(pos);
    }

    /// `TrialSpawnerStateData.getOrCreateNextSpawnData`: the saved `spawn_data`, or one drawn
    /// from the active configuration's `spawn_potentials` and kept.
    fn trial_next_spawn_data(&mut self, sp: &mut Spawner) -> Nbt {
        if let Some(d) = &sp.data.next_spawn_data {
            return d.clone();
        }
        let potentials = sp.active().spawn_potentials.clone();
        let picked = pick(self, &potentials);
        if picked.is_some() && potentials.len() > 1 {
            self.chance(sp.pos, "the mob a trial spawner shows and spawns next is drawn by chance");
        }
        let d = picked.unwrap_or_else(empty_spawn_data);
        sp.data.next_spawn_data = Some(d.clone());
        self.trial_mark_updated(sp.pos);
        d
    }

    /// `TrialSpawnerStateData.hasMobToSpawn`.
    fn trial_has_mob_to_spawn(&mut self, sp: &mut Spawner) -> bool {
        let d = self.trial_next_spawn_data(sp);
        spawn_id(&d).is_some() || !sp.active().no_potentials()
    }

    /// `PlayerDetector.inLineOfSight`: a visual ray from `dest` back to `origin` meets nothing
    /// before the block at `origin`.
    fn trial_in_line_of_sight(&self, origin: [f64; 3], dest: [f64; 3]) -> bool {
        match self.clip(dest, origin, ClipBlock::Visual, ClipFluid::None, &NO_ENTITY) {
            None => true,
            Some(p) => p == containing(origin),
        }
    }

    /// `PlayerDetector.NO_CREATIVE_PLAYERS` with `EntitySelector.SELECT_FROM_LEVEL`: the
    /// players, but for creative ones and spectators, whose block is closer than `range` to
    /// `pos`, and that see it when `line_of_sight` asks. Player indices, in joining order.
    fn trial_detect(&self, pos: Pos, range: i32, line_of_sight: bool) -> Vec<usize> {
        self.player_indices()
            .into_iter()
            .filter(|&j| {
                block_dist_sqr(self.entities[j].block_pos(), pos) < (range as f64) * (range as f64)
                    && !self.is_creative(j)
                    && !self.is_spectator(j)
            })
            .filter(|&j| {
                let e = &self.entities[j];
                !line_of_sight || self.trial_in_line_of_sight(centre(pos), [e.pos[0], self.eye_y(j), e.pos[2]])
            })
            .collect()
    }

    /// `TrialSpawnerStateData.tryDetectPlayers`, once every 20 ticks: the players that see it
    /// are added, and one with Trial Omen or Bad Omen makes it ominous. While it cools down only
    /// a spawner that becomes ominous takes players.
    fn trial_try_detect_players(&mut self, sp: &mut Spawner, state: &str) {
        let now = self.time as i64;
        if crate::path::blocks::as_long(sp.pos).wrapping_add(now) % 20 != 0 {
            return;
        }
        let cooldown = state == "cooldown";
        if cooldown && sp.ominous {
            return;
        }
        let in_sight = self.trial_detect(sp.pos, sp.required_player_range, true);
        let mut became_ominous = false;
        if !sp.ominous && !in_sight.is_empty() {
            // `findPlayerWithOminousEffect`: the first with Trial Omen, else the last with Bad Omen.
            let mut found = None;
            for &j in &in_sight {
                if self.living(j).has_effect("minecraft:trial_omen") {
                    found = Some((j, false));
                    break;
                }
                if self.living(j).has_effect("minecraft:bad_omen") {
                    found = Some((j, true));
                }
            }
            if let Some((j, bad_omen)) = found {
                if bad_omen {
                    self.trial_transform_bad_omen(j);
                }
                self.trial_apply_ominous(sp);
                became_ominous = true;
            }
        }
        if !cooldown || became_ominous {
            let found = if sp.data.detected_players.is_empty() {
                in_sight
            } else {
                self.trial_detect(sp.pos, sp.required_player_range, false)
            };
            let mut added = false;
            for j in found {
                let id = self.saved_uuid(self.entities[j].uid);
                if !sp.data.detected_players.contains(&id) {
                    sp.data.detected_players.push(id);
                    added = true;
                }
            }
            if added {
                sp.data.next_mob_spawns_at = sp.data.next_mob_spawns_at.max(now + DETECT_PLAYER_SPAWN_BUFFER);
            }
        }
    }

    /// `TrialSpawnerStateData.transformBadOmenIntoTrialOmen`: 15 minutes of Trial Omen for each
    /// level of Bad Omen.
    fn trial_transform_bad_omen(&mut self, j: usize) {
        let Some(amplifier) = self.living(j).effect("minecraft:bad_omen").map(|e| e.amplifier + 1) else { return };
        self.living_remove_effect(j, "minecraft:bad_omen");
        let e =
            crate::living::EffectInstance::new("minecraft:trial_omen", TRIAL_OMEN_PER_BAD_OMEN_LEVEL * amplifier, 0);
        self.living_add_effect(j, e);
    }

    /// `TrialSpawner.applyOminous` with `TrialSpawnerStateData.resetAfterBecomingOminous`: the
    /// block turns ominous, its mobs are gone (dropping what they are sure to drop), and it
    /// starts over with the ominous configuration.
    fn trial_apply_ominous(&mut self, sp: &mut Spawner) {
        let now = self.time as i64;
        let s = self.get(sp.pos);
        self.set_block(sp.pos, self.p.data.with(s, "ominous", "true"), flag::ALL);
        sp.ominous = true;
        for m in sp.data.current_mobs.clone() {
            let Some(i) = self.entity_by_uuid(&m).and_then(|u| self.index_of(u)) else { continue };
            if self.is_mob(i) {
                crate::mob::kinds::drop_preserved_equipment(self, i);
            }
            // `remove(DISCARDED)`.
            self.remove_entity(i);
        }
        if !sp.ominous_config.no_potentials() {
            sp.data.next_spawn_data = None;
        }
        sp.data.total_mobs_spawned = 0;
        sp.data.current_mobs.clear();
        sp.data.next_mob_spawns_at = now + sp.ominous_config.ticks_between_spawn;
        self.trial_mark_updated(sp.pos);
        sp.data.cooldown_ends_at = now + TICKS_BETWEEN_ITEM_SPAWNERS;
    }

    /// `TrialSpawner.spawnMob`: the next mob, at a random spot it can see within its spawn
    /// range, where the spawn rules let it be. Returns the new mob's id.
    fn trial_spawn_mob(&mut self, sp: &mut Spawner) -> Option<u64> {
        let pos = sp.pos;
        let data = self.trial_next_spawn_data(sp);
        let entity = spawn_entity(&data);
        let id = self.known_entity_type(&spawn_id(&data)?)?;
        let at = match entity.get("Pos") {
            Some(Nbt::List(l)) if l.len() == 3 => {
                [nbt_f64(&l[0]).unwrap_or(0.0), nbt_f64(&l[1]).unwrap_or(0.0), nbt_f64(&l[2]).unwrap_or(0.0)]
            }
            _ => {
                let range = sp.active().spawn_range as f64;
                // RANDOM: on the level's generator, `nextDouble() - nextDouble()` for x, then
                // `nextInt(3)` for y, then the two doubles for z.
                let x = pos.x as f64 + (self.random.next_double() - self.random.next_double()) * range + 0.5;
                let y = (pos.y + self.random.next_int(3) - 1) as f64;
                let z = pos.z as f64 + (self.random.next_double() - self.random.next_double()) * range + 0.5;
                self.chance(pos, "where a trial spawner tries to put a mob is drawn by chance");
                [x, y, z]
            }
        };
        let spawn_box = self.spawn_box(&id, at, &entity)?;
        if !self.no_collision(&spawn_box, &NO_ENTITY) || !self.trial_in_line_of_sight(centre(pos), at) {
            return None;
        }
        let block_pos = containing(at);
        if !self.check_spawn_rules(&id, SpawnReason::TrialSpawner, block_pos) {
            return None;
        }
        // `CustomSpawnRules.isValidPosition`.
        if let Nbt::Compound(d) = &data
            && let Some(Nbt::Compound(r)) = d.get("custom_spawn_rules")
        {
            let (block, sky) = (light_range(r.get("block_light_limit")), light_range(r.get("sky_light_limit")));
            let b = self.block_light(block_pos);
            let s = (self.sky_light(block_pos) - self.sky_darken()).max(0);
            if !(block.0..=block.1).contains(&b) || !(sky.0..=sky.1).contains(&s) {
                return None;
            }
        }
        // `EntityType.loadEntityRecursive`.
        let uid = self.load_entity_at(&entity, Some(at))?;
        let i = self.index_of(uid)?;
        let new = self.self_and_passengers(uid);
        // RANDOM: `random.nextFloat() * 360.0F` on the level's generator, the yaw of it and then
        // of each rider.
        for u in &new {
            let yaw = self.random.next_float() * 360.0;
            if let Some(j) = self.index_of(*u) {
                self.snap_new_rot(j, yaw);
            }
        }
        if self.is_mob(i) {
            if !self.mob_check_spawn_obstruction(i) {
                self.discard_new(&new);
                return None;
            }
            // Only a spawn data naming nothing but the type gets `finalizeSpawn`.
            if entity.len() == 1 {
                let kind = self.mob_kind(i);
                kind.finalize_spawn(self, i, SpawnReason::TrialSpawner);
            }
            self.mob_mut(i).persistent = true;
            if let Nbt::Compound(d) = &data {
                self.mob_equip(i, d.get("equipment"));
            }
        }
        if self.new_uuid_taken(&new) {
            self.discard_new(&new);
            return None;
        }
        // The flames are level events for the client.
        let ctx = Context::of(Some(Source::Entity(uid)), None);
        self.game_event_at(GameEvent::EntityPlace, block_pos, ctx);
        Some(uid)
    }

    /// `TrialSpawner.ejectReward`: the table's items thrown up out of the top.
    fn trial_eject_reward(&mut self, pos: Pos, table: &str) {
        let drops = self.loot_table(table, &LootParams::origin(pos));
        for st in drops {
            let at = [pos.x as f64 + 0.5, pos.y as f64 + 1.2, pos.z as f64 + 0.5];
            self.throw_item_with(at, Dir::Up, st, 2);
        }
    }

    /// `TrialSpawnerState.spawnOminousOminousItemSpawner`: an item drawn from the ominous drops
    /// each tick, and once the time comes an ominous item spawner holding it over a player or a
    /// mob of the fight.
    fn trial_spawn_ominous_item_spawner(&mut self, sp: &mut Spawner) {
        let pos = sp.pos;
        let items = self.trial_dispensing_items(pos, &sp.active().items_to_drop_when_ominous.clone());
        let Some(item) = pick(self, &items) else { return };
        if items.len() > 1 {
            self.chance(pos, "the item an ominous trial spawner drops next is drawn by chance");
        }
        if (self.time as i64) < sp.data.cooldown_ends_at {
            return;
        }
        let Some(at) = self.trial_item_spawner_position(sp) else { return };
        self.summon_ominous_item_spawner(at, item);
        // RANDOM: `(nextFloat() - nextFloat()) * 0.2F + 1.0F`, the sound's pitch.
        self.random.next_float();
        self.random.next_float();
        sp.data.cooldown_ends_at = self.time as i64 + TICKS_BETWEEN_ITEM_SPAWNERS;
    }

    /// `TrialSpawnerStateData.getDispensingItems`: the ominous drops, from a generator seeded by
    /// the world seed and the spawner's region, one of each weighted by its count.
    fn trial_dispensing_items(&mut self, pos: Pos, table: &str) -> Vec<(crate::world::Stack, i32)> {
        let region = Pos::new(
            (pos.x as f32 / 30.0).floor() as i32,
            (pos.y as f32 / 20.0).floor() as i32,
            (pos.z as f32 / 30.0).floor() as i32,
        );
        let seed = self.world_seed.wrapping_add(crate::path::blocks::as_long(region));
        let drops = self.loot_table_seeded(table, &LootParams::origin(pos), seed);
        drops
            .into_iter()
            .map(|st| {
                let n = st.count as i32;
                (crate::world::Stack { count: 1, ..st }, n)
            })
            .collect()
    }

    /// `TrialSpawnerState.calculatePositionToSpawnSpawner`: above one of its mobs or one of the
    /// players it saw, within range.
    fn trial_item_spawner_position(&mut self, sp: &Spawner) -> Option<[f64; 3]> {
        let c = centre(sp.pos);
        let range = (sp.required_player_range as f64).powi(2);
        let near = |sim: &Sim, j: usize| {
            let p = sim.entities[j].pos;
            (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2) <= range
        };
        let find = |sim: &Sim, ids: &[Nbt]| -> Vec<usize> {
            ids.iter().filter_map(|u| sim.entity_by_uuid(u).and_then(|u| sim.index_of(u))).collect()
        };
        let players: Vec<usize> = find(self, &sp.data.detected_players)
            .into_iter()
            .filter(|&j| {
                self.is_player(j) && !self.is_creative(j) && !self.is_spectator(j) && self.is_alive(j) && near(self, j)
            })
            .collect();
        if players.is_empty() {
            return None;
        }
        let mobs: Vec<usize> =
            find(self, &sp.data.current_mobs).into_iter().filter(|&j| self.is_alive(j) && near(self, j)).collect();
        // RANDOM: `random.nextBoolean()`, its mobs or the players; then `Util.getRandom` among
        // more than one.
        let list = if self.random.next_bool() { mobs } else { players };
        let j = match list.len() {
            0 => return None,
            1 => list[0],
            n => list[self.random.next_int(n as i32) as usize],
        };
        self.chance(sp.pos, "whom an ominous trial spawner drops its item over is drawn by chance");
        // `calculatePositionAbove`.
        let from = self.entities[j].pos;
        // RANDOM: `nextInt(4)`, how far above its head.
        let up = self.entities[j].size().1 + 2.0 + self.random.next_int(4) as f32;
        let to = [from[0], from[1] + up as f64, from[2]];
        let hit = self.clip(from, to, ClipBlock::Visual, ClipFluid::None, &NO_ENTITY).unwrap_or_else(|| containing(to));
        let below = hit.below();
        if !self.collision_boxes(self.get(below), below, &NO_ENTITY).is_empty() {
            return None;
        }
        Some([hit.x as f64 + 0.5, hit.y as f64 - 0.5, hit.z as f64 + 0.5])
    }
}

/// `TrialSpawnerStateData.resetStatistics`.
fn trial_reset_statistics(d: &mut StateData) {
    d.detected_players.clear();
    d.total_mobs_spawned = 0;
    d.next_mob_spawns_at = 0;
    d.cooldown_ends_at = 0;
}

/// NBT as JSON, for a configuration written out in a block entity's tag.
fn nbt_json(n: &Nbt) -> Value {
    match n {
        Nbt::Byte(b) => Value::from(*b),
        Nbt::Short(v) => Value::from(*v),
        Nbt::Int(v) => Value::from(*v),
        Nbt::Long(v) => Value::from(*v),
        Nbt::Float(v) => Value::from(*v),
        Nbt::Double(v) => Value::from(*v),
        Nbt::String(v) => Value::from(v.clone()),
        Nbt::List(l) => Value::Array(l.iter().map(nbt_json).collect()),
        Nbt::Compound(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), nbt_json(v))).collect()),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::living::Slot;
    use rdk_core::data::GameData;
    use rdk_core::nbt::from_snbt;
    use std::sync::Arc;

    const AT: Pos = Pos::new(0, 1, 0);

    /// A dark stone room with a trial spawner of tag `tag` in it, whose equipment table
    /// `test:gear` gives the same stacks every time.
    fn room(state: &str, tag: &str) -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut data = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        data.settings.game_rules.insert("spawn_mobs".into(), "true".into());
        let item = |id: &str, n: i32| {
            serde_json::json!({ "rolls": 1, "entries": [{ "type": "minecraft:item", "name": id,
                "modifier": { "type": "minecraft:set_count", "count": n } }] })
        };
        let pools = [
            item("minecraft:diamond", 3), item("minecraft:iron_sword", 1), item("minecraft:iron_helmet", 1),
            item("minecraft:golden_helmet", 1), item("minecraft:shield", 1), item("minecraft:iron_boots", 0),
        ];
        data.loot_tables.insert("test:gear".into(), serde_json::json!({ "type": "minecraft:equipment", "pools": pools }));
        let mut rules = crate::Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(Arc::new(data), rules);
        sim.seed(1);
        let id = |sim: &Sim, b: &str| sim.p.data.id_of(&rdk_core::BlockState::parse(b).unwrap()).unwrap();
        let stone = id(&sim, "stone");
        for x in -9i32..=9 {
            for z in -9i32..=9 {
                for y in 0..=6 {
                    if y == 0 || y == 6 || x.abs() == 9 || z.abs() == 9 {
                        sim.put(Pos::new(x, y, z), stone);
                    }
                }
            }
        }
        let s = id(&sim, state);
        sim.put(AT, s);
        sim.load_block_entity(AT, from_snbt(tag).unwrap());
        sim
    }

    const WAITING: &str = "trial_spawner[ominous=false,trial_spawner_state=waiting_for_players]";
    const ACTIVE: &str = "trial_spawner[ominous=false,trial_spawner_state=active]";

    /// `spawnMob` with `spawn_data` of the given SNBT.
    fn spawn(data: &str) -> (Sim, Option<usize>) {
        let mut sim = room(WAITING, &format!("{{spawn_data:{data}}}"));
        let mut sp = sim.trial_load(AT, false);
        let i = sim.trial_spawn_mob(&mut sp).and_then(|u| sim.index_of(u));
        (sim, i)
    }

    /// `EquipmentUser.equip`: `resolveSlot` puts what is not equippable in the main hand, fills a
    /// slot once, and passes over an empty stack; only a slot with a chance takes one.
    #[test]
    fn an_equipment_table_dresses_the_mob() {
        let worn = |sim: &Sim, i: usize| -> Vec<(Slot, String, u32)> {
            let on = |s: &Slot| sim.living(i).item(*s).map(|st| (*s, st.item.clone(), st.count));
            Slot::ALL.iter().filter_map(on).collect()
        };
        let want = [
            (Slot::MainHand, "minecraft:diamond".to_string(), 3),
            (Slot::OffHand, "minecraft:shield".to_string(), 1),
            (Slot::Head, "minecraft:iron_helmet".to_string(), 1),
        ];
        let base = "entity:{id:\"minecraft:husk\",Pos:[3.5d,1d,0.5d]}";
        let (sim, i) = spawn(&format!("{{{base},equipment:{{loot_table:\"test:gear\",slot_drop_chances:{{head:0.5f}}}}}}"));
        let i = i.expect("a husk");
        assert_eq!(worn(&sim, i), want);
        assert!(sim.mob(i).persistent);
        let chances = |sim: &Sim, i: usize| [Slot::MainHand, Slot::Head, Slot::Feet].map(|s| sim.mob(i).drop_chances[s as usize]);
        assert_eq!(chances(&sim, i), [0.085, 0.5, 0.085]);
        // One number is every slot's, but only a filled slot takes it.
        let (sim, i) = spawn(&format!("{{{base},equipment:{{loot_table:\"test:gear\",slot_drop_chances:0f}}}}"));
        assert_eq!(chances(&sim, i.unwrap()), [0.0, 0.0, 0.085]);
        let (sim, i) = spawn(&format!("{{{base}}}"));
        assert_eq!(worn(&sim, i.unwrap()), []);

        // `BaseSpawner` equips its mobs too.
        let mut sim = room("spawner", &format!("{{SpawnData:{{{base},equipment:{{loot_table:\"test:gear\"}}}},Delay:0s,SpawnCount:1s}}"));
        sim.add_player([-5.5, 1.0, 0.5], &crate::PlayerOptions::default());
        sim.spawner_tick(AT);
        let i = (0..sim.entities.len()).find(|&i| sim.entity_type_id(i) == "minecraft:husk").expect("a husk");
        assert_eq!(worn(&sim, i), want);
        assert_eq!(chances(&sim, i), [0.085; 3]);
    }

    /// The table of an ominous trial chamber spawner: a sword in the hand, dropped never.
    #[test]
    fn an_ominous_chambers_mob_holds_a_sword() {
        let mut sim = room(WAITING, "{ominous_config:\"minecraft:trial_chamber/melee/zombie/ominous\"}");
        let mut sp = sim.trial_load(AT, true);
        let i = (0..50).find_map(|_| sim.trial_spawn_mob(&mut sp)).and_then(|u| sim.index_of(u)).expect("a zombie");
        let held = sim.living(i).item(Slot::MainHand).expect("a sword").item.clone();
        assert!(["minecraft:iron_sword", "minecraft:diamond_sword"].contains(&held.as_str()), "{held}");
        assert_eq!(sim.mob(i).drop_chances[Slot::MainHand as usize], 0.0);
    }

    /// `loadEntityRecursive` turns the mob and then its rider, one `nextFloat() * 360` of the
    /// level's generator each, puts both at the spot, and nothing is drawn for a saved `Pos`.
    #[test]
    fn a_mob_and_its_rider_are_loaded_and_turned_in_order() {
        let mut sim = room(
            WAITING,
            "{spawn_data:{entity:{id:\"minecraft:zombie\",Pos:[3.5d,1d,0.5d],Health:7f,Passengers:[{id:\"minecraft:husk\",Health:3f}]}}}",
        );
        let mut sp = sim.trial_load(AT, false);
        let mut random = sim.random.clone();
        let want = [random.next_float() * 360.0, random.next_float() * 360.0];
        let uid = sim.trial_spawn_mob(&mut sp).expect("a zombie");
        let i = sim.index_of(uid).unwrap();
        let rider = sim.index_of(sim.entities[i].passengers[0]).unwrap();
        assert_eq!([sim.living(i).y_rot, sim.living(rider).y_rot], want);
        assert_eq!([sim.living(i).health, sim.living(rider).health], [7.0, 3.0]);
        assert_eq!(sim.random.next_long(), random.next_long());
        assert_eq!((sim.mob(i).persistent, sim.mob(rider).persistent), (true, false));
    }

    /// `CustomSpawnRules` are read as `InclusiveRange.INT` does, on top of the type's own rules.
    /// The room is dark but for the spawner's own light, 4 while it waits.
    #[test]
    fn custom_spawn_rules_limit_the_light() {
        let made = |limit: &str| {
            let entity = "entity:{id:\"minecraft:zombie\",Pos:[3.5d,1d,0.5d]}";
            spawn(&format!("{{{entity},custom_spawn_rules:{{block_light_limit:{limit}}}}}")).1.is_some()
        };
        for yes in ["{min_inclusive:0,max_inclusive:9}", "[0,9]", "[I;0,9]", "{max_inclusive:0}"] {
            assert!(made(yes), "{yes}");
        }
        for no in ["15", "{min_inclusive:9,max_inclusive:15}", "[9,15]", "[I;9,15]"] {
            assert!(!made(no), "{no}");
        }
    }

    /// `current_mobs` are found by the UUIDs they were saved with, whichever is loaded first: with
    /// all six out it waits for them to die.
    #[test]
    fn a_saved_mob_is_still_one_of_its_mobs() {
        let tag = "{normal_config:\"minecraft:trial_chamber/melee/zombie/normal\",total_mobs_spawned:6,
            registered_players:[[I;9,9,9,9]],current_mobs:[[I;1,2,3,4]]}";
        let zombie = from_snbt("{id:zombie,UUID:[I;1,2,3,4],NoAI:1b,PersistenceRequired:1b}").unwrap();
        for mob_first in [true, false] {
            let mut sim = room(ACTIVE, if mob_first { "{}" } else { tag });
            let uid = sim.load_entity(&zombie, Some([3.5, 1.0, 0.5])).unwrap();
            if mob_first {
                sim.load_block_entity(AT, from_snbt(tag).unwrap());
            }
            let state = |sim: &Sim| sim.p.data.get(sim.get(AT), "trial_spawner_state").unwrap().to_string();
            sim.run(5);
            assert_eq!(state(&sim), "active", "{mob_first}");
            sim.damage_entity(uid, "minecraft:generic_kill", 1000.0);
            sim.run(2);
            assert_eq!(state(&sim), "waiting_for_reward_ejection", "{mob_first}");
        }
    }

    /// `EntityType.by` finds no type: it shows no mob and stays inactive, and a plain spawner
    /// draws only its next delay and spawn data.
    #[test]
    fn an_unknown_type_is_never_tried() {
        let mut sim = room("trial_spawner[ominous=false,trial_spawner_state=inactive]", "{spawn_data:{entity:{id:\"no_such\"}}}");
        sim.run(3);
        assert_eq!(sim.p.data.get(sim.get(AT), "trial_spawner_state"), Some("inactive"));
        let mut sim = room("spawner", "{SpawnData:{entity:{id:\"no_such\"}},Delay:0s}");
        sim.add_player([-5.5, 1.0, 0.5], &crate::PlayerOptions::default());
        let mut random = sim.random.clone();
        sim.spawner_tick(AT);
        (random.next_int(600), random.next_int(1));
        assert_eq!(sim.random.next_long(), random.next_long());
    }
}
