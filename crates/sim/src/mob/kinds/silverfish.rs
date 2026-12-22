//! `Silverfish`: a small monster that hunts players, calls the silverfish hidden in infested
//! blocks around it when hurt, and hides in stone when it has nothing to do.

use crate::Sim;
use crate::goal_basics;
use crate::living::DamageSource;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    ClimbOnTopOfPowderSnowGoal, FloatGoal, HurtByTargetGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    RandomStrollGoal,
};
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions};
use rdk_core::{Dir, Pos};

/// `minecraft:silverfish`.
#[derive(Debug)]
pub struct Silverfish;

/// The blocks `InfestedBlock` registers a host for.
const HOSTS: &[&str] = &[
    "minecraft:stone",
    "minecraft:cobblestone",
    "minecraft:stone_bricks",
    "minecraft:mossy_stone_bricks",
    "minecraft:cracked_stone_bricks",
    "minecraft:chiseled_stone_bricks",
    "minecraft:deepslate",
];

impl Sim {
    /// `InfestedBlock.isCompatibleHostBlock`.
    pub(crate) fn is_infestable_host(&self, s: rdk_core::data::StateId) -> bool {
        HOSTS.contains(&self.p.info(s).id.as_str())
    }

    /// `InfestedBlock.infestedStateByHost`.
    fn infested_state_by_host(&self, s: rdk_core::data::StateId) -> Option<rdk_core::data::StateId> {
        let id = self.p.info(s).id.trim_start_matches("minecraft:").to_string();
        let block = self.p.data.block_index(&format!("minecraft:infested_{id}"))?;
        Some(self.with_properties_of(block, s))
    }

    /// `InfestedBlock.spawnInfestation`: a silverfish, made as by `EntityType.create` (no
    /// `finalizeSpawn`), placed in the middle of the block facing south.
    pub(crate) fn spawn_infestation(&mut self, pos: Pos) {
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let opts = MobOptions { reason: None, ..Default::default() };
        let Some(uid) = self.summon_mob("minecraft:silverfish", at, &opts) else { return };
        if let Some(i) = self.index_of(uid) {
            // `snapTo(x, y, z, 0, 0)` leaves the head and body as the constructor turned them.
            let l = self.living_mut(i);
            l.y_rot = 0.0;
            l.x_rot = 0.0;
            l.y_rot_o = 0.0;
            l.x_rot_o = 0.0;
        }
    }
}

impl MobKind for Silverfish {
    /// `Silverfish.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(1, float);
        m.goals.add(1, ClimbOnTopOfPowderSnowGoal);
        m.goals.add(3, WakeUpFriendsGoal);
        m.goals.add(4, MeleeAttackGoal::new(1.0, false));
        m.goals.add(5, MergeWithStoneGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
    }

    /// `Silverfish.hurtServer`: damage from an entity (or of `#always_triggers_silverfish`) sets
    /// the friends goal going.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        if src.causing.is_some() || src.is("minecraft:always_triggers_silverfish") {
            // `SilverfishWakeUpFriendsGoal.notifyHurt`.
            let e = ext_mut(sim, i);
            if e.look_for_friends == 0 {
                e.look_for_friends = adjusted_tick_delay(false, 20);
            }
        }
        sim.living_hurt_server(i, src, amount)
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(SilverfishExt::default()))
    }

    /// `Silverfish.tick`: the body follows the yaw before anything else.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let l = sim.living_mut(i);
        l.y_body_rot = l.y_rot;
    }

    /// `Silverfish.getWalkTargetValue`: stone it could hide in is best.
    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        if sim.is_infestable_host(sim.get(pos.below())) { 10.0 } else { sim.default_walk_target_value(i, pos) }
    }
}

/// What a silverfish keeps: `SilverfishWakeUpFriendsGoal.lookForFriends`, which a hurt from
/// inside its own goals sets too.
#[derive(Clone, Debug, Default)]
pub struct SilverfishExt {
    pub look_for_friends: i32,
}

impl MobExt for SilverfishExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut SilverfishExt {
    sim.mob_ext_mut::<SilverfishExt>(i).expect("a silverfish")
}

