//! `EnderDragonFight`: what the End does about its dragon: it finds or makes one while a player
//! is near, opens the exit portal and a gateway when it dies, and brings it back when four end
//! crystals are put around the portal (`DragonRespawnStage`). Also the features it builds with:
//! `EndPodiumFeature`, `EndSpikeFeature` and `EndGatewayFeature`.
//!
//! A world of the End starts as one whose dragon is dead and gone, as in most worlds that are
//! built in; [`Sim::begin_dragon_fight`] makes it a world nobody has been to. The boss bar
//! is left out.

use crate::Sim;
use crate::entity::EntityKind;
use crate::explosion::{Interaction, shuffle};
use crate::level::flag;
use crate::living::DamageSource;
use crate::mob::MobOptions;
use crate::mob::goals::village::motion_blocking_no_leaves;
use crate::mob::kinds::DragonPhase;
use crate::random::LegacyRandom;
use rdk_core::{Dir, Pos};
use std::f64::consts::PI;

/// `DRAGON_SPAWN_Y`: where a new dragon appears and the beams of a respawn point.
const DRAGON_SPAWN: Pos = Pos { x: 0, y: 128, z: 0 };

/// `BlockPos.betweenClosed` goes through a box with x first, then y, then z.
fn between(a: Pos, b: Pos) -> impl Iterator<Item = Pos> {
    (a.z..=b.z).flat_map(move |z| (a.y..=b.y).flat_map(move |y| (a.x..=b.x).map(move |x| Pos::new(x, y, z))))
}

fn at(p: Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    Pos::new(p.x + dx, p.y + dy, p.z + dz)
}

/// `DragonRespawnStage`, but for `END`, which is no stage of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RespawnStage {
    Start,
    PreparingToSummonPillars,
    SummoningPillars,
    SummoningDragon,
}

/// The state of an `EnderDragonFight`.
#[derive(Clone, Debug, PartialEq)]
pub struct DragonFight {
    pub needs_state_scanning: bool,
    pub dragon_killed: bool,
    pub previously_killed: bool,
    /// The dragon of the fight, by entity id.
    pub dragon: Option<u64>,
    pub exit_portal: Option<Pos>,
    /// The gateways still to come, by their place on the ring; the last comes first.
    pub gateways: Vec<i32>,
    pub respawn_stage: Option<RespawnStage>,
    pub respawn_time: i32,
    pub respawn_crystals: Vec<u64>,
    pub alive_crystals: i32,
    ticks_since_dragon_seen: i32,
    ticks_since_crystals_scanned: i32,
    ticks_since_player_scan: i32,
    /// Whether the boss bar has players.
    watched: bool,
}

impl DragonFight {
    /// `createDefault` and `init`, for a world of `seed`.
    fn fresh(seed: i64) -> DragonFight {
        let mut gateways: Vec<i32> = (0..20).collect();
        shuffle(&mut gateways, &mut LegacyRandom::new(seed));
        DragonFight {
            needs_state_scanning: true,
            dragon_killed: false,
            previously_killed: false,
            dragon: None,
            exit_portal: None,
            gateways,
            respawn_stage: None,
            respawn_time: 0,
            respawn_crystals: Vec::new(),
            alive_crystals: 0,
            ticks_since_dragon_seen: 0,
            ticks_since_crystals_scanned: 0,
            ticks_since_player_scan: 21,
            watched: false,
        }
    }

    /// `EnderDragonFight.CODEC` leaves out the crystals counted, the timers and the boss bar.
    pub(crate) fn reload(&mut self) {
        self.alive_crystals = 0;
        self.ticks_since_dragon_seen = 0;
        self.ticks_since_crystals_scanned = 0;
        self.ticks_since_player_scan = 21;
        self.watched = false;
    }

    /// After the first dragon's death, which took a gateway.
    pub(crate) fn won(seed: i64) -> DragonFight {
        let mut fight = DragonFight::fresh(seed);
        fight.needs_state_scanning = false;
        fight.dragon_killed = true;
        fight.previously_killed = true;
        fight.gateways.pop();
        fight
    }
}

