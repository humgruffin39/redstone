//! Several levels of one server ticking together, as `MinecraftServer.tickChildren` ticks them.
//!
//! A [`Sim`] is one level with what the whole server shares. [`Levels`] joins an overworld, a
//! Nether and an End: the shared part goes with whichever level is being worked on, so that the
//! level is always a whole [`Sim`]. A [`Sim`] on its own holds no other level.
//!
//! # Order
//!
//! `getAllLevels` gives the overworld first. The others come in the order of a `HashMap` whose
//! keys (`ResourceKey`) hash by identity, so the game's code does not fix it; here the Nether
//! comes before the End unless [`Levels::set_order`] says otherwise. The players tick once every
//! level has, in the order they joined.
//!
//! # What is shared
//!
//! The game rules and the difficulty, the game time, the clocks, `WeatherData`, the random
//! sequences, the boss bars, the scoreboard, the command storage, the functions and their timers,
//! the saved structures, the maps, the names of the players, the world's spawn point, the counter
//! of entity ids and the range mobs' sensors look within. The rest, such as the generators, the scheduled ticks, the block events,
//! the border, the raids and the rain level, is each level's own. The generator that seeds new
//! entities stands for the clock and is each level's own too, so that what happens in one level
//! does not change the draws in another. Notes, changes and drops are recorded by level, causes
//! together.

use crate::{Dimension, Rules, Sim, random};
use rdk_core::Pos;
use rdk_core::data::GameData;
use std::mem::swap;
use std::sync::Arc;

/// `MinecraftServer.getRespawnData`, where it is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WorldSpawn {
    pub(crate) dimension: Dimension,
    pub(crate) pos: Pos,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
}

/// An overworld, a Nether and an End of one server.
#[derive(Clone)]
pub struct Levels {
    now: Sim,
}

impl Levels {
    /// Three empty levels. `rules` are the overworld's; the others have the same but for what
    /// follows from their dimension ([`Rules::set_dimension`]) and the world's spawn point.
    pub fn new(data: Arc<GameData>, rules: Rules) -> Levels {
        let [nether, end] = [Dimension::TheNether, Dimension::TheEnd].map(|d| {
            let mut r = rules.clone();
            r.set_dimension(&data, d);
            r.respawn_point = None;
            // The chunks named are the overworld's.
            r.chunks.iter_mut().for_each(|c| c.forced.clear());
            r
        });
        let mut overworld = rules;
        if overworld.dimension != Dimension::Overworld {
            overworld.set_dimension(&data, Dimension::Overworld);
        }
        Levels::with_rules(data, [overworld, nether, end])
    }

    /// The same with rules for each of the overworld, the Nether and the End, whose
    /// [`Rules::dimension`] must be those in that order. The game rules are the overworld's.
    pub fn with_rules(data: Arc<GameData>, rules: [Rules; 3]) -> Levels {
        const ALL: [Dimension; 3] = [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd];
        assert_eq!(rules.each_ref().map(|r| r.dimension), ALL, "the rules are not of the three dimensions in order");
        let [overworld, nether, end] = rules;
        let mut now = Sim::new(data, overworld);
        for mut r in [nether, end] {
            now.rules.copy_game_rules(&mut r);
            let level = Sim::with_props(now.p.clone(), r);
            now.others.push(Box::new(level));
        }
        now.level_order = ALL.to_vec();
        let mut levels = Levels { now };
        levels.seed(0);
        levels
    }

    /// Starts the randomness of every level from `seed`; the overworld's is that of a [`Sim`] on
    /// its own with the same seed.
    pub fn seed(&mut self, seed: u64) {
        self.now.each_level(|s| s.seed_level(seed));
    }

    /// The level `d`, with what the server shares. Ticking it ticks every level.
    pub fn level(&mut self, d: Dimension) -> &mut Sim {
        self.now.enter_level(d);
        &mut self.now
    }

    /// The level `d` with the others behind it, which [`Sim::enter_level`] goes to.
    pub fn into_level(mut self, d: Dimension) -> Sim {
        self.now.enter_level(d);
        self.now
    }

    /// The level worked on last.
    pub fn current(&self) -> &Sim {
        &self.now
    }

    /// Runs one game tick in every level.
    pub fn tick(&mut self) {
        self.now.tick();
    }

    /// Which of the Nether and the End ticks first, and is searched first by commands.
    pub fn set_order(&mut self, first: Dimension) {
        let second = match first {
            Dimension::Overworld => panic!("the overworld always comes first"),
            Dimension::TheNether => Dimension::TheEnd,
            Dimension::TheEnd => Dimension::TheNether,
        };
        self.now.level_order = vec![Dimension::Overworld, first, second];
    }
}

impl Rules {
    /// Copies the game rules and experiments kept here, which hold in every level, to `to`.
    fn copy_game_rules(&self, to: &mut Rules) {
        to.water_source_conversion = self.water_source_conversion;
        to.lava_source_conversion = self.lava_source_conversion;
        to.random_tick_speed = self.random_tick_speed;
        to.spread_vines = self.spread_vines;
        to.advance_time = self.advance_time;
        to.advance_weather = self.advance_weather;
        to.natural_health_regeneration = self.natural_health_regeneration;
        to.max_snow_accumulation_height = self.max_snow_accumulation_height;
        to.redstone_experiments = self.redstone_experiments;
        to.minecart_improvements = self.minecart_improvements;
        to.max_minecart_speed = self.max_minecart_speed;
    }
}

