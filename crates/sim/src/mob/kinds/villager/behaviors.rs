//! The behaviors only villagers use (`net.minecraft.world.entity.ai.behavior`):
//! `VillagerPanicTrigger`, `ReactToBell`, `SetRaidStatus`, `ResetRaidStatus`,
//! `PoiCompetitorScan`, `LookAndFollowTradingPlayerSink`, `GoToPotentialJobSite`,
//! `YieldJobSite`, `AssignProfessionFromJobSite`, `ResetProfession`,
//! `SetWalkTargetFromBlockMemory`, `WorkAtPoi`, `WorkAtComposter`, `HarvestFarmland`,
//! `UseBonemeal`, `ShowTradesToPlayer`, `GiveGiftToHero`, `TradeWithVillager`,
//! `VillagerMakeLove`, `VillagerCalmDown`, `RingBell`, `SocializeAtBell`, `JumpOnBed`,
//! `PlayTagWithOtherKids`, `CelebrateVillagersSurvivedRaid`, and the raid gates of
//! `VillagerGoalPackages`.
//!

use super::Profession;
use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behaviors::poi::{bottom_center, closer_to_center, walk_to_block};
use crate::mob::brain::{
    Activity, Behavior, BehaviorControl, Memory, MemoryStatus, MemoryValue, OneShot, PositionTracker, Status, Task, Trigger,
    WalkTarget,
};
use crate::path::containing;
use crate::poi::PoiType;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;

fn entities(sim: &Sim, me: usize, m: Memory) -> Vec<usize> {
    sim.brain(me).get_entities(m).map(|l| l.iter().filter_map(|&u| sim.index_of(u)).collect()).unwrap_or_default()
}

fn is_villager(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && sim.living(j).id == "minecraft:villager"
}

impl Sim {
    /// `BehaviorUtils.setWalkAndLookTargetMemories(entity, BlockPos, speed, closeEnough)`.
    pub fn brain_set_walk_and_look_target_block(&mut self, i: usize, pos: Pos, speed: f32, close_enough: i32) {
        let b = self.brain_mut(i);
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(pos)));
        b.set(Memory::WalkTarget, walk_to_block(pos, speed, close_enough));
    }

    /// `BehaviorUtils.targetIsValid(brain, memory, type)`: the remembered entity is of the type,
    /// alive and visible.
    pub fn brain_target_is_valid(&mut self, me: usize, m: Memory, type_id: &str) -> bool {
        let Some(j) = self.brain(me).get_entity(m).and_then(|u| self.index_of(u)) else { return false };
        self.is_living(j) && self.living(j).id == type_id && self.is_alive(j) && self.brain_entity_is_visible(me, j)
    }
}

/// `VillagerPanicTrigger`: hurt or with a hostile about, drops what it was doing and panics,
/// calling for a golem every 100 ticks.
#[derive(Clone, Debug)]
pub struct VillagerPanicTrigger;

/// `new VillagerPanicTrigger()`.
pub fn villager_panic_trigger() -> Box<dyn BehaviorControl> {
    Behavior::with_default_duration(VillagerPanicTrigger, Vec::new()).boxed()
}

fn hurt_or_hostile(sim: &Sim, me: usize) -> bool {
    let b = sim.brain(me);
    b.has_memory(Memory::HurtBy) || b.has_memory(Memory::NearestHostile)
}

impl Task for VillagerPanicTrigger {
    fn name(&self) -> &'static str {
        "VillagerPanicTrigger"
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        hurt_or_hostile(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if hurt_or_hostile(sim, me) {
            let b = sim.brain_mut(me);
            if !b.is_active(Activity::Panic) {
                for m in [Memory::Path, Memory::WalkTarget, Memory::LookTarget, Memory::BreedTarget, Memory::InteractionTarget]
                {
                    b.erase(m);
                }
            }
            b.set_active_activity_if_possible(Activity::Panic);
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if time % 100 == 0 {
            sim.villager_spawn_golem_if_needed(me, time, 3);
        }
    }
}

/// `ReactToBell`: on hearing the bell with no raid about, hides.
#[derive(Clone, Debug)]
pub struct ReactToBell;

impl Trigger for ReactToBell {
    fn name(&self) -> &'static str {
        "ReactToBell"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::HeardBellTime]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).has_memory(Memory::HeardBellTime) {
            return false;
        }
        if !sim.is_raided(sim.entities[me].block_pos()) {
            sim.brain_mut(me).set_active_activity_if_possible(Activity::Hide);
        }
        true
    }
}

/// `SetRaidStatus`: one tick in 20 looks for a raid, and gets ready for its next wave or takes
/// part in the one there is.
#[derive(Clone, Debug)]
pub struct SetRaidStatus;

impl Trigger for SetRaidStatus {
    fn name(&self) -> &'static str {
        "SetRaidStatus"
    }

    fn memories(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        // RANDOM: `level.getRandom().nextInt(20) != 0`.
        if sim.random.next_int(20) != 0 {
            return false;
        }
        if let Some(raid) = sim.raid_at(sim.entities[me].block_pos()) {
            let fighting = raid.has_first_wave_spawned() && !raid.is_between_waves();
            let a = if fighting { Activity::Raid } else { Activity::PreRaid };
            let b = sim.brain_mut(me);
            b.set_default_activity(a);
            b.set_active_activity_if_possible(a);
        }
        true
    }
}

/// `ResetRaidStatus`: one tick in 20, with no raid or a lost one, goes back to idling on its schedule.
#[derive(Clone, Debug)]
pub struct ResetRaidStatus;

impl Trigger for ResetRaidStatus {
    fn name(&self) -> &'static str {
        "ResetRaidStatus"
    }

    fn memories(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        // RANDOM: `level.getRandom().nextInt(20) != 0`.
        if sim.random.next_int(20) != 0 {
            return false;
        }
        if sim.raid_at(sim.entities[me].block_pos()).is_none_or(|r| r.is_stopped() || r.is_loss()) {
            sim.brain_mut(me).set_default_activity(Activity::Idle);
            sim.brain_update_activity_from_schedule(me);
        }
        true
    }
}

/// `BehaviorBuilder.sequence(triggerIf(raid...), then)`: a behavior of the raid package, run only
/// while the raid about is won (`raidExistsAndNotVictory`, whatever its name says) or still going
/// on (`raidExistsAndActive`).
#[derive(Clone, Debug)]
pub struct RaidGate {
    pub won: bool,
    pub then: Box<dyn BehaviorControl>,
}

impl Trigger for RaidGate {
    fn name(&self) -> &'static str {
        if self.won { "raidExistsAndNotVictory" } else { "raidExistsAndActive" }
    }

    fn memories(&self) -> Vec<Memory> {
        self.then.required_memories()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let raid = sim.raid_at(sim.entities[me].block_pos());
        if !raid.is_some_and(|r| if self.won { r.is_victory() } else { r.active && !r.is_over() }) {
            return false;
        }
        let fired = self.then.try_start(sim, me, time);
        if self.then.status() == Status::Running {
            self.then.do_stop(sim, me, time);
        }
        fired
    }
}

