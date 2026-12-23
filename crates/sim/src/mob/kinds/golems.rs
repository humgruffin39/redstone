//! `AbstractGolem`, `IronGolem` and `SnowGolem`: the village's defender, which offers flowers,
//! cracks and is mended with iron, and the snow golem, which throws snowballs at monsters and
//! leaves a trail of snow.

use super::raider::is_enemy;
use crate::Sim;
use crate::living::Slot;
use crate::loot::LootParams;
use crate::mob::goals::{
    DefendVillageTargetGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal, MoveTowardsTargetGoal,
    NearestAttackableTargetGoal, OfferFlowerGoal, RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal,
    ResetUniversalAngerTargetGoal,
};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions};
use crate::projectile::Throwable;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:iron_golem`.
#[derive(Debug)]
pub struct IronGolem;

/// `minecraft:snow_golem`.
#[derive(Debug)]
pub struct SnowGolem;

/// What a golem keeps.
#[derive(Clone, Debug)]
pub struct GolemExt {
    /// `IronGolem.attackAnimationTick` and `offerFlowerTick`.
    pub attack_animation_tick: i32,
    pub offer_flower_tick: i32,
    /// `IronGolem.isPlayerCreated`.
    pub player_created: bool,
    /// `SnowGolem.hasPumpkin`.
    pub pumpkin: bool,
}

impl Default for GolemExt {
    fn default() -> GolemExt {
        GolemExt { attack_animation_tick: 0, offer_flower_tick: 0, player_created: false, pumpkin: true }
    }
}

impl MobExt for GolemExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `Crackiness.GOLEM.byFraction`: 0 none, 1 low, 2 medium, 3 high.
fn crackiness(fraction: f32) -> i32 {
    if fraction < 0.25 {
        3
    } else if fraction < 0.5 {
        2
    } else if fraction < 0.75 {
        1
    } else {
        0
    }
}

impl Sim {
    /// The golem state of the mob with id `uid`.
    pub fn golem_by_id(&self, uid: u64) -> Option<&GolemExt> {
        self.mob_ext::<GolemExt>(self.index_of(uid)?)
    }

    fn golem_mut(&mut self, i: usize) -> Option<&mut GolemExt> {
        self.mob_ext_mut::<GolemExt>(i)
    }

    /// `IronGolem.setPlayerCreated`.
    pub fn iron_golem_set_player_created(&mut self, uid: u64, created: bool) {
        let Some(i) = self.index_of(uid) else { return };
        if let Some(g) = self.golem_mut(i) {
            g.player_created = created;
        }
    }

    /// `IronGolem.getCrackiness`, 0 (none) to 3 (high).
    pub fn iron_golem_crackiness(&self, uid: u64) -> Option<i32> {
        let l = self.living_by_id(uid)?;
        Some(crackiness(l.health / l.max_health()))
    }

    /// `IronGolem.mobInteract` with an iron ingot: heals 25; if that changed its health, the
    /// repair sound draws its pitch and the ingot is used up (true).
    pub fn iron_golem_repair(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if self.living(i).id != "minecraft:iron_golem" {
            return false;
        }
        let before = self.living(i).health;
        self.living_heal(i, 25.0);
        if self.living(i).health == before {
            return false;
        }
        let r = &mut self.entities[i].random;
        // RANDOM: `1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.2F`, the repair
        // sound's pitch.
        r.next_float();
        r.next_float();
        true
    }

    /// `SnowGolem.shear` of a golem `readyForShearing` (alive, with its pumpkin): it loses the
    /// pumpkin, which drops by the `shearing/snow_golem` loot table at its eyes.
    fn snow_golem_shear(&mut self, i: usize) -> bool {
        if !self.golem_mut(i).is_some_and(|g| g.pumpkin) {
            return false;
        }
        if let Some(g) = self.golem_mut(i) {
            g.pumpkin = false;
        }
        let p = self.entities[i].pos;
        // `spawnAtLocation(level, drop, getEyeHeight())`.
        let at = [p[0], self.eye_y(i), p[2]];
        let params = LootParams { entity: true, this: Some(i), at: Some(self.entities[i].pos), ..LootParams::block(self.entities[i].block_pos(), self.air()) };
        let params = LootParams { state: None, ..params };
        for st in self.loot_table("minecraft:shearing/snow_golem", &params) {
            if st.count > 0 {
                self.spawn_item(at, st, 10);
            }
        }
        true
    }

    /// The golems a pumpkin completes (`CarvedPumpkinBlock.spawnGolemInWorld`): made without
    /// `finalizeSpawn`, in the middle of the block 0.05 up, facing south.
    pub(crate) fn spawn_built_golem(&mut self, id: &str, at: Pos, player_created: bool) -> Option<u64> {
        let mut opts = MobOptions { reason: None, ..Default::default() };
        opts.living.y_rot = Some(0.0);
        let p = [at.x as f64 + 0.5, at.y as f64 + 0.05, at.z as f64 + 0.5];
        let uid = self.summon_mob(id, p, &opts)?;
        if player_created {
            self.iron_golem_set_player_created(uid, true);
        }
        Some(uid)
    }
}

impl MobKind for IronGolem {
    /// `IronGolem.decreaseAirSupply`: it never runs out of air.
    fn decrease_air_supply(&self, current: i32) -> Option<i32> {
        Some(current)
    }

    /// `IronGolem.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let angry: crate::mob::sensing::TargetSelector = |sim, me, t| me.is_some_and(|m| sim.neutral_angry_at(m, t));
        let enemy: crate::mob::sensing::TargetSelector =
            |sim, _, t| is_enemy(sim, t) && sim.living(t).id != "minecraft:creeper";
        let m = sim.mob_mut(i);
        m.goals.add(1, MeleeAttackGoal::new(1.0, true));
        m.goals.add(2, MoveTowardsTargetGoal::new(0.9, 32.0));
        m.goals.add(2, RandomStrollGoal::back_to_village(0.6, false));
        m.goals.add(4, RandomStrollGoal::golem_in_village(0.6));
        m.goals.add(5, OfferFlowerGoal::new());
        m.goals.add(7, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        m.goals.add(8, RandomLookAroundGoal::new());
        m.targets.add(1, DefendVillageTargetGoal::new());
        m.targets.add(2, HurtByTargetGoal::new(Vec::new()));
        m.targets.add(3, NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(angry)));
        m.targets.add(3, NearestAttackableTargetGoal::with(EntityFilter::Class("Mob"), 5, false, false, Some(enemy)));
        m.targets.add(4, ResetUniversalAngerTargetGoal::new(false));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(GolemExt::default()))
    }

    /// `AbstractGolem.getAmbientSoundInterval`; golems have no ambient sound.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `IronGolem.canSpawnSprintParticle` and `Entity.spawnSprintParticle`, in `Entity.baseTick`:
    /// moving, a one in five chance, and the particle's place on a visible block below.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let v = sim.entities[i].vel;
        if (v[0] * v[0] + v[2] * v[2]) <= 2.5000003E-7f32 as f64 {
            return;
        }
        // RANDOM: `this.random.nextInt(5) == 0`.
        if sim.entities[i].random.next_int(5) != 0 {
            return;
        }
        sim.spawn_sprint_particle(i);
    }

    /// `IronGolem.aiStep` after `Mob`'s: the animation and flower times run down, and its anger.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        if let Some(g) = sim.golem_mut(i) {
            if g.attack_animation_tick > 0 {
                g.attack_animation_tick -= 1;
            }
            if g.offer_flower_tick > 0 {
                g.offer_flower_tick -= 1;
            }
        }
        sim.neutral_update_persistent_anger(i, true);
    }

    /// `IronGolem.startPersistentAngerTimer`: 20 to 39 seconds (`TimeUtil.rangeOfSeconds`).
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `PERSISTENT_ANGER_TIME.sample(this.random)`, `nextInt(381) + 400`.
        let t = sim.entities[i].random.next_int(381) + 400;
        sim.neutral_set_time_to_remain_angry(i, t as i64);
    }

    /// `IronGolem.canAttack`: never a player if a player built it, never a creeper.
    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        let created = sim.mob_ext::<GolemExt>(i).is_some_and(|g| g.player_created);
        !(created && sim.is_player(target)) && sim.living(target).id != "minecraft:creeper"
    }

    /// `IronGolem.doPush`: bumping into a monster (not a creeper), one time in twenty it turns on
    /// it.
    fn do_push(&self, sim: &mut Sim, i: usize, other: usize) {
        if sim.is_living(other) && is_enemy(sim, other) && sim.living(other).id != "minecraft:creeper" {
            // RANDOM: `this.getRandom().nextInt(20) == 0`.
            if sim.entities[i].random.next_int(20) == 0 {
                sim.mob_set_target(i, Some(other));
            }
        }
    }

    /// `IronGolem.doHurtTarget`: half its attack damage plus up to as much again, and a toss up.
    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        if let Some(g) = sim.golem_mut(i) {
            g.attack_animation_tick = 10;
        }
        let atk = sim.living(i).attributes.value("minecraft:attack_damage") as f32;
        let damage = if atk as i32 > 0 {
            // RANDOM: `this.random.nextInt((int)attackDamage)`.
            atk / 2.0 + sim.entities[i].random.next_int(atk as i32) as f32
        } else {
            atk
        };
        let uid = sim.entities[i].uid;
        let src = crate::DamageSource { kind: "minecraft:mob_attack", direct: Some(uid), causing: Some(uid), at: None };
        let hurt = sim.hurt_with(target, &src, damage);
        if hurt {
            let res = if sim.is_living(target) {
                sim.living(target).attributes.value("minecraft:knockback_resistance")
            } else {
                0.0
            };
            let scale = (1.0 - res).max(0.0);
            sim.entities[target].vel[1] += 0.4f32 as f64 * scale;
            sim.ench_post_attack_effects(target, &src);
        }
        hurt
    }

    /// `IronGolem.offerFlower`.
    fn offer_flower(&self, sim: &mut Sim, i: usize, offer: bool) {
        if let Some(g) = sim.golem_mut(i) {
            g.offer_flower_tick = if offer { 400 } else { 0 };
        }
    }

    /// `AbstractGolem.removeWhenFarAway`: never.
    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }
}