impl Sim {
    /// Whether this is one level of a server that has others.
    pub(crate) fn has_other_levels(&self) -> bool {
        !self.others.is_empty()
    }

    /// `MinecraftServer.getAllLevels`.
    pub fn all_levels(&self) -> Vec<Dimension> {
        if self.others.is_empty() { vec![self.dimension()] } else { self.level_order.clone() }
    }

    /// Makes `d` the level worked on; false, and nothing changes, if the server does not have it.
    /// Indices of entities stay good for the level they are of.
    pub fn enter_level(&mut self, d: Dimension) -> bool {
        if self.dimension() == d {
            return true;
        }
        let Some(k) = self.others.iter().position(|s| s.dimension() == d) else { return false };
        let mut others = std::mem::take(&mut self.others);
        self.swap_shared(&mut others[k]);
        swap(self, &mut *others[k]);
        self.others = others;
        true
    }

    /// Runs `f` in the level `d`, and comes back; `None` if the server does not have it.
    pub(crate) fn in_level<R>(&mut self, d: Dimension, f: impl FnOnce(&mut Sim) -> R) -> Option<R> {
        let home = self.dimension();
        if !self.enter_level(d) {
            return None;
        }
        let out = f(self);
        self.enter_level(home);
        Some(out)
    }

    /// Runs `f` in the first level where `find` gives the index of an entity, this one before the
    /// others, and comes back; `None` if there is no such level.
    pub(crate) fn with_found<R>(
        &mut self,
        find: impl Fn(&Sim) -> Option<usize>,
        f: impl FnOnce(&mut Sim, usize) -> R,
    ) -> Option<R> {
        if let Some(i) = find(self) {
            return Some(f(self, i));
        }
        let home = self.dimension();
        for d in self.all_levels() {
            if d == home || !self.enter_level(d) {
                continue;
            }
            if let Some(i) = find(self) {
                let out = f(self, i);
                self.enter_level(home);
                return Some(out);
            }
        }
        self.enter_level(home);
        None
    }

    /// Runs `f` for entity `uid`, dead or alive, in the level it is in, and comes back.
    pub(crate) fn with_entity<R>(&mut self, uid: u64, f: impl FnOnce(&mut Sim, usize) -> R) -> Option<R> {
        self.with_found(|s| s.find_entity(uid), f)
    }

    /// Entity `uid`, dead or alive, whichever level it is in.
    pub(crate) fn entity_in_levels(&self, uid: u64) -> Option<&crate::Entity> {
        std::iter::once(self).chain(self.other_levels()).find_map(|s| s.find_entity(uid).map(|i| &s.entities[i]))
    }

    /// Entity `uid` where it is not in this level but in another, as `EntityReference.getEntity`
    /// finds it: the index of a copy, which is not `alive` and so not found by what looks around
    /// in the level, and is gone after the tick. What must change the entity itself goes to its
    /// own level: see [`Sim::with_original`].
    pub(crate) fn stand_in(&mut self, uid: u64) -> Option<usize> {
        if let Some(i) = self.stand_in_of(uid) {
            return Some(i);
        }
        let (d, mut e) =
            self.other_levels().find_map(|s| s.index_of(uid).map(|i| (s.dimension(), s.entities[i].clone())))?;
        e.alive = false;
        e.moved_to = Some(d);
        e.stand_in = true;
        e.vehicle = None;
        e.passengers.clear();
        self.entities.push(e);
        Some(self.entities.len() - 1)
    }

    fn stand_in_of(&self, uid: u64) -> Option<usize> {
        if self.others.is_empty() {
            return None;
        }
        self.entities.iter().position(|e| e.stand_in && e.uid == uid)
    }

    /// `EntityReference.getEntity`: entity `uid` in this level or, once [`Sim::stand_in`] was asked
    /// for it, in another.
    pub(crate) fn met(&self, uid: u64) -> Option<usize> {
        self.index_of(uid).or_else(|| self.stand_in_of(uid))
    }

    /// [`Sim::met`], asking for the stand-in.
    pub(crate) fn meet(&mut self, uid: u64) -> Option<usize> {
        self.index_of(uid).or_else(|| if self.others.is_empty() { None } else { self.stand_in(uid) })
    }

    /// Runs `f` for the entity a stand-in stands for, in its own level. `None` if entity `i` is
    /// itself, or is gone.
    pub(crate) fn with_original<R>(&mut self, i: usize, f: impl FnOnce(&mut Sim, usize) -> R) -> Option<R> {
        let e = &self.entities[i];
        let (true, uid, Some(d)) = (e.stand_in, e.uid, e.moved_to) else { return None };
        self.in_level(d, |s| s.index_of(uid).map(|j| f(s, j))).flatten()
    }