/// `DyeColor.getFireworkColor` of each dye, by its id.
const FIREWORK_COLORS: [i32; 16] = [
    15790320, 15435844, 12801229, 6719955, 14602026, 4312372, 14188952, 4408131, 11250603, 2651799, 8073150, 2437522,
    5320730, 3887386, 11743532, 1973019,
];

/// `CelebrateVillagersSurvivedRaid`: under the open sky after a won raid, cheers and lets off
/// fireworks until the raid is over for good.
#[derive(Clone, Debug, Default)]
pub struct CelebrateVillagersSurvivedRaid {
    /// `currentRaid`, by the simulator's key.
    raid: Option<usize>,
}

impl Task for CelebrateVillagersSurvivedRaid {
    fn name(&self) -> &'static str {
        "CelebrateVillagersSurvivedRaid"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let at = sim.entities[me].block_pos();
        self.raid = sim.raid_key_at(at);
        self.raid.is_some_and(|k| sim.raid(k).is_victory()) && sim.has_no_blocks_above(me, at)
    }

    fn can_still_use(&mut self, sim: &mut Sim, _me: usize, _time: i64) -> bool {
        self.raid.is_some_and(|k| !sim.raid(k).is_stopped())
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        self.raid = None;
        sim.brain_update_activity_from_schedule(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        // RANDOM: `random.nextInt(100) == 0`, from the villager's generator, then the cheer's
        // pitch, which `makeSound` draws for a silent one too.
        if sim.entities[me].random.next_int(100) == 0 {
            sim.voice_pitch(me);
        }
        // RANDOM: `random.nextInt(200) == 0`, then for the rocket a color (`nextInt(16)`) and
        // its flight duration (`nextInt(3)`).
        if sim.entities[me].random.next_int(200) != 0 {
            return;
        }
        let at = sim.entities[me].block_pos();
        if !sim.has_no_blocks_above(me, at) {
            return;
        }
        let color = FIREWORK_COLORS[sim.entities[me].random.next_int(16) as usize];
        let flight = sim.entities[me].random.next_int(3);
        let mut rocket = sim.stack_of("minecraft:firework_rocket");
        rocket.components = Some(format!(
            "{{\"minecraft:fireworks\":{{flight_duration:{flight}b,explosions:[{{shape:\"burst\",colors:[I;{color}]}}]}}}}"
        ));
        let p = sim.entities[me].pos;
        let k = sim.new_firework(rocket, [p[0], sim.eye_y(me), p[2]]);
        if let crate::EntityKind::Firework { at_angle, .. } = &mut sim.entities[k].kind {
            *at_angle = false;
        }
        sim.set_projectile_owner(k, Some(me));
    }
}

/// `PoiCompetitorScan`: of the villagers about with the same job site (and the profession for
/// it), only the most experienced keeps it.
#[derive(Clone, Debug)]
pub struct PoiCompetitorScan;

impl Trigger for PoiCompetitorScan {
    fn name(&self) -> &'static str {
        "PoiCompetitorScan"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::JobSite, Memory::NearestLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        let Some(pos) = b.get_pos(Memory::JobSite) else { return false };
        if !b.has_memory(Memory::NearestLivingEntities) {
            return false;
        }
        if let Some(t) = sim.poi_type_at(pos) {
            let mut winner = me;
            for j in entities(sim, me, Memory::NearestLivingEntities) {
                if j == me || !is_villager(sim, j) || !sim.is_alive(j) {
                    continue;
                }
                let competes = sim.brain_of(j).and_then(|b| b.get_pos(Memory::JobSite)) == Some(pos)
                    && sim.villager_profession(j).held_job_site(t);
                if !competes {
                    continue;
                }
                // `selectWinner(first, second)`.
                let (w, loser) =
                    if sim.villager_xp(winner) > sim.villager_xp(j) { (winner, j) } else { (j, winner) };
                sim.brain_mut(loser).erase(Memory::JobSite);
                winner = w;
            }
        }
        true
    }
}

/// `LookAndFollowTradingPlayerSink`: follows the player trading with it, of whom there are
/// none in the simulator.
#[derive(Clone, Debug)]
pub struct LookAndFollowTradingPlayerSink {
    pub speed: f32,
}

impl Task for LookAndFollowTradingPlayerSink {
    fn name(&self) -> &'static str {
        "LookAndFollowTradingPlayerSink"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let kind = sim.mob_kind(me);
        let Some(p) = kind.trading_player(sim, me).and_then(|u| sim.index_of(u)) else { return false };
        sim.is_alive(me) && !sim.is_in_water(me) && sim.living(me).hurt_time <= 0 && sim.dist_sqr_between(me, p) <= 16.0
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        self.check_extra_start_conditions(sim, me)
    }

    fn times_out(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        self.follow(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        self.follow(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::LookTarget);
    }
}

impl LookAndFollowTradingPlayerSink {
    fn follow(&self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        let Some(u) = kind.trading_player(sim, me) else { return };
        let b = sim.brain_mut(me);
        b.set(
            Memory::WalkTarget,
            MemoryValue::Walk(WalkTarget { target: PositionTracker::entity(u, false), speed: self.speed, close_enough: 2 }),
        );
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(u, true)));
    }
}

/// `new LookAndFollowTradingPlayerSink(speedModifier)`: never times out.
pub fn look_and_follow_trading_player_sink(speed: f32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::WalkTarget, MemoryStatus::Registered), (Memory::LookTarget, MemoryStatus::Registered)];
    Behavior::new(LookAndFollowTradingPlayerSink { speed }, entry, i32::MAX, i32::MAX).boxed()
}

/// `GoToPotentialJobSite`: while idling, working or playing, walks to the job site it has
/// claimed; on stopping, gives it up.
#[derive(Clone, Debug)]
pub struct GoToPotentialJobSite {
    pub speed: f32,
}

/// `new GoToPotentialJobSite(speedModifier)`: up to 1200 ticks.
pub fn go_to_potential_job_site(speed: f32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::PotentialJobSite, MemoryStatus::ValuePresent)];
    Behavior::new(GoToPotentialJobSite { speed }, entry, 1200, 1200).boxed()
}

impl Task for GoToPotentialJobSite {
    fn name(&self) -> &'static str {
        "GoToPotentialJobSite"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.brain(me)
            .active_non_core_activity()
            .is_none_or(|a| matches!(a, Activity::Idle | Activity::Work | Activity::Play))
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).has_memory(Memory::PotentialJobSite)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(p) = sim.brain(me).get_pos(Memory::PotentialJobSite) {
            sim.brain_set_walk_and_look_target_block(me, p, self.speed, 1);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(p) = sim.brain(me).get_pos(Memory::PotentialJobSite)
            && sim.poi_exists(p, |_| true)
        {
            sim.poi_release(p);
        }
        sim.brain_mut(me).erase(Memory::PotentialJobSite);
    }
}

/// `YieldJobSite`: an unemployed adult hands the job site it is heading for to a villager about
/// of the matching profession that wants it and can reach it.
#[derive(Clone, Debug)]
pub struct YieldJobSite {
    pub speed: f32,
}

