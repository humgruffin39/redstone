//! Stopping the server and starting it again: what the world saves and what it forgets.
//!
//! Blocks, block entities, entities and scheduled ticks go through what `SerializableChunkData`
//! and `EntityStorage` write and read. Everything a level or a server only keeps in memory is
//! gone: block events not yet run, how often a redstone torch flipped, who has a chest open, the
//! generators. A moving piston goes back to where it began its last tick, since only `progressO`
//! is saved.
//!
//! # What is assumed
//!
//! The server saves between two ticks. The players leave and come back at once, and every chunk
//! loads before the next tick; in the game chunks load on other threads, in an order nobody can
//! tell, which [`Restart::order`] stands for.

use crate::Sim;
use crate::entity::EntityKind;
use crate::jhash::PosSet;
use crate::load::Map;
use crate::projectile::Throwable;
use crate::random::{LegacyRandom, mix};
use crate::world::{Data, Moving};
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};
use std::collections::BTreeSet;

/// How a restart goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restart {
    /// The new generators start from it, as [`Sim::seed`]; the world seed stays. With none the
    /// old ones go on, which the game never does, to see what else a restart changes.
    pub seed: Option<u64>,
    /// The order the chunks load in: 0 by their coordinates, another number a shuffle.
    pub order: u64,
    /// Game ticks the server runs before it loads the chunks.
    pub idle: u64,
}

/// What a restart lost that would have done something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forgotten {
    /// Block events that had not run: a piston told to move that now does not.
    pub block_events: Vec<Pos>,
    /// Moving blocks set back to the start of their last tick.
    pub moving: Vec<Pos>,
    /// Redstone torches whose recent flips no longer count towards burning out.
    pub torches: Vec<Pos>,
}

/// An entity's saved data, with the players to put on it again: each player and what it rode.
struct Saved {
    tag: Map,
    riders: Vec<(u64, u64)>,
}

impl Sim {
    /// Saves the world, stops the server and starts it again, with every level it has. Entities
    /// keep their ids.
    pub fn restart(&mut self, how: &Restart) -> Forgotten {
        let mut forgotten = Forgotten::default();
        self.each_level(|s| s.restart_level(how, &mut forgotten));
        for _ in 0..how.idle {
            self.tick_clocks();
            self.time += 1;
        }
        self.each_level(|s| s.reopen_chunks());
        self.phase = crate::Phase::Action;
        forgotten
    }

    fn restart_level(&mut self, how: &Restart, forgotten: &mut Forgotten) {
        self.close_chunks();
        self.players_leave();
        forgotten.block_events.extend(self.events.iter().map(|(e, _)| e.pos));
        let half = |m: &Moving| m.progress != m.progress_o;
        let mut moving: Vec<Pos> =
            self.bes.map.keys().copied().filter(|&p| self.bes.moving(p).is_some_and(half)).collect();
        moving.sort();
        forgotten.moving.extend(moving);
        forgotten.torches.extend(self.torch_toggles.iter().map(|(p, _)| *p).collect::<BTreeSet<_>>());

        let chunks = self.load_order(how.order);
        let blocks: Vec<_> = chunks.iter().map(|&c| self.save_block_entities(c)).collect();
        let (with_players, entities) = self.save_entities(&chunks);
        self.forget_level(how);
        // `LevelChunkTicks.unpack` numbers a chunk's ticks up to -1; the level counts on from 0.
        let base = self.ticks.most_in_a_chunk().max(self.fluid_ticks.most_in_a_chunk()) as i64;
        self.ticks.reload(base, how.idle, &chunks);
        self.fluid_ticks.reload(base, how.idle, &chunks);
        self.sub = base;
        for list in blocks {
            self.load_block_entities(list);
        }
        let left = self.enter(crate::causes::UNKNOWN);
        for e in with_players.into_iter().chain(entities) {
            self.load_entity_at(&e.tag, None);
            for (player, mount) in e.riders {
                // `ServerPlayer.loadAndSpawnParentVehicle`.
                if let (Some(p), Some(v)) = (self.index_of(player), self.index_of(mount)) {
                    self.entity_start_riding_with(p, v, true, false);
                }
            }
        }
        self.leave(left);
    }