/// `Silverfish.SilverfishWakeUpFriendsGoal`.
#[derive(Clone, Debug)]
pub struct WakeUpFriendsGoal;

/// The offsets `SilverfishWakeUpFriendsGoal.tick` tries along one axis: 0, 1, -1, 2, -2...
fn spiral(max: i32) -> Vec<i32> {
    let mut out = Vec::new();
    let mut o = 0;
    while o <= max && o >= -max {
        out.push(o);
        o = (if o <= 0 { 1 } else { 0 }) - o;
    }
    out
}

impl Goal for WakeUpFriendsGoal {
    goal_basics!("SilverfishWakeUpFriendsGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext_mut(sim, me).look_for_friends > 0
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let e = ext_mut(sim, me);
        e.look_for_friends -= 1;
        if e.look_for_friends > 0 {
            return;
        }
        let base = sim.entities[me].block_pos();
        for y in spiral(5) {
            for x in spiral(10) {
                for z in spiral(10) {
                    let p = Pos::new(base.x + x, base.y + y, base.z + z);
                    let s = sim.get(p);
                    if sim.p.info(s).is_a("InfestedBlock") {
                        if sim.rule_on("mob_griefing", true) {
                            let uid = sim.entities[me].uid;
                            sim.destroy_block_by(p, true, Some(crate::vibration::Source::Entity(uid)), 512);
                        } else if let Some(host) = sim.field_block(s, "hostBlock") {
                            let ns = sim.with_properties_of(host, s);
                            sim.set_block(p, ns, 3);
                        }
                        // RANDOM: `random.nextBoolean()`: stop here half the time.
                        if sim.entities[me].random.next_bool() {
                            return;
                        }
                    }
                }
            }
        }
    }
}

/// `Silverfish.SilverfishMergeWithStoneGoal`: a `RandomStrollGoal` (interval 10) that, now and
/// then with nothing to chase, crawls into the stone block beside it.
#[derive(Clone, Debug)]
pub struct MergeWithStoneGoal {
    stroll: RandomStrollGoal,
    selected: Option<Dir>,
    do_merge: bool,
}

impl MergeWithStoneGoal {
    fn new() -> MergeWithStoneGoal {
        MergeWithStoneGoal { stroll: RandomStrollGoal::with(1.0, 10, true), selected: None, do_merge: false }
    }

    fn target_pos(sim: &Sim, me: usize, d: Dir) -> Pos {
        let p = sim.entities[me].pos;
        crate::path::containing(p[0], p[1] + 0.5, p[2]).offset(d)
    }
}

impl Goal for MergeWithStoneGoal {
    goal_basics!("SilverfishMergeWithStoneGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_target(me).is_some() || !sim.mob_nav_done(me) {
            return false;
        }
        // RANDOM: `random.nextInt(reducedTickDelay(10)) == 0`, only with mob griefing on.
        if sim.rule_on("mob_griefing", true) && sim.entities[me].random.next_int(reduced_tick_delay(10)) == 0 {
            // RANDOM: `Direction.getRandom(random)`: `random.nextInt(6)` over `Direction.values()`.
            let d = Dir::ALL[sim.entities[me].random.next_int(6) as usize];
            self.selected = Some(d);
            let p = MergeWithStoneGoal::target_pos(sim, me, d);
            if sim.is_infestable_host(sim.get(p)) {
                self.do_merge = true;
                return true;
            }
        }
        self.do_merge = false;
        self.stroll.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !self.do_merge && self.stroll.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if !self.do_merge {
            self.stroll.start(sim, me);
            return;
        }
        let Some(d) = self.selected else { return };
        let p = MergeWithStoneGoal::target_pos(sim, me, d);
        let s = sim.get(p);
        if sim.is_infestable_host(s)
            && let Some(ns) = sim.infested_state_by_host(s)
        {
            sim.set_block(p, ns, 3);
            // `spawnAnim` only shows particles on clients; `discard`.
            sim.remove_entity(me);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.stroll.stop(sim, me);
    }
}