/// `EndSpikeFeature.EndSpike`: an obsidian pillar with a crystal on top.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EndSpike {
    pub x: i32,
    pub z: i32,
    pub radius: i32,
    pub height: i32,
    /// Whether iron bars cage the crystal.
    pub guarded: bool,
}

impl EndSpike {
    /// `getTopBoundingBox`: the whole height of the world.
    fn area(&self) -> [f64; 6] {
        let (x, z, r) = (self.x, self.z, self.radius);
        [(x - r) as f64, -2032.0, (z - r) as f64, (x + r) as f64, 2031.0, (z + r) as f64]
    }
}

/// `EndSpikeFeature.getSpikesForLevel`: the ten pillars of a world of `seed`.
pub fn end_spikes(seed: i64) -> Vec<EndSpike> {
    let key = LegacyRandom::new(seed).next_long() & 65535;
    let mut sizes: Vec<i32> = (0..10).collect();
    shuffle(&mut sizes, &mut LegacyRandom::new(key));
    let spike = |(i, &size): (usize, &i32)| {
        let angle = 2.0 * (-PI + PI / 10.0 * i as f64);
        EndSpike {
            x: (42.0 * angle.cos()).floor() as i32,
            z: (42.0 * angle.sin()).floor() as i32,
            radius: 2 + size / 3,
            height: 76 + size * 3,
            guarded: size == 1 || size == 2,
        }
    };
    sizes.iter().enumerate().map(spike).collect()
}

/// The bedrock of `exitPortalPattern` as (right, down, forwards): the pillar, the rim with the
/// pillar's foot, and what is under them.
fn exit_portal_pattern() -> Vec<(i32, i32, i32)> {
    const RIM: [&str; 7] = ["  ###  ", " #   # ", "#     #", "#  #  #", "#     #", " #   # ", "  ###  "];
    const BASE: [&str; 7] = ["       ", "  ###  ", " ##### ", " ##### ", " ##### ", "  ###  ", "       "];
    let mut out = vec![(3, 3, 0), (3, 3, 1), (3, 3, 2)];
    for (z, layer) in [(3, RIM), (4, BASE)] {
        for (y, row) in layer.iter().enumerate() {
            out.extend(row.bytes().enumerate().filter(|c| c.1 == b'#').map(|(x, _)| (x as i32, y as i32, z)));
        }
    }
    out
}

/// A `BlockPatternMatch` of the exit portal: its corner, forwards and up.
#[derive(Clone, Copy)]
struct PortalMatch(Pos, Dir, Dir);

impl PortalMatch {
    /// `BlockPattern.translateAndRotate`.
    fn block(&self, right: i32, down: i32, forwards: i32) -> Pos {
        let PortalMatch(origin, f, u) = *self;
        let step = |d: Dir| {
            let p = Pos::new(0, 0, 0).offset(d);
            [p.x, p.y, p.z]
        };
        let (f, u) = (step(f), step(u));
        let r = [f[1] * u[2] - f[2] * u[1], f[2] * u[0] - f[0] * u[2], f[0] * u[1] - f[1] * u[0]];
        let d = |k: usize| -u[k] * down + r[k] * right + f[k] * forwards;
        at(origin, d(0), d(1), d(2))
    }
}

impl Sim {
    /// `ServerLevel.getDragonFight`: the state of the End's fight, `None` in other dimensions.
    pub fn dragon_fight(&self) -> Option<&DragonFight> {
        self.dragon_fight.as_ref()
    }

    /// The fight, to set what a world has saved of it.
    pub fn dragon_fight_mut(&mut self) -> Option<&mut DragonFight> {
        self.dragon_fight.as_mut()
    }

    /// Makes the End one nobody has been to: when a player comes within 192 blocks of the middle,
    /// the exit portal and the dragon appear.
    pub fn begin_dragon_fight(&mut self) {
        if self.dimension_type().has_ender_dragon_fight {
            self.dragon_fight = Some(DragonFight::fresh(self.world_seed));
        }
    }

