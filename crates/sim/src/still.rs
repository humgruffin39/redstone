use crate::Sim;
use crate::entity::EntityKind;
use crate::explosion::Interaction;
use crate::level::flag;
use crate::living::{DamageSource, EffectInstance};
use crate::shooter::{potion_contents_effects, with_scaled_duration};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, path};

/// For coverage. Experience orbs and lightning are in their own modules.
pub const COPIED_TYPES: &[&str] = &[
    "minecraft:experience_orb",
    "minecraft:area_effect_cloud",
    "minecraft:lightning_bolt",
    "minecraft:end_crystal",
    "minecraft:evoker_fangs",
    "minecraft:ominous_item_spawner",
    "minecraft:marker",
    "minecraft:interaction",
    "minecraft:block_display",
    "minecraft:item_display",
    "minecraft:text_display",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Cloud {
    pub radius: f32,
    pub radius_on_use: f32,
    pub radius_per_tick: f32,
    /// Counted after the wait; -1 is for ever.
    pub duration: i32,
    pub duration_on_use: i32,
    pub wait_time: i32,
    pub reapplication_delay: i32,
    /// `minecraft:potion_contents` as SNBT.
    pub potion: Option<String>,
    pub potion_duration_scale: f32,
    pub waiting: bool,
    pub owner: Option<u64>,
    /// Who it has acted on, and the tick from which it may act on them again.
    pub victims: Vec<(u64, i32)>,
}

impl Default for Cloud {
    /// The cloud `/summon` makes.
    fn default() -> Cloud {
        Cloud {
            radius: 3.0,
            radius_on_use: 0.0,
            radius_per_tick: 0.0,
            duration: -1,
            duration_on_use: 0,
            wait_time: 20,
            reapplication_delay: 20,
            potion: None,
            potion_duration_scale: 1.0,
            waiting: false,
            owner: None,
            victims: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Block(StateId),
    Item(Option<Stack>),
    Text(String),
}

impl Sim {
    /// For entities without a living body. Returns false when the entity is gone.
    pub(crate) fn base_tick(&mut self, i: usize) -> bool {
        self.handle_portal(i);
        if !self.entities[i].alive {
            return false;
        }
        self.fluid_interaction(i);
        self.burn_tick(i);
        if !self.entities[i].alive {
            return false;
        }
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.entities[i].alive = false;
            return false;
        }
        self.entities[i].first_tick = false;
        true
    }

    pub fn summon_area_effect_cloud(&mut self, at: [f64; 3], cloud: Cloud) -> u64 {
        let i = self.add_entity(EntityKind::AreaEffectCloud(Box::new(cloud)), at, [0.0; 3]);
        self.entities[i].no_physics = true;
        self.entities[i].uid
    }

    pub(crate) fn lingering_cloud(&mut self, at: [f64; 3], stack: &Stack, owner: Option<u64>) {
        let c = stack.components.as_deref().and_then(|c| from_snbt(c).ok());
        let potion = c.as_ref().and_then(|c| path(c, &["minecraft:potion_contents"])).map(rdk_core::nbt::to_snbt);
        // The default scale of `LingeringPotionItem`.
        let scale = match c.as_ref().and_then(|c| path(c, &["minecraft:potion_duration_scale"])) {
            Some(Nbt::Float(f)) => *f,
            Some(Nbt::Double(d)) => *d as f32,
            _ => 0.25f32,
        };
        let radius = 3.0f32;
        let duration = 600;
        let cloud = Cloud {
            radius,
            radius_on_use: -0.5,
            duration,
            wait_time: 10,
            radius_per_tick: -radius / duration as f32,
            potion,
            potion_duration_scale: scale,
            owner,
            ..Cloud::default()
        };
        self.summon_area_effect_cloud(at, cloud);
    }

    pub(crate) fn cloud_tick(&mut self, i: usize) {
        if !self.base_tick(i) {
            return;
        }
        let ticks = self.entities[i].ticks as i64;
        let EntityKind::AreaEffectCloud(c) = &mut self.entities[i].kind else { return };
        if c.duration != -1 && ticks - c.wait_time as i64 >= c.duration as i64 {
            self.entities[i].alive = false;
            return;
        }
        c.waiting = ticks < c.wait_time as i64;
        if c.waiting {
            return;
        }
        if c.radius_per_tick != 0.0 {
            let radius = c.radius + c.radius_per_tick;
            if radius < 0.5f32 {
                self.entities[i].alive = false;
                return;
            }
            c.radius = radius.clamp(0.0, 32.0);
        }
        if ticks % 5 == 0 {
            self.cloud_give_effects(i, ticks as i32);
        }
    }

    fn cloud_give_effects(&mut self, i: usize, ticks: i32) {
        let uid = self.entities[i].uid;
        let EntityKind::AreaEffectCloud(c) = &mut self.entities[i].kind else { return };
        c.victims.retain(|v| ticks < v.1);
        let scale = c.potion_duration_scale;
        let effects: Vec<EffectInstance> = c
            .potion
            .as_deref()
            .map(potion_contents_effects)
            .unwrap_or_default()
            .into_iter()
            .map(|e| with_scaled_duration(e, scale))
            .collect();
        if effects.is_empty() {
            c.victims.clear();
            return;
        }
        let owner = c.owner;
        let mut radius = c.radius;
        let area = self.entities[i].aabb();
        let found: Vec<u64> =
            self.living_in(&area, crate::mob::EntityFilter::Living).into_iter().map(|j| self.entities[j].uid).collect();
        for u in found {
            let (Some(i), Some(j)) = (self.index_of(uid), self.index_of(u)) else { continue };
            let EntityKind::AreaEffectCloud(c) = &self.entities[i].kind else { return };
            if c.victims.iter().any(|v| v.0 == u)
                || self.living(j).dead_or_dying()
                || self.living(j).armor_stand.is_some()
                || !effects.iter().any(|e| self.can_be_affected(j, e.id))
            {
                continue;
            }
            let (p, me) = (self.entities[j].pos, self.entities[i].pos);
            let (xd, zd) = (p[0] - me[0], p[2] - me[2]);
            if xd * xd + zd * zd > (radius * radius) as f64 {
                continue;
            }
            let EntityKind::AreaEffectCloud(c) = &mut self.entities[i].kind else { return };
            c.victims.push((u, ticks + c.reapplication_delay));
            for e in &effects {
                let (Some(i), Some(j)) = (self.index_of(uid), self.index_of(u)) else { break };
                if crate::living::tables::EFFECTS.iter().any(|x| x.id == e.id && x.instantaneous) {
                    let owner = owner.and_then(|o| self.met(o));
                    self.instantaneous_effect(Some(i), owner, j, e.id, e.amplifier, 0.5);
                } else {
                    self.living_add_effect(j, e.clone());
                }
            }
            let Some(i) = self.index_of(uid) else { return };
            let EntityKind::AreaEffectCloud(c) = &mut self.entities[i].kind else { return };
            if c.radius_on_use != 0.0 {
                radius += c.radius_on_use;
                if radius < 0.5f32 {
                    self.entities[i].alive = false;
                    return;
                }
                c.radius = radius.clamp(0.0, 32.0);
            }
            if c.duration_on_use != 0 && c.duration != -1 {
                c.duration += c.duration_on_use;
                if c.duration <= 0 {
                    self.entities[i].alive = false;
                    return;
                }
            }
        }
    }

    pub fn summon_end_crystal(&mut self, at: [f64; 3]) -> u64 {
        let i = self.add_entity(
            EntityKind::EndCrystal { time: 0, show_bottom: true, beam_target: None, invulnerable: false },
            at,
            [0.0; 3],
        );
        // The draw only sets the beam's spin.
        let t = self.entities[i].random.next_int(100000);
        if let EntityKind::EndCrystal { time, .. } = &mut self.entities[i].kind {
            *time = t;
        }
        self.entities[i].uid
    }

    /// Unlike the others here, it runs no `baseTick`.
    pub(crate) fn crystal_tick(&mut self, i: usize) {
        if let EntityKind::EndCrystal { time, .. } = &mut self.entities[i].kind {
            *time += 1;
        }
        self.apply_block_effects(i);
        if !self.entities[i].alive {
            return;
        }
        self.handle_portal(i);
        let pos = self.entities[i].block_pos();
        if self.dragon_fight().is_some()
            && self.is_air(self.get(pos))
            && let Some(fire) = self.fire_state(pos)
        {
            self.set_block(pos, fire, flag::ALL);
        }
    }

    pub(crate) fn crystal_hurt(&mut self, i: usize, source: &'static str, by: Option<u64>) -> bool {
        if !self.entities[i].alive || crate::burn::is_fire(source) {
            return false;
        }
        let causing = by.and_then(|u| self.index_of(u));
        let src = DamageSource { kind: source, direct: by, causing: by, at: None };
        if matches!(self.entities[i].kind, EntityKind::EndCrystal { invulnerable: true, .. })
            && !src.is("minecraft:bypasses_invulnerability")
            && !causing.is_some_and(|j| self.is_creative(j))
        {
            return false;
        }
        if causing.is_some_and(|j| self.entity_type_id(j) == "minecraft:ender_dragon") {
            return false;
        }
        self.entities[i].alive = false;
        let explosion = matches!(
            source,
            "minecraft:fireworks"
                | "minecraft:explosion"
                | "minecraft:player_explosion"
                | "minecraft:bad_respawn_point"
        );
        if !explosion {
            let at = self.entities[i].pos;
            let kind = by.map(|_| "minecraft:player_explosion");
            self.explode_caused(Some(i), kind, by, None, at, 6.0, false, Interaction::Block);
        }
        let (uid, pos) = (self.entities[i].uid, self.entities[i].block_pos());
        self.dragon_fight_crystal_destroyed(uid, pos, &src);
        true
    }

    pub fn summon_evoker_fangs(&mut self, at: [f64; 3], warmup: i32) -> u64 {
        let kind = EntityKind::EvokerFangs { warmup, life: 22, sent_spike: false, owner: None };
        let i = self.add_entity(kind, at, [0.0; 3]);
        self.entities[i].uid
    }

    pub(crate) fn summon_evoker_fangs_by(&mut self, at: [f64; 3], angle: f32, warmup: i32, owner: u64) -> u64 {
        let kind = EntityKind::EvokerFangs { warmup, life: 22, sent_spike: false, owner: Some(owner) };
        let i = self.add_entity(kind, at, [0.0; 3]);
        self.entities[i].rot[0] = angle * (180.0f32 / std::f32::consts::PI);
        self.entities[i].uid
    }

    pub(crate) fn fangs_tick(&mut self, i: usize) {
        if !self.base_tick(i) {
            return;
        }
        let EntityKind::EvokerFangs { warmup, .. } = &mut self.entities[i].kind else { return };
        *warmup -= 1;
        if *warmup == -8 {
            let area = crate::mob::sensing::inflate(&self.entities[i].aabb(), 0.2, 0.0, 0.2);
            for j in self.living_in(&area, crate::mob::EntityFilter::Living) {
                self.fangs_deal_damage_to(i, j);
            }
        }
        let EntityKind::EvokerFangs { warmup, life, sent_spike, .. } = &mut self.entities[i].kind else { return };
        if *warmup < 0 {
            *sent_spike = true;
            *life -= 1;
            if *life < 0 {
                self.entities[i].alive = false;
            }
        }
    }

    fn fangs_deal_damage_to(&mut self, i: usize, j: usize) {
        let EntityKind::EvokerFangs { owner, .. } = self.entities[i].kind else { return };
        let owner = owner.and_then(|u| self.met(u)).filter(|&o| self.is_living(o));
        if self.living(j).dead_or_dying() || self.living(j).invulnerable || Some(j) == owner {
            return;
        }
        match owner {
            None => {
                self.hurt(j, "minecraft:magic", 6.0);
            }
            Some(o) => {
                if self.is_allied_to(o, j) {
                    return;
                }
                let (me, by) = (self.entities[i].uid, self.entities[o].uid);
                let src = crate::DamageSource {
                    kind: "minecraft:indirect_magic",
                    direct: Some(me),
                    causing: Some(by),
                    at: None,
                };
                if self.hurt_with(j, &src, 6.0) {
                    self.ench_post_attack_effects(j, &src);
                }
            }
        }
    }

    pub fn summon_ominous_item_spawner(&mut self, at: [f64; 3], stack: Stack) -> u64 {
        let i = self.add_entity(EntityKind::OminousItemSpawner { stack: Some(stack), spawn_after: 0 }, at, [0.0; 3]);
        self.entities[i].no_physics = true;
        let n = self.random.next_int_between(60, 120) as i64;
        if let EntityKind::OminousItemSpawner { spawn_after, .. } = &mut self.entities[i].kind {
            *spawn_after = n;
        }
        let p = self.entities[i].block_pos();
        self.chance(p, "an ominous item spawner lets its item go after a time drawn by chance");
        self.entities[i].uid
    }

    pub(crate) fn ominous_spawner_tick(&mut self, i: usize) {
        if !self.base_tick(i) {
            return;
        }
        let EntityKind::OminousItemSpawner { spawn_after, .. } = self.entities[i].kind else { return };
        // The sound 36 ticks earlier draws from the level's thread-safe sound generator.
        if (self.entities[i].ticks as i64) < spawn_after {
            return;
        }
        self.ominous_spawn_item(i);
        self.entities[i].alive = false;
        self.entity_event(i, GameEvent::EntityDie, None);
    }

    fn ominous_spawn_item(&mut self, i: usize) {
        let stack = match &mut self.entities[i].kind {
            EntityKind::OminousItemSpawner { stack, .. } => stack.take(),
            _ => None,
        };
        let Some(stack) = stack.filter(|s| s.count > 0) else { return };
        let at = self.entities[i].pos;
        let p = self.entities[i].block_pos();
        let spawned = if Sim::is_projectile_item(&stack.item) {
            // The spawner owns the projectile, but is gone before its first tick, and an owner that
            // is gone counts as none.
            let down = [0.0, -1.0, 0.0];
            let behaviors = self.dispense_methods(&stack);
            let shot = behaviors.iter().find(|b| crate::dispense::behavior_type(b) == "shoot_projectile");
            let (power, uncertainty) = crate::projectile::shot_config(shot);
            match self.as_projectile(Stack { count: 1, ..stack.clone() }, at, down, p) {
                Some(j) => {
                    self.shoot(j, down, power, uncertainty);
                    self.chance(p, "an ominous item spawner shoots a projectile whose spread is drawn by chance");
                    j
                }
                None => {
                    let item = stack.item.trim_start_matches("minecraft:").to_string();
                    self.note(p, format!("an ominous item spawner shoots {item}, which the simulator does not copy"));
                    return;
                }
            }
        } else {
            self.spawn_item(at, stack, 0)
        };
        let source = Some(Source::Entity(self.entities[spawned].uid));
        self.game_event(GameEvent::EntityPlace, at, Context::of(source, None));
    }

    pub fn summon_marker(&mut self, at: [f64; 3]) -> u64 {
        let i = self.add_entity(EntityKind::Marker, at, [0.0; 3]);
        self.entities[i].no_physics = true;
        self.entities[i].uid
    }

    pub fn summon_interaction(&mut self, at: [f64; 3], width: f32, height: f32, response: bool) -> u64 {
        let i = self.add_entity(
            EntityKind::Interaction { width, height, response, attack: None, interaction: None },
            at,
            [0.0; 3],
        );
        self.entities[i].no_physics = true;
        self.entities[i].uid
    }

    pub fn summon_block_display(&mut self, at: [f64; 3], state: StateId) -> u64 {
        self.summon_display(at, Shown::Block(state))
    }

    pub fn summon_item_display(&mut self, at: [f64; 3], stack: Option<Stack>) -> u64 {
        self.summon_display(at, Shown::Item(stack))
    }

    pub fn summon_text_display(&mut self, at: [f64; 3], text: &str) -> u64 {
        self.summon_display(at, Shown::Text(text.to_string()))
    }

    fn summon_display(&mut self, at: [f64; 3], shown: Shown) -> u64 {
        let i = self.add_entity(EntityKind::Display(shown), at, [0.0; 3]);
        self.entities[i].no_physics = true;
        self.entities[i].uid
    }
}
