//! Lightning, as `LightningBolt`: on its first tick it sets fire where it strikes and around it
//! (on normal and hard), powers a lightning rod it strikes and takes copper it strikes, and some
//! copper around, back toward unweathered; for as long as it flashes it sets every entity close by
//! alight and hurts it (`Entity.thunderHit`). Lightning comes from [`Sim::summon_lightning`] and
//! from thunderstorms (`ServerLevel.tickThunder`, in [`weather`](crate::weather)).

use crate::Sim;
use crate::entity::{EntityKind, cell};
use crate::level::flag;
use crate::vibration::GameEvent;
use rdk_core::Pos;
use rdk_core::data::StateId;

impl Sim {
    /// Puts a lightning bolt at `at`, as `/summon minecraft:lightning_bolt` would; with
    /// `visual_only` it neither burns nor hurts. Its first tick is the next one.
    pub fn summon_lightning(&mut self, at: [f64; 3], visual_only: bool) -> u64 {
        let kind = EntityKind::LightningBolt { life: 2, seed: 0, flashes: 0, visual_only, fires: 0, struck: Vec::new() };
        let i = self.add_entity(kind, at, [0.0; 3]);
        let r = &mut self.entities[i].random;
        // RANDOM: `this.seed = this.random.nextLong()`.
        let s = r.next_long();
        // RANDOM: `this.flashes = this.random.nextInt(3) + 1`.
        let n = r.next_int(3) + 1;
        if let EntityKind::LightningBolt { seed, flashes, .. } = &mut self.entities[i].kind {
            *seed = s;
            *flashes = n;
        }
        let p = self.entities[i].block_pos();
        self.chance(p, "lightning flashes a number of times drawn by chance");
        self.entities[i].uid
    }

    /// `LightningBolt.tick` on the server.
    pub(crate) fn lightning_tick(&mut self, i: usize) {
        if !self.base_tick(i) {
            return;
        }
        let EntityKind::LightningBolt { life, visual_only, .. } = self.entities[i].kind else { return };
        if life == 2 {
            // `Difficulty.NORMAL` or `HARD`.
            if self.difficulty_id() >= 2 {
                self.lightning_spawn_fire(i, 4);
            }
            self.power_lightning_rod(i);
            let strike = self.strike_position(i);
            self.clear_copper_on_lightning_strike(strike);
            self.entity_event(i, GameEvent::LightningStrike, None);
        }
        let EntityKind::LightningBolt { mut life, flashes, .. } = self.entities[i].kind else { return };
        life -= 1;
        if let EntityKind::LightningBolt { life: l, .. } = &mut self.entities[i].kind {
            *l = life;
        }
        if life < 0 {
            if flashes == 0 {
                // The entities that saw it are only for players' advancements.
                self.entities[i].alive = false;
            } else {
                let r = &mut self.entities[i].random;
                // RANDOM: `this.life < -this.random.nextInt(10)`.
                let wait = r.next_int(10);
                let at = self.entities[i].block_pos();
                self.chance(at, "lightning flashes again after a time drawn by chance");
                if life < -wait {
                    // RANDOM: `this.seed = this.random.nextLong()`.
                    let s = self.entities[i].random.next_long();
                    if let EntityKind::LightningBolt { life, flashes, seed, .. } = &mut self.entities[i].kind {
                        *flashes -= 1;
                        *life = 1;
                        *seed = s;
                    }
                    self.lightning_spawn_fire(i, 0);
                }
            }
        }
        let EntityKind::LightningBolt { life, .. } = self.entities[i].kind else { return };
        if life >= 0 && !visual_only {
            let p = self.entities[i].pos;
            let area = [p[0] - 3.0, p[1] - 3.0, p[2] - 3.0, p[0] + 3.0, p[1] + 6.0 + 3.0, p[2] + 3.0];
            let mut found = self.entities_in(&area, |_| true);
            found.retain(|&j| j != i && self.is_alive(j));
            let hit: Vec<u64> = found.iter().map(|&j| self.entities[j].uid).collect();
            for j in found {
                // A mob type's own `thunderHit` in place of `Entity`'s.
                let bolt = self.entities[i].uid;
                let handled = self.is_mob(j) && {
                    let kind = self.mob_kind(j);
                    kind.thunder_hit(self, j, bolt)
                };
                if !handled {
                    match &self.entities[j].kind {
                        // `ArmorStand.thunderHit`: nothing.
                        EntityKind::Living(l) if l.armor_stand.is_some() => {}
                        EntityKind::Attached(_) => self.attached_thunder_hit(j, bolt),
                        _ => self.thunder_hit(j),
                    }
                }
            }
            if let EntityKind::LightningBolt { struck, .. } = &mut self.entities[i].kind {
                struck.extend(hit);
            }
        }
    }

    /// `LightningBolt.getStrikePosition`: the block just under it.
    fn strike_position(&self, i: usize) -> Pos {
        let p = self.entities[i].pos;
        Pos::new(cell(p[0]), cell(p[1] - 1.0e-6), cell(p[2]))
    }

    /// `LightningBolt.spawnFire`: fire where it is, then at `extra` spots drawn around it, where
    /// air could hold fire.
    fn lightning_spawn_fire(&mut self, i: usize, extra: i32) {
        let EntityKind::LightningBolt { visual_only, .. } = self.entities[i].kind else { return };
        if visual_only {
            return;
        }
        let pos = self.entities[i].block_pos();
        if !self.can_spread_fire_around() {
            return;
        }
        self.lightning_fire_at(i, pos);
        for _ in 0..extra {
            let r = &mut self.entities[i].random;
            // RANDOM: `var7.offset(this.random.nextInt(3) - 1, this.random.nextInt(3) - 1,
            // this.random.nextInt(3) - 1)`.
            let dx = r.next_int(3) - 1;
            let dy = r.next_int(3) - 1;
            let dz = r.next_int(3) - 1;
            self.lightning_fire_at(i, Pos::new(pos.x + dx, pos.y + dy, pos.z + dz));
        }
        if extra > 0 {
            self.chance(pos, "lightning sets fire at spots around it drawn by chance");
        }
    }