impl MobKind for SnowGolem {
    /// `SnowGolem.mobInteract`: shears take its pumpkin.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        sim.player_shears_mob(i, player, hand)
    }

    fn shear(&self, sim: &mut Sim, i: usize, _tool: Option<&crate::world::Stack>) -> bool {
        sim.snow_golem_shear(i)
    }

    /// `SnowGolem.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let enemy: crate::mob::sensing::TargetSelector = |sim, _, t| is_enemy(sim, t);
        let m = sim.mob_mut(i);
        m.goals.add(1, RangedAttackGoal::new(1.25, 20, 10.0));
        m.goals.add(2, RandomStrollGoal::water_avoiding_with(1.0, 1.0000001E-5));
        m.goals.add(3, LookAtPlayerGoal::new(EntityFilter::Player, 6.0));
        m.goals.add(4, RandomLookAroundGoal::new());
        m.targets.add(1, NearestAttackableTargetGoal::with(EntityFilter::Class("Mob"), 10, true, false, Some(enemy)));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(GolemExt::default()))
    }

    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    /// `SnowGolem.getAmbientSound`: it has one.
    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    fn sensitive_to_water(&self) -> bool {
        true
    }

    /// `SnowGolem.aiStep` after `Mob`'s: it melts where the biome says so
    /// ([`Rules::snow_golem_melts`](crate::Rules::snow_golem_melts)), and with mob griefing it
    /// leaves snow where its four corners stand on air that can hold it.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        if sim.rules.snow_golem_melts {
            sim.hurt_with(i, &crate::living::DamageSource::of("minecraft:on_fire"), 1.0);
        }
        if !sim.rule_on("mob_griefing", true) {
            return;
        }
        let Some(b) = sim.p.data.block_index("minecraft:snow") else { return };
        let snow = sim.p.data.blocks[b as usize].default_state;
        let uid = sim.entities[i].uid;
        for k in 0..4 {
            let pos = sim.entities[i].pos;
            let x = (pos[0] + ((k % 2 * 2 - 1) as f32 * 0.25f32) as f64).floor() as i32;
            let y = pos[1].floor() as i32;
            let z = (pos[2] + ((k / 2 % 2 * 2 - 1) as f32 * 0.25f32) as f64).floor() as i32;
            let at = Pos::new(x, y, z);
            if sim.is_air(sim.get(at)) && sim.can_survive(snow, at) {
                // `setBlockAndUpdate`.
                sim.set_block(at, snow, crate::level::flag::ALL);
                sim.game_event_at(GameEvent::BlockPlace, at, Context::of(Some(Source::Entity(uid)), Some(snow)));
            }
        }
    }

    /// `SnowGolem.performRangedAttack`: a snowball at the target's eyes less 1.1, aimed up by a
    /// fifth of the distance across, then the shot sound's pitch.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, _power: f32) {
        let (tp, mp) = (sim.entities[target].pos, sim.entities[i].pos);
        let xd = tp[0] - mp[0];
        let yd = sim.eye_y(target) - 1.1f32 as f64;
        let zd = tp[2] - mp[2];
        let yo = (xd * xd + zd * zd).sqrt() * 0.2f32 as f64;
        let stack = sim.stack_of("minecraft:snowball");
        // `new Snowball(level, this, stack)`, owned by the golem at its eyes less 0.1, shot with
        // `SnowGolem.rangedAttackUncertainty`, 12.
        let y = sim.eye_y(i) - 0.1f32 as f64;
        sim.mob_throw(i, Throwable::Snowball, stack, [xd, yd + yo - y, zd], 1.6, 12.0);
        // RANDOM: `0.4F / (this.getRandom().nextFloat() * 0.4F + 0.8F)`, the shot sound's pitch.
        sim.entities[i].random.next_float();
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }
}