    /// The End's pillars (`EndSpikeFeature.getSpikesForLevel`) by the world's seed.
    pub fn end_spikes(&self) -> Vec<EndSpike> {
        end_spikes(self.world_seed)
    }

    /// Builds the End's pillars with their crystals, as the terrain has them.
    pub fn place_end_spikes(&mut self) {
        for spike in self.end_spikes() {
            self.place_end_spike(&spike, false, None);
        }
    }

    /// The fight, where there is one.
    fn fight(&mut self) -> &mut DragonFight {
        self.dragon_fight.as_mut().expect("the dragon fight")
    }

    /// `EnderDragonFight.tick`.
    pub(crate) fn dragon_fight_tick(&mut self) {
        let Some(f) = self.dragon_fight.as_mut() else { return };
        f.ticks_since_player_scan += 1;
        if f.ticks_since_player_scan >= 20 {
            f.ticks_since_player_scan = 0;
            // `validPlayer`: alive and within 192 of the dragon's spawn.
            let near = |i: usize| {
                let p = self.entities[i].pos;
                self.entities[i].alive
                    && self.is_player(i)
                    && self.is_alive(i)
                    && p[0] * p[0] + (p[1] - 128.0) * (p[1] - 128.0) + p[2] * p[2] <= 192.0 * 192.0
            };
            let watched = (0..self.entities.len()).any(near);
            self.fight().watched = watched;
        }
        // `EnderDragonFight.tick` loads the arena while a player watches, and waits for it.
        if !self.fight().watched {
            self.remove_ticket_with_radius(crate::TicketType::Dragon, (0, 0), 9);
            return;
        }
        self.add_ticket_with_radius(crate::TicketType::Dragon, (0, 0), 9);
        if !self.arena_loaded() {
            return;
        }
        if self.fight().needs_state_scanning {
            self.dragon_fight_scan();
            self.fight().needs_state_scanning = false;
        }
        if let Some(stage) = self.fight().respawn_stage {
            let crystals: Vec<u64> = self.fight().respawn_crystals.clone();
            let crystals: Vec<u64> =
                crystals.into_iter().filter(|&u| self.index_of(u).is_some_and(|i| self.entities[i].alive)).collect();
            if crystals.is_empty() {
                self.abort_dragon_respawn();
                return;
            }
            let time = self.fight().respawn_time;
            self.fight().respawn_time += 1;
            self.dragon_respawn_tick(stage, &crystals, time);
        }
        let f = self.fight();
        if f.dragon_killed {
            return;
        }
        let missing = f.dragon.is_none() || {
            f.ticks_since_dragon_seen += 1;
            f.ticks_since_dragon_seen >= 1200
        };
        if missing {
            // `findOrCreateDragon`.
            match self.first_dragon() {
                Some(uid) => self.fight().dragon = Some(uid),
                None => {
                    self.create_new_dragon();
                }
            }
            self.fight().ticks_since_dragon_seen = 0;
        }
        self.fight().ticks_since_crystals_scanned += 1;
        if self.fight().ticks_since_crystals_scanned >= 100 {
            self.update_crystal_count();
        }
    }

    /// `ServerLevel.getDragons().get(0)`.
    fn first_dragon(&self) -> Option<u64> {
        let dragon = |&i: &usize| {
            self.entities[i].alive
                && matches!(&self.entities[i].kind, EntityKind::Living(l) if l.id == "minecraft:ender_dragon")
                && self.is_alive(i)
        };
        (0..self.entities.len()).find(dragon).map(|i| self.entities[i].uid)
    }

    /// `scanState`: what the blocks tell of a world without a saved fight.
    fn dragon_fight_scan(&mut self) {
        // `hasActiveExitPortal`.
        let active = !self.end_portal_blocks().is_empty();
        self.fight().previously_killed = active;
        if !active && self.find_exit_portal().is_none() {
            self.spawn_exit_portal(false);
        }
        let dragon = self.first_dragon();
        self.fight().dragon_killed = dragon.is_none();
        if let Some(uid) = dragon {
            self.fight().dragon = Some(uid);
            if !active {
                if let Some(i) = self.index_of(uid) {
                    self.remove_entity(i);
                }
                self.fight().dragon = None;
            }
        }
        if !active {
            self.fight().dragon_killed = false;
        }
    }