impl YieldJobSite {
    /// `nearbyWantsJobsite`.
    fn nearby_wants_jobsite(sim: &mut Sim, t: PoiType, j: usize, pos: Pos) -> bool {
        let Some(b) = sim.brain_of(j) else { return false };
        if b.has_memory(Memory::PotentialJobSite) {
            return false;
        }
        let job = b.get_pos(Memory::JobSite);
        if !sim.villager_profession(j).held_job_site(t) {
            return false;
        }
        match job {
            // `canReachPos`.
            None => sim
                .with_nav(j, |s, nav, pm, r| nav.create_path(s, pm, r, pos, t.valid_range()))
                .is_some_and(|p| p.can_reach()),
            Some(p) => p == pos,
        }
    }
}

impl Trigger for YieldJobSite {
    fn name(&self) -> &'static str {
        "YieldJobSite"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::PotentialJobSite, Memory::JobSite, Memory::NearestLivingEntities, Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::PotentialJobSite, MemoryStatus::ValuePresent),
            (Memory::JobSite, MemoryStatus::ValueAbsent),
            (Memory::NearestLivingEntities, MemoryStatus::ValuePresent),
            (Memory::WalkTarget, MemoryStatus::Registered),
            (Memory::LookTarget, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        if sim.living(me).is_baby() || sim.villager_profession(me) != Profession::None {
            return false;
        }
        let pos = sim.brain(me).get_pos(Memory::PotentialJobSite).expect("present");
        let Some(t) = sim.poi_type_at(pos) else { return true };
        let mut found = None;
        for j in entities(sim, me, Memory::NearestLivingEntities) {
            if j != me && is_villager(sim, j) && sim.is_alive(j) && YieldJobSite::nearby_wants_jobsite(sim, t, j, pos) {
                found = Some(j);
                break;
            }
        }
        if let Some(j) = found {
            let b = sim.brain_mut(me);
            b.erase(Memory::WalkTarget);
            b.erase(Memory::LookTarget);
            b.erase(Memory::PotentialJobSite);
            if !sim.brain(j).has_memory(Memory::JobSite) {
                sim.brain_set_walk_and_look_target_block(j, pos, self.speed, 1);
                sim.brain_mut(j).set(Memory::PotentialJobSite, MemoryValue::Pos(pos));
            }
        }
        true
    }
}

/// `AssignProfessionFromJobSite`: within 2 of the job site it was heading for, takes it, and if
/// unemployed takes the first profession (in registry order) that holds it, rebuilding its
/// brain.
#[derive(Clone, Debug)]
pub struct AssignProfessionFromJobSite;

impl Trigger for AssignProfessionFromJobSite {
    fn name(&self) -> &'static str {
        "AssignProfessionFromJobSite"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::PotentialJobSite, Memory::JobSite]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(pos) = sim.brain(me).get_pos(Memory::PotentialJobSite) else { return false };
        if !sim.brain(me).is_registered(Memory::JobSite) {
            return false;
        }
        if !closer_to_center(pos, sim.entities[me].pos, 2.0) {
            return false;
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::PotentialJobSite);
        b.set(Memory::JobSite, MemoryValue::Pos(pos));
        // Entity event 14, happy particles, which only clients show.
        if sim.villager_profession(me) != Profession::None {
            return true;
        }
        if let Some(t) = sim.poi_type_at(pos)
            && let Some(p) = Profession::ALL.into_iter().find(|p| p.held_job_site(t))
        {
            sim.villager_set_profession(me, p);
            sim.villager_refresh_brain(me);
        }
        true
    }
}

/// `ResetProfession`: with no job site, a villager that never traded loses its profession.
#[derive(Clone, Debug)]
pub struct ResetProfession;

impl Trigger for ResetProfession {
    fn name(&self) -> &'static str {
        "ResetProfession"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::JobSite]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::JobSite, MemoryStatus::ValueAbsent) {
            return false;
        }
        let d = sim.villager_data(me);
        let can_be_fired = d.profession != Profession::None && d.profession != Profession::Nitwit;
        if can_be_fired && sim.villager_xp(me) == 0 && d.level <= 1 {
            sim.villager_set_profession(me, Profession::None);
            sim.villager_refresh_brain(me);
            true
        } else {
            false
        }
    }
}

/// `SetWalkTargetFromBlockMemory`: walks toward a remembered point, by random steps toward it
/// when far; gives it up when it cannot reach it for too long or finds no step in 1000 tries.
#[derive(Clone, Debug)]
pub struct SetWalkTargetFromBlockMemory {
    pub memory: Memory,
    pub speed: f32,
    pub close_enough: i32,
    pub too_far: i32,
    pub too_long_unreachable: i64,
}

/// `SetWalkTargetFromBlockMemory.create(memoryType, speedModifier, closeEnoughDist,
/// tooFarDistance, tooLongUnreachableDuration)`.
pub fn set_walk_target_from_block_memory(
    memory: Memory,
    speed: f32,
    close_enough: i32,
    too_far: i32,
    too_long_unreachable: i64,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetWalkTargetFromBlockMemory { memory, speed, close_enough, too_far, too_long_unreachable })
}

impl Trigger for SetWalkTargetFromBlockMemory {
    fn name(&self) -> &'static str {
        "SetWalkTargetFromBlockMemory"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::CantReachWalkTargetSince, Memory::WalkTarget, self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let conds = [
            (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (self.memory, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let target = sim.brain(me).get_pos(self.memory).expect("present");
        let since = sim.brain(me).get_long(Memory::CantReachWalkTargetSince);
        let give_up = |sim: &mut Sim, memory: Memory| {
            sim.villager_release_poi(me, memory);
            let b = sim.brain_mut(me);
            b.erase(memory);
            b.set(Memory::CantReachWalkTargetSince, MemoryValue::Long(time));
        };
        if since.is_none_or(|s| sim.time as i64 - s <= self.too_long_unreachable) {
            let b = sim.entities[me].block_pos();
            if target.manhattan(b) > self.too_far {
                let mut towards: Option<[f64; 3]> = None;
                let mut tries = 0;
                while towards.is_none_or(|t| containing(t[0], t[1], t[2]).manhattan(sim.entities[me].block_pos()) > self.too_far)
                {
                    // RANDOM: `DefaultRandomPos.getPosTowards(body, 15, 7, atBottomCenterOf(target),
                    // PI / 2)`, from the mob's generator.
                    towards = sim.mob_default_random_pos_towards(
                        me,
                        15,
                        7,
                        bottom_center(target),
                        std::f32::consts::FRAC_PI_2 as f64,
                    );
                    tries += 1;
                    if tries == 1000 {
                        give_up(sim, self.memory);
                        return true;
                    }
                }
                let t = towards.expect("found");
                sim.brain_mut(me).set(
                    Memory::WalkTarget,
                    MemoryValue::Walk(WalkTarget::to_point(t, self.speed, self.close_enough)),
                );
            } else if target.manhattan(b) > self.close_enough {
                sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(target, self.speed, self.close_enough));
            }
        } else {
            give_up(sim, self.memory);
        }
        true
    }
}

/// `WorkAtPoi` and `WorkAtComposter`: at its job site, now and then (one try in two every 300
/// ticks), works: looks at it, plays the work sound, uses it (a farmer bakes bread and fills
/// the composter) and restocks if it should.
#[derive(Clone, Debug, Default)]
pub struct WorkAtPoi {
    pub composter: bool,
    last_check: i64,
}

/// `new WorkAtPoi()`, or `new WorkAtComposter()` for a farmer.
pub fn work_at_poi(composter: bool) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::JobSite, MemoryStatus::ValuePresent), (Memory::LookTarget, MemoryStatus::Registered)];
    Behavior::with_default_duration(WorkAtPoi { composter, last_check: 0 }, entry).boxed()
}

