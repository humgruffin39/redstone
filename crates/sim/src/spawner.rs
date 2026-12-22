//! Monster spawners (`BaseSpawner`, as a spawner block and a spawner minecart run it): with a player near, the
//! delay counts down, then up to `SpawnCount` mobs of the next spawn data are tried at random
//! spots around the block, as many as the spawn rules and the crowd near allow.

use crate::Sim;
use crate::entity::CollCtx;
use crate::load::Map;
use crate::mob::SpawnReason;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

pub(crate) fn nbt_int(v: &Nbt) -> Option<i32> {
    match v {
        Nbt::Byte(n) => Some(*n as i32),
        Nbt::Short(n) => Some(*n as i32),
        Nbt::Int(n) => Some(*n),
        Nbt::Long(n) => Some(*n as i32),
        _ => None,
    }
}

pub(crate) fn nbt_f64(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Float(n) => Some(*n as f64),
        Nbt::Double(n) => Some(*n),
        n => nbt_int(n).map(|n| n as f64),
    }
}

/// An `InclusiveRange<Integer>` as `InclusiveRange.INT` reads it: one number, a list of two, or
/// both `min_inclusive` and `max_inclusive`. Missing or anything else, it is 0 to 15.
pub(crate) fn light_range(v: Option<&Nbt>) -> (i32, i32) {
    let ends = match v {
        Some(Nbt::Compound(m)) => m.get("min_inclusive").and_then(nbt_int).zip(m.get("max_inclusive").and_then(nbt_int)),
        Some(Nbt::List(l)) if l.len() == 2 => nbt_int(&l[0]).zip(nbt_int(&l[1])),
        Some(Nbt::IntArray(a)) if a.len() == 2 => Some((a[0], a[1])),
        Some(n) => nbt_int(n).map(|n| (n, n)),
        None => None,
    };
    ends.filter(|(min, max)| min <= max).unwrap_or((0, 15))
}

/// `EntityType.Builder.spawnDimensionsScale`: only slimes, magma cubes and sulfur cubes set it.
pub(crate) fn spawn_dimensions_scale(id: &str) -> f32 {
    match id {
        "minecraft:slime" | "minecraft:magma_cube" => 4.0,
        "minecraft:sulfur_cube" => 2.0,
        _ => 1.0,
    }
}

/// Where a spawner keeps its data: a spawner block's entity, or a spawner minecart by entity id.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Host {
    Block(Pos),
    Cart(u64),
}

impl Sim {
    /// A field of the spawner's saved data.
    fn spawner_field(&self, host: Host, key: &str) -> Option<Nbt> {
        match host {
            Host::Block(p) => self.be_tag(p, key),
            Host::Cart(uid) => match self.index_of(uid).map(|i| &self.entities[i].kind) {
                Some(crate::entity::EntityKind::Minecart(c)) => match &c.spawner {
                    Nbt::Compound(m) => m.get(key).cloned(),
                    _ => None,
                },
                _ => None,
            },
        }
    }

    /// Sets or, with `None`, removes a field of the spawner's saved data.
    fn set_spawner_field(&mut self, host: Host, key: &str, v: Option<Nbt>) {
        match host {
            Host::Block(p) => self.set_be_tag(p, key, v),
            Host::Cart(uid) => {
                let Some(i) = self.index_of(uid) else { return };
                let crate::entity::EntityKind::Minecart(c) = &mut self.entities[i].kind else { return };
                if !matches!(c.spawner, Nbt::Compound(_)) {
                    c.spawner = Nbt::Compound(Default::default());
                }
                if let Nbt::Compound(m) = &mut c.spawner {
                    match v {
                        Some(v) => _ = m.insert(key.to_string(), v),
                        None => _ = m.remove(key),
                    }
                }
            }
        }
    }

    /// A number field of the spawner's tag, as `ValueInput.getIntOr` reads it.
    fn spawner_int(&self, host: Host, key: &str, default: i32) -> i32 {
        self.spawner_field(host, key).as_ref().and_then(nbt_int).unwrap_or(default)
    }

