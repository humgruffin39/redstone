//! `SpellcasterIllager`, `Evoker` and `Illusioner`: illagers that cast spells, the evoker's fangs,
//! vexes and wololo, the illusioner's mirror images and blindness, and its bow.

use super::illager::illager_ally;
use super::raider::{
    illager_can_attack,
    raider_finalize_spawn, raider_ai_step, raider_hurt, raider_loot_data, raider_pick_up_item,
    raider_removes_when_far_away, raider_requires_custom_persistence,
    register_raider_goals,
};
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, EffectInstance, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, NearestAttackableTargetGoal, RandomStrollGoal,
    RangedBowAttackGoal,
};
use crate::mob::sensing::{Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, atan2, cos, sin};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::{Dir, Pos};

/// `minecraft:evoker`.
#[derive(Debug)]
pub struct Evoker;

/// `minecraft:illusioner`.
#[derive(Debug)]
pub struct Illusioner;

/// `SpellcasterIllager.IllagerSpell` ids.
pub mod spell {
    pub const NONE: i32 = 0;
    pub const SUMMON_VEX: i32 = 1;
    pub const FANGS: i32 = 2;
    pub const WOLOLO: i32 = 3;
    pub const DISAPPEAR: i32 = 4;
    pub const BLINDNESS: i32 = 5;
}

/// `DyeColor.BLUE` and `DyeColor.RED`.
const BLUE: i32 = 11;
const RED: i32 = 14;

impl Sim {
    /// `SpellcasterIllager.isCastingSpell` on the server.
    pub fn spellcaster_is_casting(&self, i: usize) -> bool {
        self.raider(i).is_some_and(|r| r.spell_ticks > 0)
    }

    /// `SpellcasterIllager.setIsCastingSpell`.
    fn spellcaster_set_spell(&mut self, i: usize, spell: i32) {
        if let Some(r) = self.raider_mut(i) {
            r.spell = spell;
        }
    }
}

/// `SpellcasterIllager.customServerAiStep`, after `Mob`'s: the casting time runs down.
fn spellcaster_server_ai_step(sim: &mut Sim, i: usize) {
    if let Some(r) = sim.raider_mut(i)
        && r.spell_ticks > 0
    {
        r.spell_ticks -= 1;
    }
}

/// `SpellcasterIllager.SpellcasterCastingSpellGoal` (and `Evoker.EvokerCastingSpellGoal`, which
/// also looks at its wololo sheep): while a spell is cast the illager stands and stares.
#[derive(Clone, Debug)]
pub struct SpellcasterCastingSpellGoal {
    pub evoker: bool,
}

impl Goal for SpellcasterCastingSpellGoal {
    goal_basics!("SpellcasterCastingSpellGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.raider(me).is_some_and(|r| r.spell_ticks > 0)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.spellcaster_set_spell(me, spell::NONE);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        let (y, x) = (kind.max_head_y_rot(sim, me), kind.max_head_x_rot(sim, me));
        let wololo = if self.evoker { sim.raider(me).and_then(|r| r.wololo_target) } else { None };
        if let Some(t) = sim.mob_target(me) {
            sim.mob_look_at_entity_with(me, t, y, x);
        } else if let Some(t) = wololo.and_then(|u| sim.index_of(u)) {
            sim.mob_look_at_entity_with(me, t, y, x);
        }
    }
}

/// Which spell a [`SpellcasterUseSpellGoal`] casts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spell {
    /// `Evoker.EvokerSummonSpellGoal`.
    SummonVex,
    /// `Evoker.EvokerAttackSpellGoal`.
    Fangs,
    /// `Evoker.EvokerWololoSpellGoal`.
    Wololo,
    /// `Illusioner.IllusionerMirrorSpellGoal`.
    Mirror,
    /// `Illusioner.IllusionerBlindnessSpellGoal`.
    Blindness,
}

impl Spell {
    /// `getCastWarmupTime`.
    fn warmup(self) -> i32 {
        if self == Spell::Wololo { 40 } else { 20 }
    }

    /// `getCastingTime`.
    fn casting_time(self) -> i32 {
        match self {
            Spell::SummonVex => 100,
            Spell::Fangs => 40,
            Spell::Wololo => 60,
            Spell::Mirror | Spell::Blindness => 20,
        }
    }