const COMPOSTABLE_ITEMS: [&str; 2] = ["minecraft:wheat_seeds", "minecraft:beetroot_seeds"];

impl Task for WorkAtPoi {
    fn name(&self) -> &'static str {
        if self.composter { "WorkAtComposter" } else { "WorkAtPoi" }
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let now = sim.time as i64;
        if now - self.last_check < 300 {
            return false;
        }
        // RANDOM: `level.getRandom().nextInt(2) != 0`.
        if sim.random.next_int(2) != 0 {
            return false;
        }
        self.last_check = now;
        sim.brain(me).get_pos(Memory::JobSite).is_some_and(|p| closer_to_center(p, sim.entities[me].pos, 1.73))
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).get_pos(Memory::JobSite).is_some_and(|p| closer_to_center(p, sim.entities[me].pos, 1.73))
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let b = sim.brain_mut(me);
        b.set(Memory::LastWorkedAtPoi, MemoryValue::Long(time));
        if let Some(p) = b.get_pos(Memory::JobSite) {
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
        }
        sim.villager_play_work_sound(me);
        if self.composter {
            Self::use_composter(sim, me);
        }
        if sim.villager_should_restock(me) {
            sim.villager_restock(me);
        }
    }
}

impl WorkAtPoi {
    /// `WorkAtComposter.useWorkstation`.
    fn use_composter(sim: &mut Sim, me: usize) {
        let Some(pos) = sim.brain(me).get_pos(Memory::JobSite) else { return };
        if !sim.id_is(sim.get(pos), "minecraft:composter") {
            return;
        }
        Self::make_bread(sim, me);
        Self::compost_items(sim, me, pos);
    }

    /// `makeBread`: up to three bread from the wheat it has, while it has 36 bread or fewer.
    fn make_bread(sim: &mut Sim, me: usize) {
        if sim.villager_count_item(me, "minecraft:bread") > 36 {
            return;
        }
        let wheat = sim.villager_count_item(me, "minecraft:wheat");
        let bread = 3.min(wheat / 3);
        if bread == 0 {
            return;
        }
        sim.villager_remove_item_type(me, "minecraft:wheat", bread * 3);
        let stack = sim.villager_stack("minecraft:bread", bread);
        if let Some(rest) = sim.villager_add_item(me, stack) {
            // `spawnAtLocation(level, stack, 0.5F)`.
            let p = sim.entities[me].pos;
            sim.spawn_item([p[0], p[1] + 0.5, p[2]], rest, 10);
        }
    }

    /// `compostItems`: empties a full composter, then puts in seeds beyond ten of each kind, up
    /// to twenty, from the last slot back, until it is ready.
    fn compost_items(sim: &mut Sim, me: usize, pos: Pos) {
        let level = |sim: &Sim| sim.p.data.get(sim.get(pos), "level").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        if level(sim) == 8 {
            // `ComposterBlock.extractProduce`.
            // RANDOM: `offsetRandomXZ(level.getRandom(), 0.7F)`: two floats.
            let x = (sim.random.next_float() - 0.5) * 0.7f32;
            let z = (sim.random.next_float() - 0.5) * 0.7f32;
            let at = [pos.x as f64 + 0.5 + x as f64, pos.y as f64 + 1.01, pos.z as f64 + 0.5 + z as f64];
            let meal = sim.villager_stack("minecraft:bone_meal", 1);
            sim.spawn_item(at, meal, 10);
            let s = sim.get(pos);
            let empty = sim.p.data.with(s, "level", "0");
            sim.set_block(pos, empty, crate::level::flag::ALL);
            let uid = sim.entities[me].uid;
            sim.game_event_at(GameEvent::BlockChange, pos, Context::of(Some(Source::Entity(uid)), Some(empty)));
        }
        let mut total = 20;
        let mut seen = [0; 2];
        for slot in (0..8).rev() {
            if total <= 0 {
                break;
            }
            let Some(st) = sim.villager_slot(me, slot).cloned() else { continue };
            let Some(k) = COMPOSTABLE_ITEMS.iter().position(|i| *i == st.item) else { continue };
            let count = st.count as i32;
            seen[k] += count;
            let to_use = (seen[k] - 10).min(total).min(count);
            if to_use > 0 {
                total -= to_use;
                for _ in 0..to_use {
                    // `ComposterBlock.insertItem`.
                    let compostable = sim.p.data.item(&st.item).is_some_and(|i| i.compost.is_some());
                    if level(sim) < 7 && compostable {
                        sim.composter_add_layer(pos, &st.item, Some(crate::vibration::Source::Entity(sim.entities[me].uid)));
                        sim.villager_shrink_slot(me, slot, 1);
                    }
                    if level(sim) == 7 {
                        // Level event 1500, the fill particles, only for clients.
                        return;
                    }
                }
            }
        }
    }
}

/// Whether the crop at `s` is fully grown (`CropBlock.isMaxAge`).
fn crop_is_max_age(sim: &Sim, s: rdk_core::data::StateId) -> Option<bool> {
    let info = sim.p.info(s);
    if !info.is_a("CropBlock") {
        return None;
    }
    let age = sim.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    let max = if info.is_a("TorchflowerCropBlock") { 2 } else { sim.max_age(s) };
    Some(age >= max)
}

/// `HarvestFarmland`: a farmer breaks ripe crops and sows empty farmland around it with seeds
/// from its inventory.
#[derive(Clone, Debug, Default)]
pub struct HarvestFarmland {
    above_farmland: Option<Pos>,
    next_ok_start_time: i64,
    time_worked: i32,
    valid: Vec<Pos>,
}

/// `new HarvestFarmland()`.
pub fn harvest_farmland() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::LookTarget, MemoryStatus::ValueAbsent),
        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
        (Memory::SecondaryJobSite, MemoryStatus::ValuePresent),
    ];
    Behavior::with_default_duration(HarvestFarmland::default(), entry).boxed()
}

impl HarvestFarmland {
    fn valid_pos(sim: &Sim, p: Pos) -> bool {
        let s = sim.get(p);
        crop_is_max_age(sim, s) == Some(true) || sim.is_air(s) && sim.p.info(sim.get(p.below())).is_a("FarmlandBlock")
    }

    fn pick(&self, sim: &mut Sim) -> Option<Pos> {
        if self.valid.is_empty() {
            return None;
        }
        // RANDOM: `level.getRandom().nextInt(this.validFarmlandAroundVillager.size())`.
        Some(self.valid[sim.random.next_int(self.valid.len() as i32) as usize])
    }

    fn walk_and_look(sim: &mut Sim, me: usize, p: Pos) {
        let b = sim.brain_mut(me);
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
        b.set(Memory::WalkTarget, walk_to_block(p, 0.5, 1));
    }
}

