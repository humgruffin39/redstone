//! The data lives in the block entity's saved tag, read and written back each time the vault runs.

use crate::Sim;
use crate::level::flag;
use crate::living::Slot;
use crate::loot::LootParams;
use crate::trial_spawner::{block_dist_sqr, uuid_list};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

type NbtMap = std::collections::HashMap<String, Nbt>;

const MAX_REWARD_PLAYERS: usize = 128;
const UNLOCKING_DELAY_TICKS: i64 = 14;
/// The delays before the first ejection, between ejections, after the last, and between looks for
/// players are all the same.
const STATE_DELAY: i64 = 20;
const DISPLAY_CYCLE_TICK_RATE: i64 = 20;

struct Config {
    loot_table: String,
    activation_range: f64,
    deactivation_range: f64,
    /// `None` is `ItemStack.EMPTY`.
    key_item: Option<Stack>,
    override_loot_table_to_display: Option<String>,
}

#[derive(Default)]
struct ServerData {
    rewarded_players: Vec<Nbt>,
    state_updating_resumes_at: i64,
    items_to_eject: Vec<Stack>,
    total_ejections_needed: i32,
    dirty: bool,
}

impl ServerData {
    fn pause_until(&mut self, at: i64) {
        self.state_updating_resumes_at = at;
        self.dirty = true;
    }

    fn next_item(&self) -> Option<Stack> {
        self.items_to_eject.last().cloned()
    }
}

/// `rest` holds the fields the server never changes.
#[derive(Default)]
struct SharedData {
    display_item: Option<Stack>,
    connected_players: Vec<Nbt>,
    rest: NbtMap,
    dirty: bool,
}

impl SharedData {
    fn set_display(&mut self, item: Option<Stack>) {
        if self.display_item != item {
            self.display_item = item;
            self.dirty = true;
        }
    }
}

fn compound(n: Option<Nbt>) -> NbtMap {
    match n {
        Some(Nbt::Compound(m)) => m,
        _ => NbtMap::new(),
    }
}

fn number(n: Option<&Nbt>) -> Option<f64> {
    n.and_then(crate::spawner::nbt_f64)
}

