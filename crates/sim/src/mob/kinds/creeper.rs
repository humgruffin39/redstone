//! `Creeper`: it creeps up on players, swells and explodes (twice as hard when charged by
//! lightning), keeps away from cats and ocelots, and a charged creeper's blast takes heads.

use crate::Sim;
use crate::explosion::Interaction;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::loot::LootParams;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    RandomLookAroundGoal, RandomStrollGoal,
};
use crate::mob::{EntityFilter, MobExt, MobKind};
use crate::still::Cloud;
use crate::vibration::GameEvent;
use std::any::Any;

/// `minecraft:creeper`.
#[derive(Debug)]
pub struct Creeper;

/// What a creeper keeps.
#[derive(Clone, Debug)]
pub struct CreeperExt {
    /// `oldSwell`, `swell`, `maxSwell` and `explosionRadius`.
    pub old_swell: i32,
    pub swell: i32,
    pub max_swell: i32,
    pub explosion_radius: i32,
    /// `DATA_SWELL_DIR`, `DATA_IS_POWERED` and `DATA_IS_IGNITED`.
    pub swell_dir: i32,
    pub powered: bool,
    pub ignited: bool,
    /// `droppedSkulls`.
    pub dropped_skulls: bool,
}

impl Default for CreeperExt {
    fn default() -> CreeperExt {
        CreeperExt {
            old_swell: 0,
            swell: 0,
            max_swell: 30,
            explosion_radius: 3,
            swell_dir: -1,
            powered: false,
            ignited: false,
            dropped_skulls: false,
        }
    }
}

impl MobExt for CreeperExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    /// The creeper state of the mob with id `uid`.
    pub fn creeper_by_id(&self, uid: u64) -> Option<&CreeperExt> {
        self.mob_ext::<CreeperExt>(self.index_of(uid)?)
    }

    fn creeper_mut(&mut self, i: usize) -> Option<&mut CreeperExt> {
        self.mob_ext_mut::<CreeperExt>(i)
    }

    /// `Creeper.mobInteract` with `#creeper_igniters` (flint and steel or a fire charge): the
    /// sound's pitch is drawn, and it is lit (`ignite`).
    pub fn creeper_ignite(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if self.creeper_mut(i).is_none() {
            return false;
        }
        // RANDOM: `this.random.nextFloat() * 0.4F + 0.8F`, the igniting sound's pitch.
        self.entities[i].random.next_float();
        if let Some(c) = self.creeper_mut(i) {
            c.ignited = true;
        }
        true
    }

    /// `Creeper.explodeCreeper`: dead at once, a blast of 3 (6 when powered), a cloud of its
    /// effects, and it is gone.
    fn creeper_explode(&mut self, i: usize) {
        let Some(c) = self.creeper_mut(i).cloned() else { return };
        let multiplier = if c.powered { 2.0 } else { 1.0 };
        self.living_mut(i).dead = true;
        let at = self.entities[i].pos;
        self.explode(Some(i), None, None, at, c.explosion_radius as f32 * multiplier, false, Interaction::Mob);
        // `spawnLingeringCloud`.
        let effects = self.living(i).effects.clone();
        if !effects.is_empty() {
            let list: Vec<String> = effects
                .iter()
                .map(|e| format!("{{id:\"{}\",duration:{},amplifier:{}b}}", e.id, e.duration, e.amplifier))
                .collect();
            let radius = 2.5f32;
            let duration = 300;
            let cloud = Cloud {
                radius,
                radius_on_use: -0.5,
                wait_time: 10,
                duration,
                potion_duration_scale: 0.25,
                radius_per_tick: -radius / duration as f32,
                potion: Some(format!("{{custom_effects:[{}]}}", list.join(","))),
                ..Cloud::default()
            };
            self.summon_area_effect_cloud(at, cloud);
        }
        // `triggerOnDeathMobEffects(KILLED)`, then `discard`, whose own trigger finds none.
        self.living_death_mob_effects(i);
        self.entities[i].alive = false;
    }
}

/// `SwellGoal`: with a target within 3 it stands and swells while it sees it within 7.
#[derive(Clone, Debug)]
pub struct SwellGoal {
    /// The target, by entity id.
    pub target: Option<u64>,
}

impl Goal for SwellGoal {
    goal_basics!("SwellGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let dir = sim.mob_ext::<CreeperExt>(me).map_or(-1, |c| c.swell_dir);
        let near = sim
            .mob_target(me)
            .is_some_and(|t| !sim.living(t).dead_or_dying() && sim.dist_sqr_between(me, t) < 9.0);
        dir > 0 || near
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        self.target = sim.mob(me).target;
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.target = None;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let t = self.target.and_then(|u| sim.index_of(u)).filter(|&t| sim.is_living(t) && !sim.living(t).dead_or_dying());
        let dir = match t {
            Some(t) if sim.dist_sqr_between(me, t) > 49.0 => -1,
            Some(t) if !sim.mob_has_line_of_sight(me, t) => -1,
            Some(_) => 1,
            None => -1,
        };
        if let Some(c) = sim.creeper_mut(me) {
            c.swell_dir = dir;
        }
    }
}