impl Task for HarvestFarmland {
    fn name(&self) -> &'static str {
        "HarvestFarmland"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.rule_on("mob_griefing", true) || sim.villager_profession(me) != Profession::Farmer {
            return false;
        }
        self.valid.clear();
        let at = sim.entities[me].pos;
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    let p = containing(at[0] + x as f64, at[1] + y as f64, at[2] + z as f64);
                    if HarvestFarmland::valid_pos(sim, p) {
                        self.valid.push(p);
                    }
                }
            }
        }
        self.above_farmland = self.pick(sim);
        self.above_farmland.is_some()
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        self.time_worked < 200
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if time > self.next_ok_start_time
            && let Some(p) = self.above_farmland
        {
            HarvestFarmland::walk_and_look(sim, me, p);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let b = sim.brain_mut(me);
        b.erase(Memory::LookTarget);
        b.erase(Memory::WalkTarget);
        self.time_worked = 0;
        self.next_ok_start_time = time + 40;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if self.above_farmland.is_some_and(|p| !closer_to_center(p, sim.entities[me].pos, 1.0)) {
            return;
        }
        if let Some(p) = self.above_farmland
            && time > self.next_ok_start_time
        {
            let s = sim.get(p);
            let farmland_below = sim.p.info(sim.get(p.below())).is_a("FarmlandBlock");
            let uid = sim.entities[me].uid;
            if crop_is_max_age(sim, s) == Some(true) {
                // `level.destroyBlock(pos, true, body)`.
                sim.destroy_block_by(p, true, Some(Source::Entity(uid)), 512);
            }
            if sim.is_air(s) && farmland_below && sim.villager_has_farm_seeds(me) {
                for slot in 0..8 {
                    let Some(st) = sim.villager_slot(me, slot).cloned() else { continue };
                    if !crate::mob::goals::item_in_tag(sim, &st, "minecraft:villager_plantable_seeds") {
                        continue;
                    }
                    let Some(block) = sim.p.data.item(&st.item).and_then(|i| i.block.clone()) else { continue };
                    let Some(b) = sim.p.data.block_index(&block) else { continue };
                    let place = sim.p.default_of(b);
                    sim.set_block(p, place, crate::level::flag::ALL);
                    sim.game_event_at(GameEvent::BlockPlace, p, Context::of(Some(Source::Entity(uid)), Some(place)));
                    // The planting sound has a fixed pitch.
                    sim.villager_shrink_slot(me, slot, 1);
                    break;
                }
            }
            if crop_is_max_age(sim, s) == Some(false) {
                self.valid.retain(|q| *q != p);
                self.above_farmland = self.pick(sim);
                if let Some(n) = self.above_farmland {
                    self.next_ok_start_time = time + 20;
                    let b = sim.brain_mut(me);
                    b.set(Memory::WalkTarget, walk_to_block(n, 0.5, 1));
                    b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(n)));
                }
            }
        }
        self.time_worked += 1;
    }
}

/// `UseBonemeal`: a villager with bone meal grows the unripe crops around it.
#[derive(Clone, Debug, Default)]
pub struct UseBonemeal {
    next_work_cycle_time: i64,
    last_bonemealing_session: i64,
    time_worked: i32,
    crop_pos: Option<Pos>,
}

/// `new UseBonemeal()`.
pub fn use_bonemeal() -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::LookTarget, MemoryStatus::ValueAbsent), (Memory::WalkTarget, MemoryStatus::ValueAbsent)];
    Behavior::with_default_duration(UseBonemeal::default(), entry).boxed()
}

impl UseBonemeal {
    /// `pickNextTarget`: one of the unripe crops around, each as likely (reservoir sampling).
    fn pick_next_target(sim: &mut Sim, me: usize) -> Option<Pos> {
        let b = sim.entities[me].block_pos();
        let mut result = None;
        let mut count = 0;
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    let p = Pos::new(b.x + x, b.y + y, b.z + z);
                    if crop_is_max_age(sim, sim.get(p)) == Some(false) {
                        count += 1;
                        // RANDOM: `random.nextInt(++count) == 0` on `level.getRandom()`.
                        if sim.random.next_int(count) == 0 {
                            result = Some(p);
                        }
                    }
                }
            }
        }
        result
    }

    fn set_current_crop_as_target(&self, sim: &mut Sim, me: usize) {
        if let Some(p) = self.crop_pos {
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
            b.set(Memory::WalkTarget, walk_to_block(p, 0.5, 1));
        }
    }
}

impl Task for UseBonemeal {
    fn name(&self) -> &'static str {
        "UseBonemeal"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let tick_count = sim.entities[me].ticks as i64;
        if tick_count % 10 == 0 && (self.last_bonemealing_session == 0 || self.last_bonemealing_session + 160 <= tick_count)
        {
            if sim.villager_count_item(me, "minecraft:bone_meal") <= 0 {
                return false;
            }
            self.crop_pos = UseBonemeal::pick_next_target(sim, me);
            self.crop_pos.is_some()
        } else {
            false
        }
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        self.time_worked < 80 && self.crop_pos.is_some()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.set_current_crop_as_target(sim, me);
        let meal = sim.villager_stack("minecraft:bone_meal", 1);
        sim.living_mut(me).equipment[Slot::MainHand as usize] = Some(meal);
        self.next_work_cycle_time = time;
        self.time_worked = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.living_mut(me).equipment[Slot::MainHand as usize] = None;
        self.last_bonemealing_session = sim.entities[me].ticks as i64;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(target) = self.crop_pos else { return };
        if time >= self.next_work_cycle_time && closer_to_center(target, sim.entities[me].pos, 1.0) {
            let slot = (0..8).find(|&k| sim.villager_slot(me, k).is_some_and(|s| s.item == "minecraft:bone_meal"));
            if let Some(slot) = slot
                && sim.grow_crop(target)
            {
                // `BoneMealItem.growCrop` uses one up.
                sim.villager_shrink_slot(me, slot, 1);
                // Level event 1505, the particles, only for clients.
                self.crop_pos = UseBonemeal::pick_next_target(sim, me);
                self.set_current_crop_as_target(sim, me);
                self.next_work_cycle_time = time + 40;
            }
            self.time_worked += 1;
        }
    }
}

/// `ShowTradesToPlayer`: holds up, in turn, the results of its offers that the player looking
/// at it could pay for with what they hold.
#[derive(Clone, Debug, Default)]
pub struct ShowTradesToPlayer {
    player_item: Option<Option<String>>,
    display: Vec<crate::world::Stack>,
    cycle_counter: i32,
    display_index: usize,
    look_time: i32,
}

/// `new ShowTradesToPlayer(minDuration, maxDuration)`.
pub fn show_trades_to_player(min: i32, max: i32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::InteractionTarget, MemoryStatus::ValuePresent)];
    Behavior::new(ShowTradesToPlayer::default(), entry, min, max).boxed()
}

impl ShowTradesToPlayer {
    fn target(sim: &Sim, me: usize) -> Option<usize> {
        sim.brain(me).get_entity(Memory::InteractionTarget).and_then(|u| sim.index_of(u))
    }

    fn look_at_target(sim: &mut Sim, me: usize) -> Option<usize> {
        let t = Self::target(sim, me)?;
        let uid = sim.entities[t].uid;
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        Some(t)
    }