    /// One spot of `spawnFire`: `BaseFireBlock.getState`, lit in air where it can stay.
    fn lightning_fire_at(&mut self, i: usize, at: Pos) {
        let Some(fire) = self.fire_state(at) else { return };
        if self.is_air(self.get(at)) && self.fire_can_survive(fire, at) {
            self.set_block(at, fire, flag::ALL);
            if let EntityKind::LightningBolt { fires, .. } = &mut self.entities[i].kind {
                *fires += 1;
            }
        }
    }

    /// `LightningBolt.powerLightningRod`.
    fn power_lightning_rod(&mut self, i: usize) {
        let strike = self.strike_position(i);
        let below = self.get(strike);
        if self.p.info(below).is_a("LightningRodBlock") {
            self.rod_on_lightning_strike(below, strike);
        }
    }

    /// `Entity.thunderHit`: one tick more of fire, eight seconds of it if that made none, and five
    /// damage of `lightning_bolt`. Mob types may have their own
    /// ([`MobKind::thunder_hit`](crate::mob::MobKind::thunder_hit)).
    pub(crate) fn thunder_hit(&mut self, j: usize) {
        self.set_fire_ticks(j, self.entities[j].fire + 1);
        if self.entities[j].fire == 0 {
            // `igniteForSeconds(8.0F)`.
            self.ignite(j, 160);
        }
        self.hurt(j, "minecraft:lightning_bolt", 5.0);
    }

    /// `LightningBolt.clearCopperOnLightningStrike`: copper struck goes back to unweathered, and
    /// three to five walks of one to eight steps from it each take a copper block they find a
    /// stage back. Waxed copper struck stays, but the walks still go.
    fn clear_copper_on_lightning_strike(&mut self, struck: Pos) {
        let s = self.get(struck);
        let waxed = self.wax_off(s).is_some();
        let weathering = self.is_weathering_copper(s);
        if !weathering && !waxed {
            return;
        }
        if weathering {
            let now = self.get(struck);
            let first = self.copper_first(now);
            self.set_block(struck, first, flag::ALL);
        }
        // RANDOM: `int strikesCount = random.nextInt(3) + 3`, from the level's generator.
        let strikes = self.random.next_int(3) + 3;
        for _ in 0..strikes {
            // RANDOM: `int stepCount = random.nextInt(8) + 1`.
            let steps = self.random.next_int(8) + 1;
            let mut work = struck;
            for _ in 0..steps {
                match self.random_step_cleaning_copper(work) {
                    Some(p) => work = p,
                    None => break,
                }
            }
        }
        self.chance(struck, "lightning takes the copper around back a stage along walks drawn by chance");
    }

    /// `LightningBolt.randomStepCleaningCopper`: up to ten spots in the cube around `pos`, drawn as
    /// they are tried; the first copper found goes a stage back, if it can, and is the next step.
    fn random_step_cleaning_copper(&mut self, pos: Pos) -> Option<Pos> {
        for _ in 0..10 {
            // RANDOM: `BlockPos.randomInCube(level.getRandom(), 10, pos, 1)`:
            // `minX + random.nextInt(3)`, then the same for y and z, one spot at a time.
            let x = pos.x - 1 + self.random.next_int(3);
            let y = pos.y - 1 + self.random.next_int(3);
            let z = pos.z - 1 + self.random.next_int(3);
            let c = Pos::new(x, y, z);
            let s = self.get(c);
            if self.is_weathering_copper(s) {
                if let Some(prev) = self.copper_previous(s) {
                    self.set_block(c, prev, flag::ALL);
                }
                return Some(c);
            }
        }
        None
    }

    /// `instanceof WeatheringCopper`: the copper blocks that weather.
    pub(crate) fn is_weathering_copper(&self, s: StateId) -> bool {
        self.p.info(s).classes.iter().any(|c| c.starts_with("Weathering"))
    }

    /// `HoneycombItem.WAX_OFF_BY_BLOCK`: the block a waxed copper block is without its wax.
    pub(crate) fn wax_off(&self, s: StateId) -> Option<u32> {
        let id = self.p.info(s).id.strip_prefix("minecraft:waxed_")?;
        self.p.data.block_index(&format!("minecraft:{id}"))
    }

    /// `WeatheringCopper.getPrevious(state)`: the block a stage less weathered, with the same
    /// property values.
    pub(crate) fn copper_previous(&self, s: StateId) -> Option<StateId> {
        if !self.is_weathering_copper(s) {
            return None;
        }
        let name = self.p.info(s).id.trim_start_matches("minecraft:");
        let prev = if name == "exposed_copper" {
            "copper_block".to_string()
        } else if let Some(rest) = name.strip_prefix("exposed_") {
            rest.to_string()
        } else if let Some(rest) = name.strip_prefix("weathered_") {
            format!("exposed_{rest}")
        } else {
            format!("weathered_{}", name.strip_prefix("oxidized_")?)
        };
        let b = self.p.data.block_index(&format!("minecraft:{prev}"))?;
        Some(self.with_properties_of(b, s))
    }

    /// `WeatheringCopper.getFirst(state)`: the unweathered block of its line.
    fn copper_first(&self, s: StateId) -> StateId {
        let mut out = s;
        while let Some(prev) = self.copper_previous(out) {
            out = prev;
        }
        out
    }
}