    /// `getCastingInterval`.
    fn interval(self) -> i32 {
        match self {
            Spell::SummonVex | Spell::Mirror => 340,
            Spell::Fangs => 100,
            Spell::Wololo => 140,
            Spell::Blindness => 180,
        }
    }

    /// `getSpell`.
    fn id(self) -> i32 {
        match self {
            Spell::SummonVex => spell::SUMMON_VEX,
            Spell::Fangs => spell::FANGS,
            Spell::Wololo => spell::WOLOLO,
            Spell::Mirror => spell::DISAPPEAR,
            Spell::Blindness => spell::BLINDNESS,
        }
    }
}

/// `SpellcasterIllager.SpellcasterUseSpellGoal` and its spells: with a living target (the
/// wololo with none) and no spell going, at its interval it starts a spell that takes effect
/// after the warm-up.
#[derive(Clone, Debug)]
pub struct SpellcasterUseSpellGoal {
    pub spell: Spell,
    /// `attackWarmupDelay` and `nextAttackTickCount`.
    pub warmup: i32,
    pub next_attack_tick: i64,
    /// `IllusionerBlindnessSpellGoal.lastTargetId`, by entity id.
    pub last_target: Option<u64>,
}

impl SpellcasterUseSpellGoal {
    pub fn new(spell: Spell) -> SpellcasterUseSpellGoal {
        SpellcasterUseSpellGoal { spell, warmup: 0, next_attack_tick: 0, last_target: None }
    }

    /// `SpellcasterUseSpellGoal.canUse`.
    fn base_can_use(&self, sim: &Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.is_alive(t) {
            return false;
        }
        !sim.spellcaster_is_casting(me) && sim.entities[me].ticks as i64 >= self.next_attack_tick
    }

    /// `EvokerSummonSpellGoal.canUse`: fewer vexes about than `nextInt(8) + 1`.
    fn summon_can_use(&self, sim: &mut Sim, me: usize) -> bool {
        if !self.base_can_use(sim, me) {
            return false;
        }
        let t = Targeting::non_combat().range(16.0).ignore_line_of_sight().ignore_invisibility_testing();
        let area = inflate(&sim.entities[me].aabb(), 16.0, 16.0, 16.0);
        let vexes = sim.nearby_targeted(EntityFilter::Type("minecraft:vex"), &t, me, &area).len() as i32;
        // RANDOM: `Evoker.this.random.nextInt(8) + 1 > vexes`.
        sim.entities[me].random.next_int(8) + 1 > vexes
    }

    /// `EvokerWololoSpellGoal.canUse`: with no target, picks a blue sheep within 16.
    fn wololo_can_use(&self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_target(me).is_some()
            || sim.spellcaster_is_casting(me)
            || (sim.entities[me].ticks as i64) < self.next_attack_tick
            || !sim.rule_on("mob_griefing", true)
        {
            return false;
        }
        let mut t = Targeting::non_combat().range(16.0);
        t.selector = Some(|sim, _, j| sim.is_mob(j) && sim.mob_kind(j).sheep_color(sim, j) == Some(BLUE));
        let area = inflate(&sim.entities[me].aabb(), 16.0, 4.0, 16.0);
        let sheep = sim.nearby_targeted(EntityFilter::Type("minecraft:sheep"), &t, me, &area);
        if sheep.is_empty() {
            return false;
        }
        // RANDOM: `Evoker.this.random.nextInt(entities.size())`.
        let k = sim.entities[me].random.next_int(sheep.len() as i32) as usize;
        let uid = sim.entities[sheep[k]].uid;
        if let Some(r) = sim.raider_mut(me) {
            r.wololo_target = Some(uid);
        }
        true
    }

    /// `IllusionerBlindnessSpellGoal.canUse`: a new target, on a local difficulty over normal.
    fn blindness_can_use(&self, sim: &mut Sim, me: usize) -> bool {
        if !self.base_can_use(sim, me) {
            return false;
        }
        let Some(t) = sim.mob_target(me) else { return false };
        if Some(sim.entities[t].uid) == self.last_target {
            return false;
        }
        let p = sim.entities[me].block_pos();
        // `isHarderThan(Difficulty.NORMAL.ordinal())`.
        sim.effective_difficulty(p) > 2.0
    }