    /// What `PlayerList.removeAll` does to the world, and what a player that joins again has lost.
    fn players_leave(&mut self) {
        for i in self.player_indices() {
            let uid = self.entities[i].uid;
            self.player_leave_bed(uid);
            self.player_close_container(uid);
            let l = self.living_mut(i);
            l.using = None;
            l.last_damage = None;
            l.last_damage_by = None;
            l.recent_kinetic = None;
            l.damage_cooldown = 0;
            l.last_climbable = None;
            (l.xxa, l.yya, l.zza, l.jumping) = (0.0, 0.0, 0.0, false);
            if let Some(p) = l.player.as_mut() {
                p.input = Default::default();
                p.known_movement = [0.0; 3];
                p.received_movement = false;
                p.steered = None;
                p.crouching = false;
                p.sprinting = false;
                p.swimming = false;
                p.cooldowns = Default::default();
                p.take_xp_delay = 0;
                p.attack_strength_ticker = 0;
                p.last_item_in_main_hand = None;
                p.last_hurt_mob = None;
                p.last_hurt_mob_timestamp = 0;
                p.swing = None;
                p.swing_ticks = 0;
                p.spin_attack = None;
                p.teleported = false;
                p.digging = Default::default();
            }
            let e = &mut self.entities[i];
            e.ticks = 0;
            e.first_tick = true;
            e.stuck = [0.0; 3];
            e.portal = None;
            e.boarding_cooldown = 0;
        }
    }

    /// The chunks that hold anything, in the order they load.
    fn load_order(&self, order: u64) -> Vec<(i32, i32)> {
        let mut chunks: BTreeSet<(i32, i32)> = self.world.chunks().into_iter().collect();
        chunks.extend(self.entities.iter().map(|e| e.stored_at().0));
        chunks.extend(self.ticks.places().chain(self.fluid_ticks.places()));
        let mut chunks: Vec<_> = chunks.into_iter().collect();
        if order != 0 {
            let mut r = LegacyRandom::new(mix(order as i64));
            for i in (1..chunks.len()).rev() {
                chunks.swap(i, r.next_int(i as i32 + 1) as usize);
            }
        }
        chunks
    }

    /// `SerializableChunkData.copyOf`: the block entities of a chunk in the order of a `HashSet`
    /// of their positions.
    pub(crate) fn save_block_entities(&self, (x, z): (i32, i32)) -> Vec<(Pos, Nbt)> {
        let mut set = PosSet::new();
        for p in self.bes.in_chunk(x, z) {
            set.add(p);
        }
        let saved = |p: Pos| self.bes.get(p).map(|be| (p, self.saved_block_entity(be, self.get(p), p)));
        set.list().into_iter().filter_map(saved).collect()
    }

    /// `postLoadChunk`, which fills the chunk's map, then `registerAllBlockEntitiesAfterLevelLoad`,
    /// which starts them ticking in the map's order.
    fn load_block_entities(&mut self, list: Vec<(Pos, Nbt)>) {
        let Some(&(first, _)) = list.first() else { return };
        self.read_block_entities(list);
        self.start_block_entities((first.x >> 4, first.z >> 4));
    }

    /// Reads a chunk's block entities, none of which ticks yet.
    pub(crate) fn read_block_entities(&mut self, list: Vec<(Pos, Nbt)>) {
        let left = self.enter(crate::causes::UNKNOWN);
        for (p, tag) in list {
            let s = self.get(p);
            if self.p.kind(s) == crate::blocks::Kind::MovingPiston {
                let empty = Moving {
                    moved: self.air(),
                    dir: Dir::Down,
                    extending: false,
                    source: false,
                    progress: 0.0,
                    progress_o: 0.0,
                    last_ticked: 0,
                };
                self.bes.add(p, Data::Moving(empty), None, false);
            } else {
                self.new_block_entity(p, s);
                self.bes.stop(p);
            }
            self.load_block_entity(p, tag);
        }
        self.leave(left);
    }