    fn hold(sim: &mut Sim, me: usize, item: Option<&crate::world::Stack>, chance: f32) {
        sim.living_mut(me).equipment[Slot::MainHand as usize] = item.cloned();
        sim.mob_mut(me).drop_chances[Slot::MainHand as usize] = chance;
    }
}

impl Task for ShowTradesToPlayer {
    fn name(&self) -> &'static str {
        "ShowTradesToPlayer"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = Self::target(sim, me) else { return false };
        sim.is_player(t)
            && sim.is_alive(me)
            && sim.is_alive(t)
            && !sim.living(me).is_baby()
            && sim.dist_sqr_between(me, t) <= 17.0
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        self.check_extra_start_conditions(sim, me)
            && self.look_time > 0
            && sim.brain(me).has_memory(Memory::InteractionTarget)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        Self::look_at_target(sim, me);
        self.cycle_counter = 0;
        self.display_index = 0;
        self.look_time = 40;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = Self::look_at_target(sim, me) else { return };
        // `findItemsToDisplay`.
        let held = sim.living(t).item(Slot::MainHand).map(|s| s.item.clone());
        let changed = self.player_item.as_ref() != Some(&held);
        if changed {
            self.player_item = Some(held.clone());
            self.display.clear();
        }
        if changed && let Some(h) = &held {
            for o in sim.villager_offers(me) {
                // `ItemStack.isSameItem` with either cost.
                let pays = o.cost_a.item == *h || o.cost_b.as_ref().is_some_and(|b| b.item == *h);
                if !o.is_out_of_stock() && pays {
                    self.display.push(o.result.clone());
                }
            }
            if !self.display.is_empty() {
                self.look_time = 900;
                let first = self.display[0].clone();
                Self::hold(sim, me, Some(&first), 0.0);
            }
        }
        if !self.display.is_empty() {
            // `displayCyclingItems`.
            if self.display.len() >= 2 {
                self.cycle_counter += 1;
                if self.cycle_counter >= 40 {
                    self.display_index += 1;
                    self.cycle_counter = 0;
                    if self.display_index > self.display.len() - 1 {
                        self.display_index = 0;
                    }
                    let item = self.display[self.display_index].clone();
                    Self::hold(sim, me, Some(&item), 0.0);
                }
            }
        } else {
            Self::hold(sim, me, None, 0.085);
            self.look_time = self.look_time.min(40);
        }
        self.look_time -= 1;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::InteractionTarget);
        Self::hold(sim, me, None, 0.085);
        self.player_item = None;
    }
}

/// `GiveGiftToHero`: throws a gift from its profession's loot table to a visible Hero of the
/// Village, then waits 600 to 6600 ticks.
#[derive(Clone, Debug)]
pub struct GiveGiftToHero {
    time_until_next_gift: i32,
    gift_given: bool,
    time_since_start: i64,
}

/// `new GiveGiftToHero(timeout)`.
pub fn give_gift_to_hero(timeout: i32) -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::WalkTarget, MemoryStatus::Registered),
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::InteractionTarget, MemoryStatus::Registered),
        (Memory::NearestVisiblePlayer, MemoryStatus::ValuePresent),
    ];
    let t = GiveGiftToHero { time_until_next_gift: 600, gift_given: false, time_since_start: 0 };
    Behavior::new(t, entry, timeout, timeout).boxed()
}

impl GiveGiftToHero {
    fn hero(sim: &Sim, me: usize) -> Option<usize> {
        let p = sim.brain(me).get_entity(Memory::NearestVisiblePlayer).and_then(|u| sim.index_of(u))?;
        sim.living(p).has_effect("minecraft:hero_of_the_village").then_some(p)
    }

    /// `getLootTableToThrow`.
    fn loot_table(sim: &Sim, me: usize) -> String {
        if sim.living(me).is_baby() {
            return "minecraft:gameplay/hero_of_the_village/baby_gift".into();
        }
        match sim.villager_profession(me) {
            Profession::None | Profession::Nitwit => "minecraft:gameplay/hero_of_the_village/unemployed_gift".into(),
            p => format!("minecraft:gameplay/hero_of_the_village/{}_gift", p.name()),
        }
    }
}

impl Task for GiveGiftToHero {
    fn name(&self) -> &'static str {
        "GiveGiftToHero"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        if GiveGiftToHero::hero(sim, me).is_none() {
            return false;
        }
        if self.time_until_next_gift > 0 {
            self.time_until_next_gift -= 1;
            return false;
        }
        true
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        GiveGiftToHero::hero(sim, me).is_some() && !self.gift_given
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.gift_given = false;
        self.time_since_start = time;
        let Some(p) = GiveGiftToHero::hero(sim, me) else { return };
        let uid = sim.entities[p].uid;
        sim.brain_mut(me).set(Memory::InteractionTarget, MemoryValue::Entity(uid));
        sim.brain_look_at_entity(me, p);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(p) = GiveGiftToHero::hero(sim, me) else { return };
        sim.brain_look_at_entity(me, p);
        let near = {
            let (a, b) = (sim.entities[me].block_pos(), sim.entities[p].block_pos());
            let d = [(a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 25.0
        };
        if near {
            if time - self.time_since_start > 20 {
                // `dropFromGiftLootTable`: each stack thrown at the hero.
                let table = GiveGiftToHero::loot_table(sim, me);
                let at = sim.entities[me].pos;
                let params = crate::loot::LootParams {
                    entity: true,
                    this: Some(me),
                    at: Some(at),
                    ..crate::loot::LootParams::block(sim.entities[me].block_pos(), sim.air())
                };
                let params = crate::loot::LootParams { state: None, ..params };
                let target = sim.entities[p].pos;
                for st in sim.loot_table(&table, &params) {
                    sim.villager_throw_item(me, st, target);
                }
                self.gift_given = true;
            }
        } else {
            sim.brain_set_walk_and_look_target(me, p, 0.5, 5);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        // RANDOM: `600 + level.getRandom().nextInt(6001)`.
        self.time_until_next_gift = 600 + sim.random.next_int(6001);
        let b = sim.brain_mut(me);
        b.erase(Memory::InteractionTarget);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::LookTarget);
    }
}

/// `TradeWithVillager`: near the villager it is interacting with, gossips and throws it half a
/// stack of spare food, wheat (a farmer) or what the other's profession asks for.
#[derive(Clone, Debug, Default)]
pub struct TradeWithVillager {
    trades: Vec<&'static str>,
}

/// `new TradeWithVillager()`.
pub fn trade_with_villager() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::InteractionTarget, MemoryStatus::ValuePresent),
        (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
    ];
    Behavior::with_default_duration(TradeWithVillager::default(), entry).boxed()
}