    /// The end portal blocks within eight chunks of the middle, as the chunks list them.
    fn end_portal_blocks(&self) -> Vec<Pos> {
        let mut out = Vec::new();
        for x in -8..=8 {
            for z in -8..=8 {
                out.extend(self.bes.in_chunk(x, z).into_iter().filter(|&p| self.id_is(self.get(p), "minecraft:end_portal")));
            }
        }
        out
    }

    /// `findExitPortal`, which also remembers where it is.
    fn find_exit_portal(&mut self) -> Option<PortalMatch> {
        let pattern = exit_portal_pattern();
        let mut found = self.end_portal_blocks().into_iter().find_map(|p| self.match_exit_portal(&pattern, p));
        if found.is_none() {
            let top = self.heightmap_motion_blocking(0, 0);
            let min = self.min_y();
            found = (min..=top).rev().find_map(|y| self.match_exit_portal(&pattern, Pos::new(0, y, 0)));
        }
        if let Some(m) = found {
            self.fight().exit_portal.get_or_insert(m.block(3, 3, 3));
        }
        found
    }

    /// `BlockPattern.find` of the exit portal from `origin` on.
    fn match_exit_portal(&self, pattern: &[(i32, i32, i32)], origin: Pos) -> Option<PortalMatch> {
        const DIRS: [Dir; 6] = [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East];
        for p in between(origin, at(origin, 6, 6, 6)) {
            for forwards in DIRS {
                for up in DIRS.into_iter().filter(|&u| u != forwards && u != forwards.opposite()) {
                    let m = PortalMatch(p, forwards, up);
                    if pattern.iter().all(|&(x, y, z)| self.id_is(self.get(m.block(x, y, z)), "minecraft:bedrock")) {
                        return Some(m);
                    }
                }
            }
        }
        None
    }

    /// `updateCrystalCount`: the crystals on the pillars.
    fn update_crystal_count(&mut self) {
        let count: usize = self.end_spikes().iter().map(|s| self.crystals_in(&s.area()).len()).sum();
        let f = self.fight();
        f.ticks_since_crystals_scanned = 0;
        f.alive_crystals = count as i32;
    }

    fn crystals_in(&self, area: &[f64; 6]) -> Vec<usize> {
        self.entities_in(area, |e| e.alive && matches!(e.kind, EntityKind::EndCrystal { .. }))
    }

    /// `createNewDragon`: over the middle, facing a way drawn from the level.
    fn create_new_dragon(&mut self) -> Option<u64> {
        let to = [DRAGON_SPAWN.x as f64, DRAGON_SPAWN.y as f64, DRAGON_SPAWN.z as f64];
        let uid = self.summon_mob("ender_dragon", to, &MobOptions { reason: None, ..Default::default() })?;
        self.dragon_set_in_fight(uid);
        self.dragon_set_phase(uid, DragonPhase::HoldingPattern);
        // RANDOM: `this.level.getRandom().nextFloat() * 360.0F`.
        let yaw = self.random.next_float() * 360.0;
        if let Some(l) = self.living_by_id_mut(uid) {
            l.y_rot = yaw;
            l.y_rot_o = yaw;
        }
        self.fight().dragon = Some(uid);
        Some(uid)
    }

    /// `updateDragon`: the fight has seen its dragon.
    pub(crate) fn dragon_fight_saw(&mut self, dragon: u64) {
        if let Some(f) = self.dragon_fight.as_mut().filter(|f| f.dragon == Some(dragon)) {
            f.ticks_since_dragon_seen = 0;
        }
    }