    /// `performSpellCasting`.
    fn perform(&mut self, sim: &mut Sim, me: usize) {
        match self.spell {
            Spell::SummonVex => evoker_summon_vexes(sim, me),
            Spell::Fangs => evoker_fangs(sim, me),
            Spell::Wololo => {
                let t = sim.raider(me).and_then(|r| r.wololo_target).and_then(|u| sim.index_of(u));
                if let Some(t) = t
                    && sim.is_alive(t)
                {
                    let kind = sim.mob_kind(t);
                    kind.set_sheep_color(sim, t, RED);
                }
            }
            Spell::Mirror => {
                sim.living_add_effect(me, EffectInstance::new("minecraft:invisibility", 1200, 0));
            }
            Spell::Blindness => {
                if let Some(t) = sim.mob_target(me) {
                    sim.living_add_effect(t, EffectInstance::new("minecraft:blindness", 400, 0));
                }
            }
        }
    }
}

impl Goal for SpellcasterUseSpellGoal {
    goal_basics!("SpellcasterUseSpellGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        match self.spell {
            Spell::SummonVex => self.summon_can_use(sim, me),
            Spell::Fangs => self.base_can_use(sim, me),
            Spell::Wololo => self.wololo_can_use(sim, me),
            Spell::Mirror => {
                self.base_can_use(sim, me) && sim.living(me).effect("minecraft:invisibility").is_none()
            }
            Spell::Blindness => self.blindness_can_use(sim, me),
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.spell == Spell::Wololo {
            return sim.raider(me).is_some_and(|r| r.wololo_target.is_some()) && self.warmup > 0;
        }
        sim.mob_target(me).is_some_and(|t| sim.is_alive(t)) && self.warmup > 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if self.spell == Spell::Blindness {
            // `IllusionerBlindnessSpellGoal.start` after `super.start()`; the order changes
            // nothing.
            self.last_target = sim.mob_target(me).map(|t| sim.entities[t].uid);
        }
        self.warmup = adjusted_tick_delay(false, self.spell.warmup());
        let ticks = sim.entities[me].ticks as i64;
        self.next_attack_tick = ticks + self.spell.interval() as i64;
        if let Some(r) = sim.raider_mut(me) {
            r.spell_ticks = self.spell.casting_time();
        }
        // The prepare sound draws nothing (pitch 1).
        sim.spellcaster_set_spell(me, self.spell.id());
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if self.spell == Spell::Wololo
            && let Some(r) = sim.raider_mut(me)
        {
            r.wololo_target = None;
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.warmup -= 1;
        if self.warmup == 0 {
            self.perform(sim, me);
            // The casting sound draws nothing (pitch 1).
        }
    }
}

/// `EvokerSummonSpellGoal.performSpellCasting`: three vexes within two blocks, a block up.
fn evoker_summon_vexes(sim: &mut Sim, me: usize) {
    let base = sim.entities[me].block_pos();
    let owner = sim.entities[me].uid;
    for _ in 0..3 {
        let r = &mut sim.entities[me].random;
        // RANDOM: `-2 + Evoker.this.random.nextInt(5)` for x, then for z.
        let dx = -2 + r.next_int(5);
        let dz = -2 + r.next_int(5);
        let pos = Pos::new(base.x + dx, base.y + 1, base.z + dz);
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let mut opts = MobOptions { reason: Some(SpawnReason::MobSummoned), ..Default::default() };
        opts.living.y_rot = Some(0.0);
        // `EntityTypes.VEX.create`, `snapTo(pos, 0, 0)`, `finalizeSpawn(MOB_SUMMONED)`.
        let vex = sim.summon_mob("minecraft:vex", at, &opts);
        if let Some(vex) = vex {
            sim.vex_set_owner(vex, Some(owner));
            sim.vex_set_bound_origin(vex, Some(pos));
            // RANDOM: `20 * (30 + Evoker.this.random.nextInt(90))`, the vex's `setLimitedLife`.
            let life = 20 * (30 + sim.entities[me].random.next_int(90));
            sim.vex_set_limited_life(vex, life);
            if let Some(j) = sim.index_of(vex) {
                sim.share_team(me, j);
            }
            sim.game_event_at(GameEvent::EntityPlace, pos, Context::source(Some(Source::Entity(owner))));
        }
    }
}

/// `EvokerAttackSpellGoal.performSpellCasting`: close by, two rings of fangs around the evoker;
/// further off, a line of sixteen toward the target.
fn evoker_fangs(sim: &mut Sim, me: usize) {
    let Some(t) = sim.mob_target(me) else { return };
    let (tp, mp) = (sim.entities[t].pos, sim.entities[me].pos);
    let min_y = tp[1].min(mp[1]);
    let max_y = tp[1].max(mp[1]) + 1.0;
    let angle = atan2(tp[2] - mp[2], tp[0] - mp[0]) as f32;
    let pi = std::f32::consts::PI;
    if sim.dist_sqr_between(me, t) < 9.0 {
        for i in 0..5 {
            let a = angle + i as f32 * pi * 0.4;
            let (x, z) = (mp[0] + cos(a as f64) as f64 * 1.5, mp[2] + sin(a as f64) as f64 * 1.5);
            create_spell_entity(sim, me, x, z, min_y, max_y, a, 0);
        }
        for i in 0..8 {
            let a = angle + i as f32 * pi * 2.0 / 8.0 + (std::f64::consts::PI * 2.0 / 5.0) as f32;
            let (x, z) = (mp[0] + cos(a as f64) as f64 * 2.5, mp[2] + sin(a as f64) as f64 * 2.5);
            create_spell_entity(sim, me, x, z, min_y, max_y, a, 3);
        }
    } else {
        for i in 0..16 {
            let reach = 1.25 * (i + 1) as f64;
            let (x, z) = (mp[0] + cos(angle as f64) as f64 * reach, mp[2] + sin(angle as f64) as f64 * reach);
            create_spell_entity(sim, me, x, z, min_y, max_y, angle, i);
        }
    }
}

/// `EvokerAttackSpellGoal.createSpellEntity`: fangs on the first block down from `maxY` with a
/// sturdy top, to a block below `minY`, standing on whatever collision shape is there.
#[allow(clippy::too_many_arguments)]
fn create_spell_entity(sim: &mut Sim, me: usize, x: f64, z: f64, min_y: f64, max_y: f64, angle: f32, delay: i32) {
    let mut pos = crate::path::containing(x, max_y, z);
    let mut top = 0.0;
    let mut success = false;
    loop {
        let below = pos.below();
        if sim.sturdy_at(below, Dir::Up) {
            let s = sim.get(pos);
            if !sim.is_air(s) {
                let boxes = sim.p.data.boxes(s);
                if !boxes.is_empty() {
                    top = boxes.iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
                }
            }
            success = true;
            break;
        }
        pos = pos.below();
        if pos.y < min_y.floor() as i32 - 1 {
            break;
        }
    }
    if success {
        let at = [x, pos.y as f64 + top, z];
        let owner = sim.entities[me].uid;
        // OWNER: `new EvokerFangs(..., Evoker.this)` keeps the evoker as owner.
        sim.summon_evoker_fangs_by(at, angle, delay, owner);
        sim.game_event(GameEvent::EntityPlace, at, Context::source(Some(Source::Entity(owner))));
    }
}

/// `SpellcasterIllager.registerGoals` (`Raider`'s), then the evoker's and illusioner's shared
/// targets: hurt-by with alerts, players and villagers remembered unseen for 300 ticks.
fn spellcaster_targets(sim: &mut Sim, i: usize, golem_unseen: i32) {
    let mut player = NearestAttackableTargetGoal::new(EntityFilter::Player, true);
    player.base.unseen_memory_ticks = 300;
    let mut villager = NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractVillager"), false);
    villager.base.unseen_memory_ticks = 300;
    let mut golem = NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), false);
    golem.base.unseen_memory_ticks = golem_unseen;
    let m = sim.mob_mut(i);
    m.targets.add(1, HurtByTargetGoal::new(vec!["Raider"]).set_alert_others(Vec::new()));
    m.targets.add(2, player);
    m.targets.add(3, villager);
    m.targets.add(3, golem);
}