    /// `SpawnPotentials` with their weights; missing, the one entry `load` makes of the saved
    /// `SpawnData` (or an empty one). Each comes with its place in the saved list.
    fn spawner_potentials(&self, host: Host) -> Vec<(Option<usize>, Nbt, i32)> {
        match self.spawner_field(host, "SpawnPotentials") {
            Some(Nbt::List(l)) => l
                .into_iter()
                .enumerate()
                .filter_map(|(k, e)| match e {
                    Nbt::Compound(m) => {
                        let w = m.get("weight").and_then(nbt_int)?;
                        m.get("data").cloned().map(|d| (Some(k), d, w))
                    }
                    _ => None,
                })
                .filter(|(_, _, w)| *w > 0)
                .collect(),
            _ => {
                let empty = || Nbt::Compound([("entity".to_string(), Nbt::Compound(Default::default()))].into_iter().collect());
                vec![(None, self.spawner_field(host, "SpawnData").unwrap_or_else(empty), 1)]
            }
        }
    }

    /// A block's spawner that never loaded a tag has no potentials, from which nothing is drawn.
    /// It is written down before anything else of the tag is, which would look like a loaded one.
    fn spawner_unloaded(&mut self, pos: Pos) {
        if self.bes.get(pos).is_some_and(|be| be.nbt.is_none()) {
            self.set_be_tag(pos, "SpawnPotentials", Some(Nbt::List(Vec::new())));
        }
    }

    /// `WeightedList.getRandom` of the spawn potentials. A block's spawner keeps which it was.
    fn spawner_pick(&mut self, host: Host, pos: Pos) -> Option<Nbt> {
        let list = self.spawner_potentials(host);
        let total: i32 = list.iter().map(|(_, _, w)| w).sum();
        if total <= 0 {
            return None;
        }
        // RANDOM: `random.nextInt(totalWeight)` on the level's generator.
        let mut n = self.random.next_int(total);
        if list.len() > 1 {
            self.chance(pos, "which mob a spawner spawns next is drawn by chance");
        }
        for (k, d, w) in list {
            n -= w;
            if n < 0 {
                if let Host::Block(p) = host
                    && let Some(be) = self.bes.get_mut(p)
                {
                    be.drawn_spawn = k.map(|k| (k, d.clone()));
                }
                return Some(d);
            }
        }
        None
    }

    /// `BaseSpawner.getOrCreateNextSpawnData`.
    fn spawner_next_spawn_data(&mut self, host: Host, pos: Pos) -> Nbt {
        if let Some(d) = self.spawner_field(host, "SpawnData") {
            return d;
        }
        let d = self.spawner_pick(host, pos).unwrap_or_else(|| Nbt::Compound(Default::default()));
        self.set_spawner_field(host, "SpawnData", Some(d.clone()));
        d
    }

    /// `SpawnerBlockEntity.setEntityId`, as a spawn egg used on a spawner does: its next spawn
    /// data, drawn from its potentials if it has none, names the type. `setEntityData` also merges
    /// `extra` into it. Spawn data drawn since it was loaded is an entry of its potentials, which
    /// then names the type too.
    pub(crate) fn spawner_set_entity(&mut self, pos: Pos, type_id: &str, extra: &Nbt) {
        let host = Host::Block(pos);
        self.spawner_unloaded(pos);
        let mut data = match self.spawner_next_spawn_data(host, pos) {
            Nbt::Compound(m) => m,
            _ => Default::default(),
        };
        let mut entity = match data.remove("entity") {
            Some(Nbt::Compound(m)) => m,
            _ => Default::default(),
        };
        entity.insert("id".to_string(), Nbt::String(type_id.to_string()));
        let mut entity = Nbt::Compound(entity);
        crate::commands::merge_into(&mut entity, extra);
        data.insert("entity".to_string(), entity);
        let data = Nbt::Compound(data);
        if let Some((k, drawn)) = self.bes.get(pos).and_then(|be| be.drawn_spawn.clone())
            && self.spawner_field(host, "SpawnData").as_ref() == Some(&drawn)
            && let Some(Nbt::List(mut l)) = self.spawner_field(host, "SpawnPotentials")
            && let Some(Nbt::Compound(m)) = l.get_mut(k)
            && m.get("data") == Some(&drawn)
        {
            m.insert("data".to_string(), data.clone());
            self.set_be_tag(pos, "SpawnPotentials", Some(Nbt::List(l)));
            if let Some(be) = self.bes.get_mut(pos) {
                be.drawn_spawn = Some((k, data.clone()));
            }
        }
        self.set_spawner_field(host, "SpawnData", Some(data));
        self.block_entity_changed(pos);
    }