    /// `setDragonKilled`: the exit portal opens, a gateway appears, and the first dragon leaves
    /// an egg.
    pub(crate) fn dragon_fight_killed(&mut self, dragon: u64) {
        if self.dragon_fight.as_ref().is_none_or(|f| f.dragon != Some(dragon)) {
            return;
        }
        self.spawn_exit_portal(true);
        if let Some(gateway) = self.fight().gateways.pop() {
            // `spawnNewGateway`.
            let angle = 2.0 * (-PI + PI / 20.0 * gateway as f64);
            let (x, z) = ((96.0 * angle.cos()).floor() as i32, (96.0 * angle.sin()).floor() as i32);
            self.place_end_gateway(Pos::new(x, 75, z));
        }
        if !self.fight().previously_killed {
            let top = Pos::new(0, self.heightmap_motion_blocking(0, 0), 0);
            self.put_feature_block(top, "minecraft:dragon_egg");
        }
        let f = self.fight();
        f.previously_killed = true;
        f.dragon_killed = true;
    }

    /// `onCrystalDestroyed`: one of the four that bring the dragon back stops that; any other
    /// may hurt the dragon.
    pub(crate) fn dragon_fight_crystal_destroyed(&mut self, crystal: u64, pos: Pos, src: &DamageSource) {
        let Some(f) = self.dragon_fight.as_ref() else { return };
        if f.respawn_stage.is_some() && f.respawn_crystals.contains(&crystal) {
            self.abort_dragon_respawn();
            return;
        }
        self.update_crystal_count();
        if let Some(uid) = self.fight().dragon {
            self.dragon_on_crystal_destroyed(uid, crystal, pos, src);
        }
    }

    /// `abortRespawnSequence`.
    fn abort_dragon_respawn(&mut self) {
        let f = self.fight();
        f.respawn_stage = None;
        f.respawn_time = 0;
        self.reset_spike_crystals();
        self.spawn_exit_portal(true);
    }

    /// `resetSpikeCrystals`.
    fn reset_spike_crystals(&mut self) {
        for spike in self.end_spikes() {
            for i in self.crystals_in(&spike.area()) {
                if let EntityKind::EndCrystal { beam_target, invulnerable, .. } = &mut self.entities[i].kind {
                    *beam_target = None;
                    *invulnerable = false;
                }
            }
        }
    }