impl MobKind for Evoker {
    /// `Evoker.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        register_raider_goals(sim, i);
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(1, SpellcasterCastingSpellGoal { evoker: true });
        m.goals.add(2, AvoidEntityGoal::new(EntityFilter::Player, 8.0, 0.6, 1.0));
        m.goals.add(3, AvoidEntityGoal::new(EntityFilter::Type("minecraft:creaking"), 8.0, 0.6, 1.0));
        m.goals.add(4, SpellcasterUseSpellGoal::new(Spell::SummonVex));
        m.goals.add(5, SpellcasterUseSpellGoal::new(Spell::Fangs));
        m.goals.add(6, SpellcasterUseSpellGoal::new(Spell::Wololo));
        m.goals.add(8, RandomStrollGoal::new(0.6));
        m.goals.add(9, LookAtPlayerGoal::with(EntityFilter::Player, 3.0, 1.0, false));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
        spellcaster_targets(sim, i, 60);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        raider_finalize_spawn(sim, i, reason, true);
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        raider_ai_step(sim, i);
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        spellcaster_server_ai_step(sim, i);
    }

    fn can_attack(&self, sim: &Sim, _i: usize, target: usize) -> bool {
        illager_can_attack(sim, target)
    }

    /// `Evoker.considersEntityAsAlly`: itself, other illagers, and vexes it (or an ally)
    /// summoned.
    fn considers_entity_as_ally(&self, sim: &Sim, i: usize, other: usize) -> bool {
        other == i
            || illager_ally(sim, i, other)
            || sim.vex_owner(other).and_then(|_| sim.root_owner(other)).is_some_and(|owner| owner == i || sim.same_team(i, owner) || illager_ally(sim, i, owner))
    }

    /// `Raider.die`, before `LivingEntity`'s.
    fn died(&self, sim: &mut Sim, i: usize, src: &DamageSource) {
        sim.raid_raider_died(i, src.causing);
    }

    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        raider_requires_custom_persistence(sim, i)
    }

    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        raider_pick_up_item(sim, i, item);
    }

    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        raider_loot_data(sim, i)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }
}