impl Task for TradeWithVillager {
    fn name(&self) -> &'static str {
        "TradeWithVillager"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.brain_target_is_valid(me, Memory::InteractionTarget, "minecraft:villager")
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        self.check_extra_start_conditions(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain(me).get_entity(Memory::InteractionTarget).and_then(|u| sim.index_of(u)) else { return };
        sim.brain_lock_gaze_and_walk_to_each_other(me, t, 0.5, 2);
        // `figureOutWhatIAmWillingToTrade`: a `HashSet<Item>`, whose order matters only to
        // `contains`.
        let mine = sim.villager_profession(me).requested_items();
        self.trades =
            sim.villager_profession(t).requested_items().iter().copied().filter(|i| !mine.contains(i)).collect();
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(t) = sim.brain(me).get_entity(Memory::InteractionTarget).and_then(|u| sim.index_of(u)) else { return };
        if sim.dist_sqr_between(me, t) > 5.0 {
            return;
        }
        sim.brain_lock_gaze_and_walk_to_each_other(me, t, 0.5, 2);
        sim.villager_gossip(me, t, time);
        let farmer = sim.villager_profession(me) == Profession::Farmer;
        if sim.villager_has_excess_food(me) && (farmer || sim.villager_wants_more_food(t)) {
            sim.villager_throw_half_stack(me, |id| super::villager_food(id).is_some(), t);
        }
        if farmer && sim.villager_count_item(me, "minecraft:wheat") > 64 / 2 {
            sim.villager_throw_half_stack(me, |id| id == "minecraft:wheat", t);
        }
        let trades = self.trades.clone();
        if !trades.is_empty() && (0..8).any(|k| sim.villager_slot(me, k).is_some_and(|s| trades.contains(&s.item.as_str())))
        {
            sim.villager_throw_half_stack(me, |id| trades.contains(&id), t);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::InteractionTarget);
    }
}

/// `VillagerMakeLove`: two villagers that can breed walk together for 275 to 324 ticks, then
/// have a child if a free bed is reachable, which becomes its home.
#[derive(Clone, Debug, Default)]
pub struct VillagerMakeLove {
    birth_timestamp: i64,
}

/// `new VillagerMakeLove()`: up to 350 ticks.
pub fn villager_make_love() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::BreedTarget, MemoryStatus::ValuePresent),
        (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
    ];
    Behavior::new(VillagerMakeLove::default(), entry, 350, 350).boxed()
}

impl VillagerMakeLove {
    fn partner(sim: &Sim, me: usize) -> Option<usize> {
        sim.brain(me).get_entity(Memory::BreedTarget).and_then(|u| sim.index_of(u))
    }

    /// `isBreedingPossible`.
    fn possible(sim: &mut Sim, me: usize) -> bool {
        let Some(t) = Self::partner(sim, me) else { return false };
        if !is_villager(sim, t) {
            return false;
        }
        sim.brain_target_is_valid(me, Memory::BreedTarget, "minecraft:villager")
            && sim.villager_can_breed(me)
            && sim.villager_can_breed(t)
    }

    /// `tryToGiveBirth`.
    fn try_to_give_birth(sim: &mut Sim, me: usize, t: usize) {
        // `takeVacantBed`: the first home in range the villager can path to.
        let center = sim.entities[me].block_pos();
        let bed = sim.poi_take(
            |p| p == PoiType::Home,
            |s, kind, pos| {
                s.with_nav(me, |s2, nav, pm, r| nav.create_path(s2, pm, r, pos, kind.valid_range()))
                    .is_some_and(|p| p.can_reach())
            },
            center,
            48,
        );
        let Some(bed) = bed else {
            // Entity event 13, angry particles, for both: only clients show them.
            return;
        };
        match sim.villager_breed(me, t) {
            Some(child) => sim.brain_mut(child).set(Memory::Home, MemoryValue::Pos(bed)),
            None => {
                sim.poi_release(bed);
            }
        }
    }
}

impl Task for VillagerMakeLove {
    fn name(&self) -> &'static str {
        "VillagerMakeLove"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        Self::possible(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        time <= self.birth_timestamp && Self::possible(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(t) = Self::partner(sim, me) else { return };
        sim.brain_lock_gaze_and_walk_to_each_other(me, t, 0.5, 2);
        // Entity event 18 for both, which only clients show.
        // RANDOM: `275 + body.getRandom().nextInt(50)`.
        let d = 275 + sim.entities[me].random.next_int(50);
        self.birth_timestamp = time + d as i64;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(t) = Self::partner(sim, me) else { return };
        if sim.dist_sqr_between(me, t) > 5.0 {
            return;
        }
        sim.brain_lock_gaze_and_walk_to_each_other(me, t, 0.5, 2);
        if time >= self.birth_timestamp {
            sim.villager_eat_and_digest_food(me);
            sim.villager_eat_and_digest_food(t);
            Self::try_to_give_birth(sim, me, t);
        } else {
            // RANDOM: `body.getRandom().nextInt(35) == 0`: hearts (entity event 12) for clients.
            sim.entities[me].random.next_int(35);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::BreedTarget);
    }
}

/// `VillagerCalmDown`: no longer hurt, with no hostile about and its attacker 6 or more blocks
/// off, forgets the hurt and goes back to its schedule.
#[derive(Clone, Debug)]
pub struct VillagerCalmDown;

impl Trigger for VillagerCalmDown {
    fn name(&self) -> &'static str {
        "VillagerCalmDown"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::HurtBy, Memory::HurtByEntity, Memory::NearestHostile]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        if ![Memory::HurtBy, Memory::HurtByEntity, Memory::NearestHostile].iter().all(|&m| b.is_registered(m)) {
            return false;
        }
        let attacker_near = b
            .get_entity(Memory::HurtByEntity)
            .and_then(|u| sim.index_of(u))
            .is_some_and(|j| sim.dist_sqr_between(j, me) <= 36.0);
        let scared = b.has_memory(Memory::HurtBy) || b.has_memory(Memory::NearestHostile) || attacker_near;
        if !scared {
            let b = sim.brain_mut(me);
            b.erase(Memory::HurtBy);
            b.erase(Memory::HurtByEntity);
            sim.brain_update_activity_from_schedule(me);
        }
        true
    }
}

/// `RingBell`: before a raid, one tick in 20 rings the meeting point's bell from within 3.
#[derive(Clone, Debug)]
pub struct RingBell;

impl Trigger for RingBell {
    fn name(&self) -> &'static str {
        "RingBell"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::MeetingPoint]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(pos) = sim.brain(me).get_pos(Memory::MeetingPoint) else { return false };
        // RANDOM: `level.getRandom().nextFloat() <= 0.95F`.
        if sim.random.next_float() <= 0.95 {
            return false;
        }
        let b = sim.entities[me].block_pos();
        let d = [(pos.x - b.x) as f64, (pos.y - b.y) as f64, (pos.z - b.z) as f64];
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 9.0 && sim.id_is(sim.get(pos), "minecraft:bell") {
            let by = Source::Entity(sim.entities[me].uid);
            sim.ring_bell(pos, None, Some(by));
        }
        true
    }
}

/// `SocializeAtBell`: at the meeting point, very rarely walks up to a villager within 32
/// squared.
#[derive(Clone, Debug)]
pub struct SocializeAtBell;