    /// `registerAllBlockEntitiesAfterLevelLoad`.
    pub(crate) fn start_block_entities(&mut self, (x, z): (i32, i32)) {
        for p in self.bes.in_chunk(x, z) {
            // `MovingPistonBlock` makes no block entity by itself, so the data gives it no ticker.
            if self.bes.moving(p).is_some() || self.has_ticker(self.world.get(p)) {
                self.bes.start(p);
            }
        }
    }

    /// What `EntityStorage` saves, by chunk, after what is saved with a player: the vehicle it
    /// alone rides, and its ender pearls. The players themselves stay.
    fn save_entities(&mut self, chunks: &[(i32, i32)]) -> (Vec<Saved>, Vec<Saved>) {
        let mut roots: Vec<usize> = (0..self.entities.len())
            .filter(|&i| {
                let e = &self.entities[i];
                e.alive && e.vehicle.is_none() && !crate::living::NOT_SAVED.contains(&&*self.entity_type_id(i))
            })
            .collect();
        let place = |c: (i32, i32)| chunks.iter().position(|o| *o == c);
        roots.sort_by_cached_key(|&i| {
            let (chunk, section, arrived) = self.entities[i].stored_at();
            (place(chunk), section, arrived)
        });
        let (mut with_players, mut rest) = (Vec::new(), Vec::new());
        for i in roots {
            let Nbt::Compound(mut tag) = self.saved_entity(i) else { continue };
            tag.insert("id".into(), Nbt::String(self.entity_type_id(i)));
            let mut all = vec![i];
            let mut players = Vec::new();
            let mut k = 0;
            while k < all.len() {
                let e = &self.entities[all[k]];
                for r in e.passengers.iter().filter_map(|&u| self.index_of(u)) {
                    if self.is_player(r) { players.push((self.entities[r].uid, e.uid)) } else { all.push(r) }
                }
                k += 1;
            }
            // Whatever refers to them by UUID finds them again, and they take their ids back.
            for j in all {
                let uid = self.entities[j].uid;
                if let Nbt::IntArray(a) = self.saved_uuid(uid)
                    && let Ok(key) = <[i32; 4]>::try_from(a.iter().copied().collect::<Vec<_>>())
                {
                    self.uuids.insert(key, uid);
                }
            }
            let pearl = matches!(self.entities[i].kind, EntityKind::Thrown { what: Throwable::EnderPearl, .. })
                && self.owned_by_player(i);
            // `hasExactlyOnePlayerPassenger`: with two, neither finds itself on it again.
            let one = players.len() == 1;
            let list = if one || pearl { &mut with_players } else { &mut rest };
            list.push(Saved { tag, riders: if one { players } else { Vec::new() } });
        }
        self.entities.retain(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.player.is_some()));
        for e in self.entities.iter_mut() {
            e.vehicle = None;
            e.passengers.clear();
        }
        (with_players, rest)
    }

    /// Everything a new `ServerLevel` begins without. Saved data, such as the clock, the border,
    /// the scoreboard and the loot tables' sequences, stays.
    fn forget_level(&mut self, how: &Restart) {
        let seed = how.seed.map(|s| self.level_seed(s));
        if let Some(seed) = seed {
            self.start_generators(seed);
        }
        self.bes = self.bes.emptied();
        self.events.clear();
        self.event_set.clear();
        self.up = Default::default();
        self.torch_toggles.clear();
        self.ac = Default::default();
        self.hearts.clear();
        self.brushing.clear();
        self.chest_openers.clear();
        self.beacons.clear();
        self.conduits.clear();
        self.sign_editors.clear();
        self.shulker_lids.clear();
        self.vaults_dirty.clear();
        self.bells.clear();
        self.path_types = Default::default();
        self.sensor_range = crate::mob::brain::sensor::DEFAULT_TARGETING_RANGE;
        self.structures.forget_unsaved();
        self.custom_spawners.reload(seed.map(|s| mix(!s)));
        self.raids.reload(seed.map(|_| &mut self.entity_seeds));
        if let Some(f) = self.dragon_fight.as_mut() {
            f.reload();
        }
        if self.dimension().can_have_weather() {
            let w = self.weather.clone();
            self.load_weather(w.clear_weather_time, w.rain_time, w.thunder_time, w.raining, w.thundering);
        }
    }
}