    /// `BaseSpawner.delay`: a new delay between the minimum and maximum, the next spawn data
    /// drawn, and block event 1, which only the client acts on.
    fn spawner_delay(&mut self, host: Host, pos: Pos) {
        let min = self.spawner_int(host, "MinSpawnDelay", 200);
        let max = self.spawner_int(host, "MaxSpawnDelay", 800);
        let delay = if max <= min {
            min
        } else {
            // RANDOM: `random.nextInt(maxSpawnDelay - minSpawnDelay)` on the level's generator.
            let d = min + self.random.next_int(max - min);
            self.chance(pos, "a spawner's next delay is drawn by chance");
            d
        };
        self.set_spawner_field(host, "Delay", Some(Nbt::Short(delay as i16)));
        if let Some(d) = self.spawner_pick(host, pos) {
            self.set_spawner_field(host, "SpawnData", Some(d));
        }
        // `broadcastEvent`: a block event for a block, an entity event for a minecart.
        if let Host::Block(at) = host {
            let s = self.get(at);
            let block = self.block(s);
            self.block_event(at, block, 1, 0);
        }
    }

    /// `Level.hasNearbyAlivePlayer`: a living player that is no spectator closer than `range`
    /// to `at`, or anywhere for a negative range.
    pub(crate) fn has_nearby_alive_player(&self, at: [f64; 3], range: f64) -> bool {
        self.player_indices().into_iter().any(|j| {
            if self.is_spectator(j) || !self.entities[j].alive || self.living(j).health <= 0.0 {
                return false;
            }
            let p = self.entities[j].pos;
            let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
            range < 0.0 || d < range * range
        })
    }