    /// Asks for the entities of other levels that entity `i` may turn to in its tick: the owner of
    /// a projectile or of TNT, who hurt it, and a player it is after. Any other target that left
    /// the level is a removed entity to it (`Mob.getTarget`).
    pub(crate) fn meet_from_afar(&mut self, i: usize) {
        let e = &self.entities[i];
        let mut near = vec![e.owner];
        let mut players = Vec::new();
        match &e.kind {
            crate::EntityKind::Living(l) => {
                near.extend([l.last_hurt_by_mob, l.last_hurt_by_player]);
                players.extend(l.mob.iter().flat_map(|m| [m.target, m.anger_target]).flatten());
            }
            crate::EntityKind::AreaEffectCloud(c) => near.push(c.owner),
            crate::EntityKind::EvokerFangs { owner, .. } => near.push(*owner),
            _ => {}
        }
        players.retain(|&u| self.other_levels().any(|s| s.index_of(u).is_some_and(|j| s.is_player(j))));
        for uid in near.into_iter().flatten().chain(players) {
            self.meet(uid);
        }
    }

    /// Runs `f` in every level in turn, and comes back.
    pub(crate) fn each_level(&mut self, mut f: impl FnMut(&mut Sim)) {
        for d in self.all_levels() {
            self.in_level(d, &mut f);
        }
    }

    /// The other levels, to look into; what the server shares is not in them.
    pub(crate) fn other_levels(&self) -> impl Iterator<Item = &Sim> {
        self.level_order.iter().filter_map(|&d| self.others.iter().find(|s| s.dimension() == d)).map(|s| &**s)
    }

    /// Exchanges what the server shares with another of its levels.
    fn swap_shared(&mut self, o: &mut Sim) {
        swap(&mut self.changed, &mut o.changed);
        swap(&mut self.boss_bars, &mut o.boss_bars);
        swap(&mut self.sequence_seeds, &mut o.sequence_seeds);
        swap(&mut self.loot, &mut o.loot);
        self.day.swap_clocks(&mut o.day);
        self.weather.swap_data(&mut o.weather);
        swap(&mut self.time, &mut o.time);
        swap(&mut self.ran, &mut o.ran);
        swap(&mut self.phase, &mut o.phase);
        swap(&mut self.next_entity, &mut o.next_entity);
        swap(&mut self.crossing_ids, &mut o.crossing_ids);
        swap(&mut self.uuids, &mut o.uuids);
        swap(&mut self.sensor_range, &mut o.sensor_range);
        swap(&mut self.player_names, &mut o.player_names);
        swap(&mut self.functions, &mut o.functions);
        swap(&mut self.command_storage, &mut o.command_storage);
        swap(&mut self.scoreboard, &mut o.scoreboard);
        // The dead of each level are its own.
        swap(&mut self.scoreboard.forgotten, &mut o.scoreboard.forgotten);
        swap(&mut self.structures, &mut o.structures);
        swap(&mut self.maps, &mut o.maps);
        swap(&mut self.recipe_cache, &mut o.recipe_cache);
        swap(&mut self.nodes, &mut o.nodes);
        swap(&mut self.forgotten, &mut o.forgotten);
        swap(&mut self.ctx, &mut o.ctx);
        swap(&mut self.made, &mut o.made);
        swap(&mut self.tracing, &mut o.tracing);
        swap(&mut self.level_order, &mut o.level_order);
        swap(&mut self.spawn_rot, &mut o.spawn_rot);
    }

    /// Copies the game rules of this level's [`Rules`] to the other levels.
    pub(crate) fn share_game_rules(&mut self) {
        for o in &mut self.others {
            self.rules.copy_game_rules(&mut o.rules);
        }
    }

    /// `MinecraftServer.getRespawnData`: the point of the level whose [`Rules`] name one.
    pub(crate) fn world_spawn(&self) -> Option<WorldSpawn> {
        let (yaw, pitch) = self.spawn_rot;
        std::iter::once(self).chain(self.other_levels()).find_map(|s| {
            let pos = s.rules.respawn_point?;
            Some(WorldSpawn { dimension: s.dimension(), pos, yaw, pitch })
        })
    }

    /// `MinecraftServer.setRespawnData`, in this level.
    pub(crate) fn set_world_spawn(&mut self, pos: Pos, yaw: f32, pitch: f32) {
        for o in &mut self.others {
            o.rules.respawn_point = None;
        }
        self.rules.respawn_point = Some(pos);
        self.spawn_rot = (yaw, pitch);
    }

    /// [`Sim::seed`], with draws of its own in each dimension of a server.
    fn seed_level(&mut self, seed: u64) {
        self.seed_from(seed, self.level_seed(seed));
    }

    /// What the generators of this level of a server start from.
    pub(crate) fn level_seed(&self, seed: u64) -> i64 {
        let salt = match self.dimension() {
            Dimension::Overworld => 0,
            Dimension::TheNether => random::mix(1),
            Dimension::TheEnd => random::mix(2),
        };
        random::mix(seed as i64 ^ if self.has_other_levels() { salt } else { 0 })
    }
}