    /// `tryRespawn`, when a player has put an end crystal down: with one on each side of the exit
    /// portal a dead dragon comes back.
    pub(crate) fn dragon_fight_try_respawn(&mut self) {
        if self.dragon_fight.as_ref().is_none_or(|f| !f.dragon_killed || f.respawn_stage.is_some()) {
            return;
        }
        if self.fight().exit_portal.is_none() && self.find_exit_portal().is_none() {
            self.spawn_exit_portal(true);
        }
        let Some(portal) = self.fight().exit_portal else { return };
        let mut crystals = Vec::new();
        for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
            let p = portal.above().offset_n(d, 3);
            let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
            let found = self.crystals_in(&[x, y, z, x + 1.0, y + 1.0, z + 1.0]);
            if found.is_empty() {
                return;
            }
            crystals.extend(found.into_iter().map(|i| self.entities[i].uid));
        }
        // `respawnDragon`: every exit portal turns into end stone.
        while let Some(m) = self.find_exit_portal() {
            for x in 0..7 {
                for y in 0..7 {
                    for z in 0..5 {
                        let p = m.block(x, y, z);
                        let s = self.get(p);
                        if self.id_is(s, "minecraft:bedrock") || self.id_is(s, "minecraft:end_portal") {
                            self.put_feature_block(p, "minecraft:end_stone");
                        }
                    }
                }
            }
        }
        let f = self.fight();
        f.respawn_stage = Some(RespawnStage::Start);
        f.respawn_time = 0;
        self.spawn_exit_portal(false);
        self.fight().respawn_crystals = crystals;
    }

    /// `DragonRespawnStage.tick`, `time` ticks into it. Its level events are only seen.
    fn dragon_respawn_tick(&mut self, stage: RespawnStage, crystals: &[u64], time: i32) {
        match stage {
            RespawnStage::Start => {
                self.aim_crystals(crystals, Some(DRAGON_SPAWN));
                self.set_respawn_stage(RespawnStage::PreparingToSummonPillars);
            }
            RespawnStage::PreparingToSummonPillars => {
                if time >= 100 {
                    self.set_respawn_stage(RespawnStage::SummoningPillars);
                }
            }
            RespawnStage::SummoningPillars => {
                let (starts, ends) = (time % 40 == 0, time % 40 == 39);
                if !starts && !ends {
                    return;
                }
                let spike = self.end_spikes().get((time / 40) as usize).copied();
                match spike {
                    Some(s) if starts => self.aim_crystals(crystals, Some(Pos::new(s.x, s.height + 1, s.z))),
                    Some(s) => {
                        let c = Pos::new(s.x, s.height, s.z);
                        for p in between(at(c, -10, -10, -10), at(c, 10, 10, 10)) {
                            self.remove_block(p, false);
                        }
                        let center = [(s.x as f32 + 0.5) as f64, s.height as f64, (s.z as f32 + 0.5) as f64];
                        self.explode(None, None, None, center, 5.0, false, Interaction::Block);
                        self.place_end_spike(&s, true, Some(DRAGON_SPAWN));
                    }
                    None if starts => self.set_respawn_stage(RespawnStage::SummoningDragon),
                    None => {}
                }
            }
            RespawnStage::SummoningDragon => {
                if time == 0 {
                    self.aim_crystals(crystals, Some(DRAGON_SPAWN));
                }
                if time < 100 {
                    return;
                }
                // `setRespawnStage(END)`.
                let f = self.fight();
                f.respawn_time = 0;
                f.respawn_stage = None;
                f.dragon_killed = false;
                self.create_new_dragon();
                self.reset_spike_crystals();
                for &uid in crystals {
                    self.aim_crystals(&[uid], None);
                    // One that an earlier crystal's explosion took still explodes itself.
                    let Some(i) = self.entities.iter().position(|e| e.uid == uid) else { continue };
                    let p = self.entities[i].pos;
                    self.explode(Some(i), None, None, p, 6.0, false, Interaction::None);
                    self.entities[i].alive = false;
                }
            }
        }
    }

    fn set_respawn_stage(&mut self, stage: RespawnStage) {
        let f = self.fight();
        f.respawn_time = 0;
        f.respawn_stage = Some(stage);
    }

    /// `EndCrystal.setBeamTarget`.
    fn aim_crystals(&mut self, crystals: &[u64], to: Option<Pos>) {
        for &uid in crystals {
            if let Some(i) = self.index_of(uid)
                && let EntityKind::EndCrystal { beam_target, .. } = &mut self.entities[i].kind
            {
                *beam_target = to;
            }
        }
    }

    // The features.

    /// `Feature.setBlock` with a block's default state.
    fn put_feature_block(&mut self, p: Pos, id: &str) {
        if let Some(b) = self.p.data.block_index(id) {
            self.set_block(p, self.p.default_of(b), flag::ALL);
        }
    }

    /// `spawnExitPortal`: the podium, at the height of the ground the first time.
    fn spawn_exit_portal(&mut self, active: bool) {
        let origin = match self.fight().exit_portal {
            Some(p) => p,
            None => {
                let mut p = motion_blocking_no_leaves(self, Pos::new(0, 0, 0)).below();
                while self.id_is(self.get(p), "minecraft:bedrock") && p.y > 63 {
                    p = p.below();
                }
                p.y = p.y.max(self.min_y() + 1);
                self.fight().exit_portal = Some(p);
                p
            }
        };
        self.place_end_podium(origin, active);
    }

    /// `EndPodiumFeature.place`.
    fn place_end_podium(&mut self, origin: Pos, active: bool) {
        for p in between(at(origin, -4, -1, -4), at(origin, 4, 32, 4)) {
            let (dx, dy, dz) = (p.x - origin.x, p.y - origin.y, p.z - origin.z);
            let d = (dx * dx + dy * dy + dz * dz) as f64;
            // `closerThan(origin, 2.5)` and `closerThan(origin, 3.5)`.
            let inside = d < 2.5 * 2.5;
            if !inside && d >= 3.5 * 3.5 {
                continue;
            }
            // What is there drops when the portal opens, but for where bedrock goes.
            let (id, drops) = match dy {
                ..0 if inside => ("minecraft:bedrock", false),
                ..0 => ("minecraft:end_stone", active),
                1.. => ("minecraft:air", active),
                0 if !inside => ("minecraft:bedrock", false),
                0 if active => ("minecraft:end_portal", true),
                0 => ("minecraft:air", false),
            };
            if drops {
                // `dropPreviousAndSetBlock`.
                if self.id_is(self.get(p), id) {
                    continue;
                }
                self.destroy_block(p, true, crate::level::UPDATE_LIMIT);
            }
            self.put_feature_block(p, id);
        }
        for y in 0..4 {
            self.put_feature_block(at(origin, 0, y, 0), "minecraft:bedrock");
        }
        for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
            if let Some(b) = self.p.data.block_index("minecraft:wall_torch") {
                let torch = self.with_prop(self.p.default_of(b), "facing", d.name());
                self.set_block(at(origin, 0, 2, 0).offset(d), torch, flag::ALL);
            }
        }
    }

    /// `EndSpikeFeature.placeSpike`. The crystal's yaw, from a generator of its own, is not kept.
    fn place_end_spike(&mut self, spike: &EndSpike, invulnerable: bool, beam_target: Option<Pos>) {
        let (r, h) = (spike.radius, spike.height);
        let foot = Pos::new(spike.x - r, self.min_y(), spike.z - r);
        for p in between(foot, Pos::new(spike.x + r, h + 10, spike.z + r)) {
            let (dx, dz) = (p.x - spike.x, p.z - spike.z);
            if dx * dx + dz * dz <= r * r + 1 && p.y < h {
                self.put_feature_block(p, "minecraft:obsidian");
            } else if p.y > 65 {
                self.put_feature_block(p, "minecraft:air");
            }
        }
        if spike.guarded
            && let Some(bars) = self.p.data.block_index("minecraft:iron_bars").map(|b| self.p.default_of(b))
        {
            for dx in -2i32..=2 {
                for dz in -2i32..=2 {
                    for dy in 0..=3 {
                        let top = dy == 3;
                        let (x_edge, z_edge) = (dx.abs() == 2 || top, dz.abs() == 2 || top);
                        if !x_edge && !z_edge {
                            continue;
                        }
                        let mut s = bars;
                        for (side, on) in [
                            ("north", x_edge && dz != -2),
                            ("south", x_edge && dz != 2),
                            ("west", z_edge && dx != -2),
                            ("east", z_edge && dx != 2),
                        ] {
                            s = self.with_prop(s, side, if on { "true" } else { "false" });
                        }
                        self.set_block(Pos::new(spike.x + dx, h + dy, spike.z + dz), s, flag::ALL);
                    }
                }
            }
        }
        let uid = self.summon_end_crystal([spike.x as f64 + 0.5, (h + 1) as f64, spike.z as f64 + 0.5]);
        if let Some(i) = self.index_of(uid)
            && let EntityKind::EndCrystal { beam_target: beam, invulnerable: safe, .. } = &mut self.entities[i].kind
        {
            *beam = beam_target;
            *safe = invulnerable;
        }
        let p = Pos::new(spike.x, h + 1, spike.z);
        self.put_feature_block(p.below(), "minecraft:bedrock");
        if let Some(fire) = self.fire_state(p) {
            self.set_block(p, fire, flag::ALL);
        }
    }

    /// `EndGatewayFeature.place` without an exit (`delayedExitSearch`).
    fn place_end_gateway(&mut self, origin: Pos) {
        for p in between(at(origin, -1, -2, -1), at(origin, 1, 2, 1)) {
            let (x, y, z) = (p.x == origin.x, p.y == origin.y, p.z == origin.z);
            let end = (p.y - origin.y).abs() == 2;
            let id = if x && y && z {
                "minecraft:end_gateway"
            } else if y {
                "minecraft:air"
            } else if end && x && z || (x || z) && !end {
                "minecraft:bedrock"
            } else {
                "minecraft:air"
            };
            self.put_feature_block(p, id);
        }
    }
}