impl Sim {
    /// `Entity.spawnSprintParticle`: the particle's place, over a block that is drawn.
    pub(crate) fn spawn_sprint_particle(&mut self, i: usize) {
        let p = self.entities[i].pos;
        // `getOnPosLegacy`: the supporting block (unless a fence, wall or gate) 0.2 down.
        let on = match self.entities[i].support {
            Some(s) => {
                let st = self.get(s);
                let info = self.p.info(st);
                let fence = info.has_tag("minecraft:fences") || info.has_tag("minecraft:walls") || info.is_a("FenceGateBlock");
                if fence { s } else { Pos::new(s.x, (p[1] - 0.2f32 as f64).floor() as i32, s.z) }
            }
            None => crate::path::containing(p[0], p[1] - 0.2f32 as f64, p[2]),
        };
        let s = self.get(on);
        // `getRenderShape() != INVISIBLE`: fluids are drawn by themselves.
        let invisible = self.is_air(s)
            || [
                "minecraft:barrier",
                "minecraft:bubble_column",
                "minecraft:end_gateway",
                "minecraft:end_portal",
                "minecraft:lava",
                "minecraft:light",
                "minecraft:moving_piston",
                "minecraft:structure_void",
                "minecraft:water",
            ]
            .iter()
            .any(|id| self.id_is(s, id));
        if !invisible {
            // RANDOM: two `this.random.nextDouble()`s, the particle's x and z.
            self.entities[i].random.next_double();
            self.entities[i].random.next_double();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `IronGolem.tick`: `spawnSprintParticle` draws twice over a block that is drawn, and not over
    /// water, lava or air, whose render shape is `INVISIBLE`.
    #[test]
    fn a_golem_draws_for_dust_only_over_what_is_seen() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        for (block, draws) in [("stone", 2), ("water", 0), ("lava", 0), ("bubble_column", 0), ("air", 0)] {
            let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
            let s = data.id_of(&rdk_core::BlockState::parse(block).unwrap()).unwrap();
            sim.put(Pos::new(0, 0, 0), s);
            let uid = sim.summon_mob("minecraft:iron_golem", [0.5, 1.0, 0.5], &Default::default()).unwrap();
            let i = sim.index_of(uid).unwrap();
            sim.entities[i].vel = [0.1, 0.0, 0.0];
            // Until the one in five comes up.
            let mut want = loop {
                let mut r = sim.entities[i].random.clone();
                if r.next_int(5) == 0 {
                    break r;
                }
                sim.entities[i].random = r;
            };
            for _ in 0..draws {
                want.next_double();
            }
            IronGolem.tick_pre(&mut sim, i);
            assert_eq!(sim.entities[i].random.next_int(1 << 20), want.next_int(1 << 20), "{block}");
        }
    }
}