fn string(n: Option<&Nbt>) -> Option<String> {
    match n {
        Some(Nbt::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn can_eject_reward(config: &Config, state: &str) -> bool {
    config.key_item.is_some() && state != "inactive"
}

impl Sim {
    /// `VaultConfig.DEFAULT` also replaces a config the codec refuses, as one with an activation
    /// range beyond the deactivation range.
    fn vault_config(&self, pos: Pos) -> Config {
        let default = || Config {
            loot_table: "minecraft:chests/trial_chambers/reward".to_string(),
            activation_range: 4.0,
            deactivation_range: 4.5,
            key_item: Some(self.stack_of("minecraft:trial_key")),
            override_loot_table_to_display: None,
        };
        let Some(Nbt::Compound(m)) = self.be_tag(pos, "config") else { return default() };
        let d = default();
        let c = Config {
            loot_table: string(m.get("loot_table")).unwrap_or(d.loot_table),
            activation_range: number(m.get("activation_range")).unwrap_or(d.activation_range),
            deactivation_range: number(m.get("deactivation_range")).unwrap_or(d.deactivation_range),
            key_item: m.get("key_item").and_then(|k| self.stack_from_nbt(k)),
            override_loot_table_to_display: string(m.get("override_loot_table_to_display")),
        };
        if c.activation_range > c.deactivation_range { default() } else { c }
    }

    fn vault_server_data(&self, pos: Pos) -> ServerData {
        let m = compound(self.be_tag(pos, "server_data"));
        let items = match m.get("items_to_eject") {
            Some(Nbt::List(l)) => l.iter().filter_map(|n| self.stack_from_nbt(n)).collect(),
            _ => Vec::new(),
        };
        ServerData {
            rewarded_players: uuid_list(m.get("rewarded_players").cloned()),
            state_updating_resumes_at: match m.get("state_updating_resumes_at") {
                Some(Nbt::Long(n)) => *n,
                Some(n) => crate::spawner::nbt_int(n).unwrap_or(0) as i64,
                None => 0,
            },
            items_to_eject: items,
            total_ejections_needed: m.get("total_ejections_needed").and_then(crate::spawner::nbt_int).unwrap_or(0),
            dirty: false,
        }
    }

    fn vault_shared_data(&self, pos: Pos) -> SharedData {
        let mut rest = compound(self.be_tag(pos, "shared_data"));
        let display_item = rest.remove("display_item").and_then(|n| self.stack_from_nbt(&n));
        let connected_players = uuid_list(rest.remove("connected_players"));
        SharedData { display_item, connected_players, rest, dirty: false }
    }

    /// A field at its default is left out.
    fn vault_store(&mut self, pos: Pos, server: &ServerData, shared: &SharedData) {
        let mut s = NbtMap::new();
        if !server.rewarded_players.is_empty() {
            s.insert("rewarded_players".into(), Nbt::List(server.rewarded_players.clone()));
        }
        if server.state_updating_resumes_at != 0 {
            s.insert("state_updating_resumes_at".into(), Nbt::Long(server.state_updating_resumes_at));
        }
        if !server.items_to_eject.is_empty() {
            let items = server.items_to_eject.iter().map(crate::held::stack_to_nbt).collect();
            s.insert("items_to_eject".into(), Nbt::List(items));
        }
        if server.total_ejections_needed != 0 {
            s.insert("total_ejections_needed".into(), Nbt::Int(server.total_ejections_needed));
        }
        let mut h = shared.rest.clone();
        if let Some(st) = &shared.display_item {
            h.insert("display_item".into(), crate::held::stack_to_nbt(st));
        }
        if !shared.connected_players.is_empty() {
            h.insert("connected_players".into(), Nbt::List(shared.connected_players.clone()));
        }
        self.set_be_tag(pos, "server_data", Some(Nbt::Compound(s)));
        self.set_be_tag(pos, "shared_data", Some(Nbt::Compound(h)));
    }

    pub(crate) fn vault_tick(&mut self, pos: Pos, s: StateId) {
        let state = self.p.data.get(s, "vault_state").unwrap_or("inactive").to_string();
        let now = self.time as i64;
        let config = self.vault_config(pos);
        let mut server = self.vault_server_data(pos);
        let mut shared = self.vault_shared_data(pos);
        // Set when a key was put in since the last tick.
        if let Some(uid) = self.bes.get(pos).map(|b| b.uid) {
            server.dirty |= self.vaults_dirty.remove(&uid).is_some();
        }
        if now % DISPLAY_CYCLE_TICK_RATE == 0 && state == "active" {
            self.vault_cycle_display(pos, &state, &config, &mut shared);
        }
        if now >= server.state_updating_resumes_at {
            let next = self.vault_tick_and_get_next(pos, &state, &config, &mut server, &mut shared);
            if next != state {
                self.vault_set_state(pos, next, &config, &mut shared);
            }
        }
        self.vault_store(pos, &server, &shared);
        if server.dirty || shared.dirty {
            self.block_entity_changed(pos);
        }
    }

    fn vault_tick_and_get_next(
        &mut self,
        pos: Pos,
        state: &str,
        config: &Config,
        server: &mut ServerData,
        shared: &mut SharedData,
    ) -> &'static str {
        let now = self.time as i64;
        match state {
            "inactive" => self.vault_update_state_for_connected_players(pos, server, shared, config.activation_range),
            "unlocking" => {
                server.pause_until(now + STATE_DELAY);
                "ejecting"
            }
            "ejecting" => {
                let Some(item) = server.items_to_eject.pop() else {
                    server.total_ejections_needed = 0;
                    server.dirty = true;
                    return self.vault_update_state_for_connected_players(
                        pos,
                        server,
                        shared,
                        config.deactivation_range,
                    );
                };
                server.dirty = true;
                let at = [pos.x as f64 + 0.5, pos.y as f64 + 1.2, pos.z as f64 + 0.5];
                self.throw_item_with(at, Dir::Up, item, 2);
                shared.set_display(server.next_item());
                server.pause_until(now + STATE_DELAY);
                "ejecting"
            }
            _ => self.vault_update_state_for_connected_players(pos, server, shared, config.deactivation_range),
        }
    }

    fn vault_update_state_for_connected_players(
        &mut self,
        pos: Pos,
        server: &mut ServerData,
        shared: &mut SharedData,
        range: f64,
    ) -> &'static str {
        self.vault_update_connected_players(pos, server, shared, range);
        server.pause_until(self.time as i64 + STATE_DELAY);
        if shared.connected_players.is_empty() { "inactive" } else { "active" }
    }

    /// `PlayerDetector.INCLUDING_CREATIVE_PLAYERS`.
    fn vault_update_connected_players(&mut self, pos: Pos, server: &ServerData, shared: &mut SharedData, range: f64) {
        let now: Vec<Nbt> = self
            .player_indices()
            .into_iter()
            .filter(|&j| block_dist_sqr(self.entities[j].block_pos(), pos) < range * range && !self.is_spectator(j))
            .map(|j| self.saved_uuid(self.entities[j].uid))
            .filter(|u| !server.rewarded_players.contains(u))
            .collect();
        let same =
            now.len() == shared.connected_players.len() && now.iter().all(|u| shared.connected_players.contains(u));
        if !same {
            shared.connected_players = now;
            shared.dirty = true;
        }
    }

    /// `onTransition` changes data only on entering these two states.
    fn vault_set_state(&mut self, pos: Pos, to: &str, config: &Config, shared: &mut SharedData) {
        let s = self.get(pos);
        self.set_block(pos, self.p.data.with(s, "vault_state", to), flag::ALL);
        match to {
            "inactive" => shared.set_display(None),
            "active" if shared.display_item.is_none() => self.vault_cycle_display(pos, to, config, shared),
            _ => {}
        }
    }

    fn vault_cycle_display(&mut self, pos: Pos, state: &str, config: &Config, shared: &mut SharedData) {
        if !can_eject_reward(config, state) {
            shared.set_display(None);
            return;
        }
        let table = config.override_loot_table_to_display.clone().unwrap_or_else(|| config.loot_table.clone());
        let results = self.loot_table_level(&table, &LootParams::origin(pos));
        let item = if results.is_empty() {
            None
        } else {
            let n = self.random.next_int(results.len() as i32) as usize;
            if results.len() > 1 {
                self.chance(pos, "the item a vault shows is drawn by chance");
            }
            Some(results[n].clone()).filter(|st| st.count > 0)
        };
        shared.set_display(item);
    }

    /// As in `ServerPlayerGameMode.useItemOn`, a spectator, or a crouching player holding
    /// something, does not use the block. Returns whether the click was used.
    pub fn use_vault(&mut self, pos: Pos, player: u64, hand: Slot) -> bool {
        let Some(j) = self.index_of(player).filter(|&j| self.is_player(j)) else { return false };
        let s = self.get(pos);
        let holding = self.living(j).item(Slot::MainHand).is_some() || self.living(j).item(Slot::OffHand).is_some();
        let crouching = self.player_state(j).is_some_and(|p| p.crouching);
        if self.is_spectator(j) || crouching && holding || !self.p.info(s).is_a("VaultBlock") {
            return false;
        }
        let Some(held) = self.living(j).item(hand).cloned() else { return false };
        if self.p.data.get(s, "vault_state") != Some("active") || self.bes.get(pos).is_none() {
            return false;
        }
        self.vault_try_insert_key(pos, j, hand, &held);
        true
    }

    fn vault_try_insert_key(&mut self, pos: Pos, j: usize, hand: Slot, held: &Stack) {
        let s = self.get(pos);
        let state = self.p.data.get(s, "vault_state").unwrap_or("inactive").to_string();
        let config = self.vault_config(pos);
        if !can_eject_reward(&config, &state) {
            return;
        }
        let Some(key) = config.key_item.clone() else { return };
        if !crate::mob::inventory::same_item_same_components(held, &key) || held.count < key.count {
            return;
        }
        let mut server = self.vault_server_data(pos);
        let mut shared = self.vault_shared_data(pos);
        let who = self.saved_uuid(self.entities[j].uid);
        if server.rewarded_players.contains(&who) {
            return;
        }
        let params = LootParams {
            tool: Some(held.clone()),
            entity: true,
            this: Some(j),
            luck: self.living(j).attributes.value("minecraft:luck") as f32,
            ..LootParams::origin(pos)
        };
        let items: Vec<Stack> =
            self.loot_table(&config.loot_table, &params).into_iter().filter(|st| st.count > 0).collect();
        if items.is_empty() {
            return;
        }
        self.award_used(j, &held.item);
        if !self.is_creative(j) {
            let l = self.living_mut(j);
            if let Some(st) = l.equipment[hand as usize].as_mut() {
                st.count = st.count.saturating_sub(key.count);
                if st.count == 0 {
                    l.equipment[hand as usize] = None;
                }
            }
        }
        server.total_ejections_needed = items.len() as i32;
        server.items_to_eject = items;
        server.dirty = true;
        shared.set_display(server.next_item());
        server.pause_until(self.time as i64 + UNLOCKING_DELAY_TICKS);
        self.vault_set_state(pos, "unlocking", &config, &mut shared);
        server.rewarded_players.push(who);
        if server.rewarded_players.len() > MAX_REWARD_PLAYERS {
            server.rewarded_players.remove(0);
        }
        self.vault_update_connected_players(pos, &server, &mut shared, config.deactivation_range);
        self.vault_store(pos, &server, &shared);
        if (server.dirty || shared.dirty)
            && let Some(uid) = self.bes.get(pos).map(|b| b.uid)
        {
            self.vaults_dirty.insert(uid, ());
        }
    }
}