impl MobKind for Illusioner {
    /// `Illusioner.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        register_raider_goals(sim, i);
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(1, SpellcasterCastingSpellGoal { evoker: false });
        m.goals.add(3, AvoidEntityGoal::new(EntityFilter::Type("minecraft:creaking"), 8.0, 1.0, 1.2));
        m.goals.add(4, SpellcasterUseSpellGoal::new(Spell::Mirror));
        m.goals.add(5, SpellcasterUseSpellGoal::new(Spell::Blindness));
        m.goals.add(6, RangedBowAttackGoal::new(0.5, 20, 15.0));
        m.goals.add(8, RandomStrollGoal::new(0.6));
        m.goals.add(9, LookAtPlayerGoal::with(EntityFilter::Player, 3.0, 1.0, false));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
        spellcaster_targets(sim, i, 300);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    /// `Illusioner.finalizeSpawn`: a bow (no enchanting draws), then `Raider`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let bow = sim.stack_of("minecraft:bow");
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(bow);
        raider_finalize_spawn(sim, i, reason, true);
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        raider_ai_step(sim, i);
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        spellcaster_server_ai_step(sim, i);
    }

    fn can_attack(&self, sim: &Sim, _i: usize, target: usize) -> bool {
        illager_can_attack(sim, target)
    }

    fn considers_entity_as_ally(&self, sim: &Sim, i: usize, other: usize) -> bool {
        illager_ally(sim, i, other)
    }

    /// `Raider.die`, before `LivingEntity`'s.
    fn died(&self, sim: &mut Sim, i: usize, src: &DamageSource) {
        sim.raid_raider_died(i, src.causing);
    }

    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        raider_requires_custom_persistence(sim, i)
    }

    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        raider_pick_up_item(sim, i, item);
    }

    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        raider_loot_data(sim, i)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }

    /// `Illusioner.performRangedAttack`: the same bow shot as `AbstractSkeleton`'s.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, power: f32) {
        sim.mob_bow_attack(i, target, power);
    }
}
