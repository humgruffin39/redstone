use crate::Sim;
use crate::entity::{EntityKind, cell};
use crate::level::flag;
use crate::vibration::GameEvent;
use rdk_core::Pos;
use rdk_core::data::StateId;

impl Sim {
    /// With `visual_only` it neither burns nor hurts. Its first tick is the next one.
    pub fn summon_lightning(&mut self, at: [f64; 3], visual_only: bool) -> u64 {
        let kind =
            EntityKind::LightningBolt { life: 2, seed: 0, flashes: 0, visual_only, fires: 0, struck: Vec::new() };
        let i = self.add_entity(kind, at, [0.0; 3]);
        let r = &mut self.entities[i].random;
        let s = r.next_long();
        let n = r.next_int(3) + 1;
        if let EntityKind::LightningBolt { seed, flashes, .. } = &mut self.entities[i].kind {
            *seed = s;
            *flashes = n;
        }
        let p = self.entities[i].block_pos();
        self.chance(p, "lightning flashes a number of times drawn by chance");
        self.entities[i].uid
    }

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
                let wait = r.next_int(10);
                let at = self.entities[i].block_pos();
                self.chance(at, "lightning flashes again after a time drawn by chance");
                if life < -wait {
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
                        // `ArmorStand.thunderHit` does nothing.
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

    /// The block just under it.
    fn strike_position(&self, i: usize) -> Pos {
        let p = self.entities[i].pos;
        Pos::new(cell(p[0]), cell(p[1] - 1.0e-6), cell(p[2]))
    }

    /// `extra` is how many spots drawn around it may burn too.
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
            let dx = r.next_int(3) - 1;
            let dy = r.next_int(3) - 1;
            let dz = r.next_int(3) - 1;
            self.lightning_fire_at(i, Pos::new(pos.x + dx, pos.y + dy, pos.z + dz));
        }
        if extra > 0 {
            self.chance(pos, "lightning sets fire at spots around it drawn by chance");
        }
    }

    fn lightning_fire_at(&mut self, i: usize, at: Pos) {
        let Some(fire) = self.fire_state(at) else { return };
        if self.is_air(self.get(at)) && self.fire_can_survive(fire, at) {
            self.set_block(at, fire, flag::ALL);
            if let EntityKind::LightningBolt { fires, .. } = &mut self.entities[i].kind {
                *fires += 1;
            }
        }
    }

    fn power_lightning_rod(&mut self, i: usize) {
        let strike = self.strike_position(i);
        let below = self.get(strike);
        if self.p.info(below).is_a("LightningRodBlock") {
            self.rod_on_lightning_strike(below, strike);
        }
    }

    /// `Entity.thunderHit`; a mob type may have its own
    /// ([`MobKind::thunder_hit`](crate::mob::MobKind::thunder_hit)).
    pub(crate) fn thunder_hit(&mut self, j: usize) {
        self.set_fire_ticks(j, self.entities[j].fire + 1);
        if self.entities[j].fire == 0 {
            // `igniteForSeconds(8.0F)`.
            self.ignite(j, 160);
        }
        self.hurt(j, "minecraft:lightning_bolt", 5.0);
    }

    /// Waxed copper struck stays as it is, but the walks from it still go.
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
        let strikes = self.random.next_int(3) + 3;
        for _ in 0..strikes {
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

    /// Each spot is drawn only as it is tried. The first copper found is the next step, even if it
    /// cannot go a stage back.
    fn random_step_cleaning_copper(&mut self, pos: Pos) -> Option<Pos> {
        for _ in 0..10 {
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

    /// `instanceof WeatheringCopper`.
    pub(crate) fn is_weathering_copper(&self, s: StateId) -> bool {
        self.p.info(s).classes.iter().any(|c| c.starts_with("Weathering"))
    }

    /// `HoneycombItem.WAX_OFF_BY_BLOCK`.
    pub(crate) fn wax_off(&self, s: StateId) -> Option<u32> {
        let id = self.p.info(s).id.strip_prefix("minecraft:waxed_")?;
        self.p.data.block_index(&format!("minecraft:{id}"))
    }

    /// The block a stage less weathered, with the same property values.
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

    fn copper_first(&self, s: StateId) -> StateId {
        let mut out = s;
        while let Some(prev) = self.copper_previous(out) {
            out = prev;
        }
        out
    }
}