    /// Sets spawner minecart `uid`'s spawner data, as its saved `Delay`, `SpawnData` and the
    /// rest would.
    pub fn set_minecart_spawner(&mut self, uid: u64, data: Nbt) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        match &mut self.entities[i].kind {
            crate::entity::EntityKind::Minecart(c) if c.kind == crate::minecart::CartKind::Spawner => {
                c.spawner = data;
                true
            }
            _ => false,
        }
    }

    /// `SpawnerBlockEntity.serverTick`.
    pub(crate) fn spawner_tick(&mut self, pos: Pos) {
        self.spawner_unloaded(pos);
        self.base_spawner_tick(Host::Block(pos), pos);
    }

    /// `BaseSpawner.serverTick` of the spawner kept by `host`, at `pos`.
    pub(crate) fn base_spawner_tick(&mut self, host: Host, pos: Pos) {
        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let range = self.spawner_int(host, "RequiredPlayerRange", 16) as f64;
        if !self.has_nearby_alive_player(centre, range) || self.game_rule("spawner_blocks_work") == Some("false") {
            return;
        }
        if self.spawner_int(host, "Delay", 20) == -1 {
            self.spawner_delay(host, pos);
        }
        let delay = self.spawner_int(host, "Delay", 20);
        if delay > 0 {
            self.set_spawner_field(host, "Delay", Some(Nbt::Short((delay - 1) as i16)));
            return;
        }
        let data = self.spawner_next_spawn_data(host, pos);
        let Nbt::Compound(data) = data else { return self.spawner_delay(host, pos) };
        let entity = match data.get("entity") {
            Some(Nbt::Compound(e)) => e.clone(),
            _ => Default::default(),
        };
        let custom = match data.get("custom_spawn_rules") {
            Some(Nbt::Compound(r)) => Some((light_range(r.get("block_light_limit")), light_range(r.get("sky_light_limit")))),
            _ => None,
        };
        let count = self.spawner_int(host, "SpawnCount", 4);
        let spawn_range = self.spawner_int(host, "SpawnRange", 4) as f64;
        let max_nearby = self.spawner_int(host, "MaxNearbyEntities", 6);
        let mut delayed = false;
        for _ in 0..count {
            // `EntityType.by`: no known type puts it off.
            let id = match entity.get("id") {
                Some(Nbt::String(id)) => self.known_entity_type(id),
                _ => None,
            };
            let Some(id) = id else { return self.spawner_delay(host, pos) };
            let at = match entity.get("Pos") {
                Some(Nbt::List(l)) if l.len() == 3 => {
                    [nbt_f64(&l[0]).unwrap_or(0.0), nbt_f64(&l[1]).unwrap_or(0.0), nbt_f64(&l[2]).unwrap_or(0.0)]
                }
                _ => {
                    // RANDOM: on the level's generator, `nextDouble() - nextDouble()` for x, then
                    // `nextInt(3)` for y, then the two doubles for z.
                    let x = pos.x as f64 + (self.random.next_double() - self.random.next_double()) * spawn_range + 0.5;
                    let y = (pos.y + self.random.next_int(3) - 1) as f64;
                    let z = pos.z as f64 + (self.random.next_double() - self.random.next_double()) * spawn_range + 0.5;
                    self.chance(pos, "where a spawner tries to put a mob is drawn by chance");
                    [x, y, z]
                }
            };
            let Some(spawn_box) = self.spawn_box(&id, at, &entity) else { return self.spawner_delay(host, pos) };
            let empty = CollCtx::EMPTY;
            if !self.no_collision(&spawn_box, &empty) {
                continue;
            }
            let block_pos = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            if let Some((block_light, sky_light)) = custom {
                // `getCategory().isFriendly()`: only monsters are kept off peaceful.
                if !crate::natural_spawner::MobCategory::of(&id).friendly() && self.difficulty_id() == 0 {
                    continue;
                }
                let b = self.block_light(block_pos);
                let s = (self.sky_light(block_pos) - self.sky_darken()).max(0);
                if !(block_light.0..=block_light.1).contains(&b) || !(sky_light.0..=sky_light.1).contains(&s) {
                    continue;
                }
            } else if !self.check_spawn_rules(&id, SpawnReason::Spawner, block_pos) {
                continue;
            }
            // `EntityType.loadEntityRecursive`.
            let Some(uid) = self.load_entity_at(&entity, Some(at)) else { return self.spawner_delay(host, pos) };
            let Some(i) = self.index_of(uid) else { return self.spawner_delay(host, pos) };
            let new = self.self_and_passengers(uid);
            // The mobs of its type, but for spectators, near the spawner.
            let r = spawn_range;
            let area = [pos.x as f64 - r, pos.y as f64 - r, pos.z as f64 - r, pos.x as f64 + 1.0 + r, pos.y as f64 + 1.0 + r, pos.z as f64 + 1.0 + r];
            let near = self
                .entities_in(&area, |e| !new.contains(&e.uid))
                .into_iter()
                .filter(|&j| self.same_class(j, i) && !(self.is_player(j) && self.is_spectator(j)))
                .count();
            if near as i32 >= max_nearby {
                self.discard_new(&new);
                return self.spawner_delay(host, pos);
            }
            // RANDOM: `random.nextFloat() * 360.0F` on the level's generator, its yaw.
            let yaw = self.random.next_float() * 360.0;
            self.snap_new_rot(i, yaw);
            if self.is_mob(i) {
                if custom.is_none() && !self.mob_check_spawn_rules(i, SpawnReason::Spawner) || !self.mob_check_spawn_obstruction(i) {
                    self.discard_new(&new);
                    continue;
                }
                // Only a spawn data naming nothing but the type gets `finalizeSpawn`.
                if entity.len() == 1 {
                    let kind = self.mob_kind(i);
                    kind.finalize_spawn(self, i, SpawnReason::Spawner);
                }
                self.mob_equip(i, data.get("equipment"));
            }
            if self.new_uuid_taken(&new) {
                self.discard_new(&new);
                return self.spawner_delay(host, pos);
            }
            // `levelEvent(2004)` and `spawnAnim` only show particles.
            let ctx = Context::of(Some(Source::Entity(uid)), None);
            self.game_event_at(GameEvent::EntityPlace, block_pos, ctx);
            delayed = true;
        }
        if delayed {
            self.spawner_delay(host, pos);
        }
    }

    /// `EntityType.by`: the full id of the type `id` names, if there is one.
    pub(crate) fn known_entity_type(&self, id: &str) -> Option<String> {
        let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        (!self.type_classes(&id).is_empty()).then_some(id)
    }

    /// `EntityType.getSpawnAABB` of the type `id` at `at`, or `None` for a type that cannot be
    /// made from the saved data `entity`.
    pub(crate) fn spawn_box(&mut self, id: &str, at: [f64; 3], entity: &Map) -> Option<[f64; 6]> {
        if crate::living::NOT_SAVED.contains(&id) {
            return None;
        }
        let (width, height) = match crate::living::type_info(id) {
            Some(info) => (info.width, info.height),
            None => {
                let Some(uid) = self.load_entity_at(entity, Some(at)) else {
                    let at = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
                    self.note(at, format!("a spawner spawns {id}, which the simulator does not make"));
                    return None;
                };
                let size = self.entities[self.index_of(uid)?].size();
                self.discard_new(&self.self_and_passengers(uid));
                size
            }
        };
        let scale = spawn_dimensions_scale(id);
        let half = (scale * width / 2.0) as f64;
        Some([at[0] - half, at[1], at[2] - half, at[0] + half, at[1] + (scale * height) as f64, at[2] + half])
    }

    /// `Entity.getSelfAndPassengers`, by id.
    pub(crate) fn self_and_passengers(&self, uid: u64) -> Vec<u64> {
        let mut all = vec![uid];
        for p in self.passengers_of(uid) {
            all.extend(self.self_and_passengers(p));
        }
        all
    }

    /// Takes away a loaded entity and its riders, which the game never adds to the level.
    pub(crate) fn discard_new(&mut self, new: &[u64]) {
        for e in self.entities.iter_mut().filter(|e| new.contains(&e.uid)) {
            e.alive = false;
        }
    }

    /// `tryAddFreshEntityWithPassengers`: nothing is added when the level has one of the UUIDs.
    pub(crate) fn new_uuid_taken(&self, new: &[u64]) -> bool {
        let uuid = |u: &u64| self.index_of(*u).and_then(|i| self.entities[i].rest.get("UUID"));
        new.iter().filter_map(uuid).any(|k| {
            let same = |e: &crate::Entity| e.rest.get("UUID").map_or(crate::trial_spawner::uuid_uid(k) == Some(e.uid), |o| o == k);
            self.entities.iter().any(|e| e.alive && !new.contains(&e.uid) && same(e))
        })
    }

    /// The turn of `snapTo(x, y, z, yaw, 0)`, which leaves a mob's head and body.
    pub(crate) fn snap_new_rot(&mut self, i: usize, yaw: f32) {
        if self.is_living(i) {
            let l = self.living_mut(i);
            (l.y_rot, l.x_rot) = (yaw, 0.0);
        } else {
            self.set_entity_rot(i, yaw, 0.0);
        }
    }
}