impl MobKind for Creeper {
    /// `Creeper.mobInteract`: `#creeper_igniters` light it; one that wears out wears by one, and
    /// another is used up, even by a creative player.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let Some(st) = sim.living(player).item(hand).cloned() else { return false };
        if !crate::mob::goals::item_in_tag(sim, &st, "minecraft:creeper_igniters") {
            return false;
        }
        let uid = sim.entities[i].uid;
        sim.creeper_ignite(uid);
        if sim.p.data.item(&st.item).is_some_and(|it| it.max_damage > 0) {
            sim.player_hurt_held(player, hand, 1);
        } else {
            sim.living_mut(player).equipment[hand as usize] =
                (st.count > 1).then_some(crate::world::Stack { count: st.count - 1, ..st });
        }
        true
    }

    /// `Creeper.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(1, float);
        m.goals.add(2, SwellGoal { target: None });
        m.goals.add(3, AvoidEntityGoal::new(EntityFilter::Type("minecraft:ocelot"), 6.0, 1.0, 1.2));
        m.goals.add(3, AvoidEntityGoal::new(EntityFilter::Type("minecraft:cat"), 6.0, 1.0, 1.2));
        m.goals.add(4, MeleeAttackGoal::new(1.0, false));
        m.goals.add(5, RandomStrollGoal::water_avoiding(0.8));
        m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(6, RandomLookAroundGoal::new());
        m.targets.add(1, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
        m.targets.add(2, HurtByTargetGoal::new(Vec::new()));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CreeperExt::default()))
    }

    /// `Creeper.tick` before `Mob`'s: the fuse burns up or down, and at its end it explodes.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        if !sim.is_alive(i) {
            return;
        }
        let Some(c) = sim.creeper_mut(i) else { return };
        c.old_swell = c.swell;
        if c.ignited {
            c.swell_dir = 1;
        }
        let primed = c.swell_dir > 0 && c.swell == 0;
        c.swell += c.swell_dir;
        if c.swell < 0 {
            c.swell = 0;
        }
        let explode = c.swell >= c.max_swell;
        if explode {
            c.swell = c.max_swell;
        }
        if primed {
            // The primed sound has a fixed pitch.
            sim.entity_event(i, GameEvent::PrimeFuse, None);
        }
        if explode {
            sim.creeper_explode(i);
        }
    }

    /// `Creeper.setTarget`: never a goat.
    fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
        if target.is_some_and(|t| sim.is_living(t) && sim.living(t).id == "minecraft:goat") {
            return;
        }
        sim.mob_set_target_default(i, target);
    }

    /// `Creeper.getMaxFallDistance`: with a target it will drop as far as its health allows.
    fn max_fall_distance(&self, sim: &Sim, i: usize) -> Option<i32> {
        let allowed = if sim.mob(i).target.is_none() { 0.0 } else { sim.living(i).health - 1.0 };
        Some((allowed + 3.0).floor() as i32)
    }

    /// `Creeper.causeFallDamage`: a fall swells it, up to five short of its fuse.
    fn after_cause_fall_damage(&self, sim: &mut Sim, i: usize, fall: f64) {
        if let Some(c) = sim.creeper_mut(i) {
            c.swell += (fall * 1.5) as i32;
            if c.swell > c.max_swell - 5 {
                c.swell = c.max_swell - 5;
            }
        }
    }

    /// `Creeper.doHurtTarget`: its melee goal only brings it close; it never bites.
    fn do_hurt_target(&self, _sim: &mut Sim, _i: usize, _target: usize) -> bool {
        true
    }

    /// `Creeper.thunderHit`: `Entity.thunderHit`, then lightning charges it.
    fn thunder_hit(&self, sim: &mut Sim, i: usize, _bolt: u64) -> bool {
        sim.thunder_hit(i);
        if let Some(c) = sim.creeper_mut(i) {
            c.powered = true;
        }
        true
    }

    /// `Creeper.killedEntity`: a charged creeper's victim drops its head once
    /// (`charged_creeper/root`), if the creeper may drop loot.
    fn killed_entity(&self, sim: &mut Sim, i: usize, victim: usize, _src: &DamageSource) -> bool {
        let should_drop = !sim.living(i).is_baby() && sim.rule_on("mob_drops", true);
        let ready = sim.mob_ext::<CreeperExt>(i).is_some_and(|c| c.powered && !c.dropped_skulls);
        if should_drop && ready {
            // `charged_creeper/root` picks the victim type's table with `entity_properties`
            // conditions; written out here.
            let table = match sim.living(victim).id.as_str() {
                "minecraft:piglin" => Some("minecraft:charged_creeper/piglin"),
                "minecraft:creeper" => Some("minecraft:charged_creeper/creeper"),
                "minecraft:skeleton" => Some("minecraft:charged_creeper/skeleton"),
                "minecraft:wither_skeleton" => Some("minecraft:charged_creeper/wither_skeleton"),
                "minecraft:zombie" => Some("minecraft:charged_creeper/zombie"),
                _ => None,
            };
            if let Some(table) = table {
                let params = LootParams { entity: true, this: Some(victim), at: Some(sim.entities[victim].pos), ..LootParams::block(sim.entities[victim].block_pos(), sim.air()) };
                let params = LootParams { state: None, ..params };
                let at = sim.entities[victim].pos;
                for st in sim.loot_table(table, &params) {
                    if st.count > 0 {
                        sim.spawn_item(at, st, 10);
                        if let Some(c) = sim.creeper_mut(i) {
                            c.dropped_skulls = true;
                        }
                    }
                }
            }
        }
        true
    }
}