impl Trigger for SocializeAtBell {
    fn name(&self) -> &'static str {
        "SocializeAtBell"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![
            Memory::WalkTarget,
            Memory::LookTarget,
            Memory::MeetingPoint,
            Memory::NearestVisibleLivingEntities,
            Memory::InteractionTarget,
        ]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        let ok = b.is_registered(Memory::WalkTarget)
            && b.is_registered(Memory::LookTarget)
            && b.has_memory(Memory::NearestVisibleLivingEntities)
            && b.check(Memory::InteractionTarget, MemoryStatus::ValueAbsent);
        let Some(meeting) = b.get_pos(Memory::MeetingPoint) else { return false };
        if !ok {
            return false;
        }
        // RANDOM: `level.getRandom().nextInt(100) == 0`.
        if sim.random.next_int(100) != 0 {
            return false;
        }
        if !closer_to_center(meeting, sim.entities[me].pos, 4.0) {
            return false;
        }
        let visible = sim.visible_entities(me).unwrap_or_default();
        let villagers: Vec<usize> = visible.iter().filter_map(|&u| sim.index_of(u)).filter(|&j| is_villager(sim, j)).collect();
        if villagers.is_empty() {
            return false;
        }
        // `findClosest`: the visible list is nearest first.
        if let Some(&j) = villagers.iter().find(|&&j| sim.dist_sqr_between(j, me) <= 32.0) {
            let uid = sim.entities[j].uid;
            let b = sim.brain_mut(me);
            b.set(Memory::InteractionTarget, MemoryValue::Entity(uid));
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
            b.set(
                Memory::WalkTarget,
                MemoryValue::Walk(WalkTarget { target: PositionTracker::entity(uid, false), speed: 0.3, close_enough: 1 }),
            );
        }
        true
    }
}

/// `JumpOnBed`: a child walks to the nearest bed and jumps on it three to six times.
#[derive(Clone, Debug)]
pub struct JumpOnBed {
    pub speed: f32,
    target_bed: Option<Pos>,
    remaining_time_to_reach_bed: i32,
    remaining_jumps: i32,
    remaining_cooldown: i32,
}

/// `new JumpOnBed(speedModifier)`.
pub fn jump_on_bed(speed: f32) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::NearestBed, MemoryStatus::ValuePresent), (Memory::WalkTarget, MemoryStatus::ValueAbsent)];
    let t = JumpOnBed { speed, target_bed: None, remaining_time_to_reach_bed: 0, remaining_jumps: 0, remaining_cooldown: 0 };
    Behavior::with_default_duration(t, entry).boxed()
}

impl JumpOnBed {
    fn jumpable(sim: &Sim, p: Pos) -> bool {
        sim.p.info(sim.get(p)).has_tag("minecraft:villager_babies_can_jump_on_bed")
    }

    fn on_or_over_bed(sim: &Sim, me: usize) -> bool {
        let b = sim.entities[me].block_pos();
        Self::jumpable(sim, b) || Self::jumpable(sim, b.below())
    }
}

impl Task for JumpOnBed {
    fn name(&self) -> &'static str {
        "JumpOnBed"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.living(me).is_baby()
            && (Self::on_or_over_bed(sim, me) || sim.brain(me).get_pos(Memory::NearestBed).is_some())
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let on = Self::on_or_over_bed(sim, me);
        sim.living(me).is_baby()
            && self.target_bed.is_some_and(|b| Self::jumpable(sim, b))
            && !(!on && self.remaining_time_to_reach_bed <= 0)
            && !(on && self.remaining_jumps <= 0)
    }

    fn times_out(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(bed) = sim.brain(me).get_pos(Memory::NearestBed) {
            self.target_bed = Some(bed);
            self.remaining_time_to_reach_bed = 100;
            // RANDOM: `3 + level.getRandom().nextInt(4)`.
            self.remaining_jumps = 3 + sim.random.next_int(4);
            self.remaining_cooldown = 0;
            sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(bed, self.speed, 0));
        }
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {
        self.target_bed = None;
        self.remaining_time_to_reach_bed = 0;
        self.remaining_jumps = 0;
        self.remaining_cooldown = 0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !Self::on_or_over_bed(sim, me) {
            self.remaining_time_to_reach_bed -= 1;
        } else if self.remaining_cooldown > 0 {
            self.remaining_cooldown -= 1;
        } else if Self::jumpable(sim, sim.entities[me].block_pos()) {
            sim.mob_jump(me);
            self.remaining_jumps -= 1;
            self.remaining_cooldown = 5;
        }
    }
}

/// `PlayTagWithOtherKids`: one tick in ten, a child chases another (one being chased by up to
/// five, or any), or runs off to a spot in the village when chased.
#[derive(Clone, Debug)]
pub struct PlayTagWithOtherKids;

impl PlayTagWithOtherKids {
    fn chase(sim: &mut Sim, me: usize, kid: usize) {
        let uid = sim.entities[kid].uid;
        let b = sim.brain_mut(me);
        b.set(Memory::InteractionTarget, MemoryValue::Entity(uid));
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        b.set(
            Memory::WalkTarget,
            MemoryValue::Walk(WalkTarget { target: PositionTracker::entity(uid, false), speed: 0.6, close_enough: 1 }),
        );
    }

    fn chasing(sim: &Sim, j: usize) -> Option<u64> {
        sim.brain_of(j).and_then(|b| b.get_entity(Memory::InteractionTarget))
    }
}

impl Trigger for PlayTagWithOtherKids {
    fn name(&self) -> &'static str {
        "PlayTagWithOtherKids"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::VisibleVillagerBabies, Memory::WalkTarget, Memory::LookTarget, Memory::InteractionTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        let ok = b.has_memory(Memory::VisibleVillagerBabies)
            && b.check(Memory::WalkTarget, MemoryStatus::ValueAbsent)
            && b.is_registered(Memory::LookTarget)
            && b.is_registered(Memory::InteractionTarget);
        if !ok {
            return false;
        }
        // RANDOM: `level.getRandom().nextInt(10) != 0`.
        if sim.random.next_int(10) != 0 {
            return false;
        }
        let friends = entities(sim, me, Memory::VisibleVillagerBabies);
        let my_uid = sim.entities[me].uid;
        if !friends.iter().any(|&f| Self::chasing(sim, f) == Some(my_uid)) {
            // `findSomeoneBeingChased`: a `HashMap<LivingEntity, Integer>` sorted by count; ties
            // keep the map's order, which the simulator takes as first chased.
            let mut chased: Vec<(u64, i32)> = Vec::new();
            for &f in &friends {
                if let Some(t) = Self::chasing(sim, f) {
                    match chased.iter_mut().find(|(u, _)| *u == t) {
                        Some(c) => c.1 += 1,
                        None => chased.push((t, 1)),
                    }
                }
            }
            if chased.len() > 1 {
                let p = sim.entities[me].block_pos();
                sim.note(p, "children choosing whom to chase tie in an order the game cannot fix");
            }
            chased.sort_by_key(|c| c.1);
            let target = chased.iter().find(|c| c.1 > 0 && c.1 <= 5).and_then(|c| sim.index_of(c.0));
            if let Some(k) = target.or_else(|| friends.first().copied()) {
                Self::chase(sim, me, k);
            }
        } else {
            for _ in 0..10 {
                // RANDOM: `LandRandomPos.getPos(me, 20, 8)`, from the mob's generator.
                if let Some(p) = sim.mob_land_random_pos(me, 20, 8)
                    && sim.poi_is_village(containing(p[0], p[1], p[2]))
                {
                    sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget::to_point(p, 0.6, 0)));
                    break;
                }
            }
        }
        true
    }
}
