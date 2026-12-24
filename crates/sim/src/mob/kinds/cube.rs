use crate::Sim;
use crate::goal_basics;
use crate::living::DamageSource;
use crate::mob::control::{MoveKind, Operation, rotlerp};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::NearestAttackableTargetGoal;
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use std::any::Any;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CubeType {
    Slime,
    MagmaCube,
    SulfurCube,
}

#[derive(Clone, Debug)]
pub struct CubeExt {
    pub cube: CubeType,
    pub size: i32,
    pub target_squish: f32,
    pub squish: f32,
    pub o_squish: f32,
    pub was_on_ground: bool,
    /// The fields of `CubeMobMoveControl`.
    pub move_y_rot: f32,
    pub jump_delay: i32,
    pub aggressive: bool,
    pub sulfur: super::sulfur_cube::SulfurState,
}

impl CubeExt {
    pub(crate) fn new(cube: CubeType) -> CubeExt {
        CubeExt {
            cube,
            size: 1,
            target_squish: 0.0,
            squish: 0.0,
            o_squish: 0.0,
            was_on_ground: false,
            move_y_rot: 0.0,
            jump_delay: 0,
            aggressive: false,
            sulfur: Default::default(),
        }
    }
}

impl MobExt for CubeExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    pub(crate) fn cube(&self, i: usize) -> &CubeExt {
        self.mob_ext::<CubeExt>(i).expect("not a cube mob")
    }

    pub(crate) fn cube_mut(&mut self, i: usize) -> &mut CubeExt {
        self.mob_ext_mut::<CubeExt>(i).expect("not a cube mob")
    }

    pub fn cube_size_by_id(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        self.mob_ext::<CubeExt>(i).map(|c| c.size)
    }

    /// Sets the size with full health.
    pub fn cube_set_size_by_id(&mut self, uid: u64, size: i32) {
        if let Some(i) = self.index_of(uid)
            && self.mob_ext::<CubeExt>(i).is_some()
        {
            self.cube_set_size(i, size, true);
        }
    }

    fn cube_is_tiny(&self, i: usize) -> bool {
        self.cube(i).size <= 1
    }

    /// `setSize`, with what `Slime`, `MagmaCube` and `SulfurCube` add.
    pub fn cube_set_size(&mut self, i: usize, size: i32, update_health: bool) {
        let actual = size.clamp(1, 127);
        let old = self.cube(i).size;
        let cube = self.cube(i).cube;
        self.cube_mut(i).size = actual;
        // `refreshDimensions` keeps the position.
        let info = self.living(i).info;
        let s = actual as f32;
        self.mob_mut(i).dims_override = Some((info.width * s, info.height * s, info.eye_height * s));
        let p = self.entities[i].pos;
        self.set_entity_pos(i, p);
        if old != actual {
            // `onSyncedDataUpdated(ID_SIZE)` runs on the server too.
            let l = self.living_mut(i);
            l.y_rot = l.y_head_rot;
            l.y_body_rot = l.y_head_rot;
            if self.is_in_water(i) && self.entities[i].random.next_int(20) == 0 {
                self.water_splash(i);
            }
        }
        // `setCubeMobHealth`.
        let health = if cube == CubeType::SulfurCube { 4 * actual } else { actual * actual };
        let attrs = &mut self.living_mut(i).attributes;
        attrs.set_base("minecraft:max_health", health as f64);
        attrs.set_base("minecraft:movement_speed", (0.2f32 + 0.1f32 * actual as f32) as f64);
        if update_health {
            let l = self.living_mut(i);
            let max = l.attributes.value("minecraft:max_health") as f32;
            l.set_health(max);
        }
        match cube {
            CubeType::Slime => {
                self.living_mut(i).attributes.set_base("minecraft:attack_damage", actual as f64);
            }
            CubeType::MagmaCube => {
                let attrs = &mut self.living_mut(i).attributes;
                attrs.set_base("minecraft:attack_damage", actual as f64);
                // The game uses the size asked for here, not the clamped one.
                attrs.set_base("minecraft:armor", (size * 3) as f64);
            }
            CubeType::SulfurCube => {
                if update_health && size == 1 && !self.living(i).is_baby() {
                    self.mob_set_baby(i, true);
                }
            }
        }
    }

    fn cube_can_deal_damage(&self, i: usize) -> bool {
        match self.cube(i).cube {
            CubeType::Slime => !self.cube_is_tiny(i) && self.effective_ai(i),
            CubeType::MagmaCube => self.effective_ai(i),
            CubeType::SulfurCube => false,
        }
    }

    fn cube_sound_pitch(&mut self, i: usize) {
        // RANDOM: the pitch takes two draws, whatever the sound.
        let r = &mut self.entities[i].random;
        r.next_float();
        r.next_float();
    }

    fn cube_set_wanted_movement(&mut self, i: usize, speed: f64) {
        let mc = &mut self.mob_mut(i).move_control;
        mc.speed_modifier = speed;
        mc.operation = Operation::MoveTo;
    }

    pub(crate) fn cube_set_direction(&mut self, i: usize, y_rot: f32, aggressive: bool) {
        let c = self.cube_mut(i);
        c.move_y_rot = y_rot;
        c.aggressive = aggressive;
    }

    pub(crate) fn cube_move_tick(&mut self, i: usize) {
        let want = self.cube(i).move_y_rot;
        let l = self.living_mut(i);
        l.y_rot = rotlerp(l.y_rot, want, 90.0);
        l.y_head_rot = l.y_rot;
        l.y_body_rot = l.y_rot;
        let mc = self.mob(i).move_control.clone();
        if mc.operation != Operation::MoveTo {
            self.living_mut(i).zza = 0.0;
            return;
        }
        self.mob_mut(i).move_control.operation = Operation::Wait;
        let speed = (mc.speed_modifier * self.living(i).attributes.value("minecraft:movement_speed")) as f32;
        if !self.entities[i].on_ground {
            self.mob_set_speed(i, speed);
            return;
        }
        self.mob_set_speed(i, speed);
        let delay = self.cube(i).jump_delay;
        self.cube_mut(i).jump_delay = delay - 1;
        if delay <= 0 {
            // `getJumpDelay`.
            let mut d = self.entities[i].random.next_int(20) + 10;
            if self.cube(i).cube == CubeType::MagmaCube {
                d *= 4;
            }
            if self.cube(i).aggressive {
                d /= 3;
            }
            self.cube_mut(i).jump_delay = d;
            self.mob_jump(i);
            // `doPlayJumpSound`: the size is always above 0, so it always plays.
            self.cube_sound_pitch(i);
        } else {
            let l = self.living_mut(i);
            l.xxa = 0.0;
            l.zza = 0.0;
            self.mob_set_speed(i, 0.0);
        }
    }

    pub(crate) fn cube_tick_pre(&mut self, i: usize) {
        let c = self.cube_mut(i);
        c.o_squish = c.squish;
        c.squish += (c.target_squish - c.squish) * 0.5;
    }

    pub(crate) fn cube_tick_post(&mut self, i: usize) {
        if !self.is_living(i) {
            return;
        }
        let on_ground = self.entities[i].on_ground;
        let was = self.cube(i).was_on_ground;
        if on_ground && !was {
            let size = self.entities[i].size().0 * 2.0;
            let mut n = 0;
            while (n as f32) < size * 16.0 {
                n += 1;
            }
            let r = &mut self.entities[i].random;
            for _ in 0..n {
                // RANDOM: two draws place each particle.
                r.next_float();
                r.next_float();
            }
            // RANDOM: two draws make the pitch of the squish sound.
            r.next_float();
            r.next_float();
            self.cube_mut(i).target_squish = -0.5;
        } else if !on_ground && was {
            self.cube_mut(i).target_squish = 1.0;
        }
        let cube = self.cube(i).cube;
        let c = self.cube_mut(i);
        c.was_on_ground = on_ground;
        // `decreaseSquish`.
        c.target_squish *= if cube == CubeType::MagmaCube { 0.9 } else { 0.6 };
    }

    /// `playerTouch`, called from the player's own tick.
    pub(crate) fn cube_player_touch(&mut self, i: usize, player: usize) {
        if self.cube_can_deal_damage(i) {
            self.cube_deal_damage(i, player);
        }
        if self.cube(i).cube == CubeType::SulfurCube {
            self.sulfur_player_push(i, player);
        }
    }

    pub(crate) fn cube_deal_damage(&mut self, i: usize, target: usize) {
        if !self.is_alive(i)
            || !self.teams_allow_damage(i, target)
            || !self.mob_within_melee_range(i, target) || !self.mob_has_line_of_sight(i, target) {
            return;
        }
        // `getAttackDamage`.
        let mut dmg = self.living(i).attributes.value("minecraft:attack_damage") as f32;
        if self.cube(i).cube == CubeType::MagmaCube {
            dmg += 2.0;
        }
        let uid = self.entities[i].uid;
        let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(uid), causing: Some(uid), at: None };
        if self.living_hurt(target, &src, dmg) {
            // RANDOM: two draws make the pitch of the attack sound.
            let r = &mut self.entities[i].random;
            r.next_float();
            r.next_float();
            self.ench_post_attack_effects(target, &src);
        }
    }

    /// `AbstractCubeMob.remove`, with the `SPLIT_ON_DEATH` conversion.
    pub(crate) fn cube_split(&mut self, i: usize) {
        let size = self.cube(i).size;
        if size <= 1 || !self.living(i).dead_or_dying() {
            return;
        }
        let cube = self.cube(i).cube;
        let width = self.entities[i].size().0;
        let offset = width / 2.0;
        let half = size / 2;
        // `getSplitCount`: a primed sulfur cube does not split.
        let count = if cube == CubeType::SulfurCube {
            if self.cube(i).sulfur.fuse >= 0 { 0 } else { 2 }
        } else {
            2 + self.entities[i].random.next_int(3)
        };
        let id = self.living(i).id.clone();
        let parent_pos = self.entities[i].pos;
        for k in 0..count {
            let xd = ((k % 2) as f32 - 0.5) * offset;
            let zd = ((k / 2) as f32 - 0.5) * offset;
            let opts = MobOptions { reason: None, ..Default::default() };
            let Some(uid) = self.summon_mob(&id, parent_pos, &opts) else { continue };
            let Some(j) = self.index_of(uid) else { continue };
            self.cube_convert_common(i, j);
            self.share_team(i, j);
            // `setUpSplitCube`.
            self.cube_set_size(j, half, true);
            // RANDOM: the yaw of the child is drawn from the parent.
            let yaw = self.entities[i].random.next_float() * 360.0;
            let at = [parent_pos[0] + xd as f64, parent_pos[1] + 0.5, parent_pos[2] + zd as f64];
            self.set_entity_pos(j, at);
            self.entities[j].old_pos = at;
            let l = self.living_mut(j);
            l.y_rot = yaw;
            l.x_rot = 0.0;
            l.y_rot_o = yaw;
            l.x_rot_o = 0.0;
            if cube == CubeType::SulfurCube {
                self.mob_set_baby(j, true);
            }
        }
    }

    /// `ConversionType.SPLIT_ON_DEATH.convert`.
    fn cube_convert_common(&mut self, from: usize, to: usize) {
        if let Some(p) = self.entities[from].passengers.first().and_then(|&u| self.index_of(u)) {
            self.entity_stop_riding(p);
        }
        if self.mob(from).leash_holder.is_some() {
            self.drop_leash(from);
        }
        let absorption = self.living(from).absorption;
        self.living_mut(to).set_absorption(absorption);
        let effects = self.living(from).effects.clone();
        for e in effects {
            self.living_add_effect(to, e);
        }
        if self.living(from).is_baby() {
            self.mob_set_baby(to, true);
        }
        let age = self.mob(from).age;
        self.mob_set_age(to, age);
        let (left, no_ai, persistent) = {
            let m = self.mob(from);
            (m.left_handed, m.no_ai, m.persistent)
        };
        let m = self.mob_mut(to);
        m.left_handed = left;
        m.no_ai = no_ai;
        if persistent {
            m.persistent = true;
        }
        let (inv, ng, silent) = {
            let l = self.living(from);
            (l.invulnerable, l.no_gravity, l.silent)
        };
        let l = self.living_mut(to);
        l.invulnerable = inv;
        l.no_gravity = ng;
        l.silent = silent;
        self.entities[to].invulnerable_time = self.entities[from].invulnerable_time;
        self.entities[to].portal_cooldown = self.entities[from].portal_cooldown;
    }

    /// RANDOM: the size is drawn from the level's generator.
    fn cube_set_spawn_size(&mut self, i: usize) {
        let mut scale = self.random.next_int(3);
        if scale < 2 {
            let p = self.entities[i].block_pos();
            let special = self.special_multiplier(p);
            if self.random.next_float() < 0.5 * special {
                scale += 1;
            }
        }
        let p = self.entities[i].block_pos();
        self.chance(p, "a spawned slime or magma cube's size is drawn by chance");
        self.cube_set_size(i, 1 << scale, true);
    }

    /// A summoned cube has size 1 and the health `readAdditionalSaveData` leaves it, its maximum.
    pub(crate) fn cube_construct(&mut self, i: usize) {
        // `CubeMobMoveControl` converts the yaw to degrees, because the constructor drew it in
        // radians.
        let y = self.living(i).ctor_y_rot;
        self.cube_mut(i).move_y_rot = 180.0 * y / std::f32::consts::PI;
        // The constructor of `CubeMobFloatGoal`.
        if let Some(nav) = self.mob_mut(i).nav.as_mut() {
            nav.set_can_float(true);
        }
        self.cube_set_size(i, 1, false);
        let l = self.living_mut(i);
        let max = l.attributes.value("minecraft:max_health") as f32;
        l.set_health(max);
    }

    pub(crate) fn cube_register_base_goals(&mut self, i: usize) {
        let m = self.mob_mut(i);
        m.goals.add(1, CubeMobFloatGoal);
        m.goals.add(4, CubeMobRandomDirectionGoal { chosen_degrees: 0.0, next_randomize_time: 0 });
        m.goals.add(5, CubeMobKeepOnJumpingGoal);
    }

    fn cube_jump_from_ground(&mut self, i: usize) {
        let mut power = self.jump_power(i);
        if self.cube(i).cube == CubeType::MagmaCube {
            power += self.cube(i).size as f32 * 0.1;
        }
        self.entities[i].vel[1] = power as f64;
    }
}

/// The player selector of slimes and magma cubes.
fn within_four_up_or_down(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    me.is_some_and(|m| (sim.entities[t].pos[1] - sim.entities[m].pos[1]).abs() <= 4.0)
}

/// `Slime.addBehaviourGoals` and `addTargetingGoals`, which `MagmaCube` shares.
fn register_hunting_goals(sim: &mut Sim, i: usize) {
    sim.cube_register_base_goals(i);
    let m = sim.mob_mut(i);
    m.goals.add(2, CubeMobAttackGoal { grow_tired_timer: 0 });
    m.targets.add(
        1,
        NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(within_four_up_or_down)),
    );
    m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Type("minecraft:iron_golem"), true));
}

#[derive(Debug)]
pub struct Slime;

#[derive(Debug)]
pub struct MagmaCube;

macro_rules! cube_kind {
    ($t:ty, $cube:expr) => {
        impl MobKind for $t {
            fn can_be_a_baby(&self) -> bool {
                false
            }

            fn register_goals(&self, sim: &mut Sim, i: usize) {
                register_hunting_goals(sim, i);
            }

            fn construct(&self, sim: &mut Sim, i: usize) {
                sim.cube_construct(i);
            }

            fn new_ext(&self) -> Option<Box<dyn MobExt>> {
                Some(Box::new(CubeExt::new($cube)))
            }

            fn move_kind(&self) -> MoveKind {
                MoveKind::Custom
            }

            fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
                sim.cube_move_tick(i);
            }

            /// `AgeableMobGroupData(false)` makes no baby and draws nothing.
            fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
                sim.default_group(None);
                sim.mob_finalize_spawn(i, reason);
                sim.cube_set_spawn_size(i);
            }

            /// Without an ambient sound, `makeSound` draws no pitch.
            fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
                false
            }

            fn tick_pre(&self, sim: &mut Sim, i: usize) {
                sim.cube_tick_pre(i);
            }

            fn tick_post(&self, sim: &mut Sim, i: usize) {
                sim.cube_tick_post(i);
            }

            fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
                0.0
            }

            fn jump_from_ground(&self, sim: &mut Sim, i: usize) -> bool {
                sim.cube_jump_from_ground(i);
                true
            }

            fn jump_in_liquid(&self, sim: &mut Sim, i: usize, lava: bool) -> bool {
                if !lava || $cube != CubeType::MagmaCube {
                    return false;
                }
                // `MagmaCube.jumpInLiquid(LAVA)`.
                let size = sim.cube(i).size;
                sim.entities[i].vel[1] = (0.22f32 + size as f32 * 0.05f32) as f64;
                true
            }

            fn light_value(&self) -> Option<f32> {
                ($cube == CubeType::MagmaCube).then_some(1.0)
            }

            fn on_remove(&self, sim: &mut Sim, i: usize) {
                sim.cube_split(i);
            }

            /// `push(Entity)`.
            fn after_pushed_by(&self, sim: &mut Sim, i: usize, other: usize) {
                if sim.living_by_index_is(other, "minecraft:iron_golem") && sim.cube_can_deal_damage(i) {
                    sim.cube_deal_damage(i, other);
                }
            }

            fn cube_size(&self, sim: &Sim, i: usize) -> Option<i32> {
                Some(sim.cube(i).size)
            }
        }
    };
}

cube_kind!(Slime, CubeType::Slime);
cube_kind!(MagmaCube, CubeType::MagmaCube);

impl Sim {
    pub(crate) fn living_by_index_is(&self, j: usize, id: &str) -> bool {
        self.is_living(j) && self.living(j).id == id
    }
}

#[derive(Clone, Debug)]
pub struct CubeMobFloatGoal;

impl Goal for CubeMobFloatGoal {
    goal_basics!("CubeMobFloatGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.in_liquid(me)
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.entities[me].random.next_float() < 0.8 {
            sim.mob_jump(me);
        }
        sim.cube_set_wanted_movement(me, 1.2);
    }
}

#[derive(Clone, Debug)]
pub struct CubeMobRandomDirectionGoal {
    chosen_degrees: f32,
    next_randomize_time: i32,
}

impl Goal for CubeMobRandomDirectionGoal {
    goal_basics!("CubeMobRandomDirectionGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_none()
            && (sim.entities[me].on_ground || sim.in_liquid(me) || sim.living(me).has_effect("minecraft:levitation"))
           
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.next_randomize_time -= 1;
        if self.next_randomize_time <= 0 {
            let t = 40 + sim.entities[me].random.next_int(60);
            self.next_randomize_time = adjusted_tick_delay(self.requires_update_every_tick(), t);
            self.chosen_degrees = sim.entities[me].random.next_int(360) as f32;
        }
        sim.cube_set_direction(me, self.chosen_degrees, false);
    }
}

#[derive(Clone, Debug)]
pub struct CubeMobKeepOnJumpingGoal;

impl Goal for CubeMobKeepOnJumpingGoal {
    goal_basics!("CubeMobKeepOnJumpingGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].vehicle.is_none()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        sim.cube_set_wanted_movement(me, 1.0);
    }
}

#[derive(Clone, Debug)]
pub struct CubeMobAttackGoal {
    grow_tired_timer: i32,
}

impl Goal for CubeMobAttackGoal {
    goal_basics!("CubeMobAttackGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        sim.can_attack(me, t)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.grow_tired_timer = reduced_tick_delay(300);
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.can_attack(me, t) {
            return false;
        }
        self.grow_tired_timer -= 1;
        self.grow_tired_timer > 0
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = sim.mob_target(me) {
            sim.mob_turn_to(me, t, 10.0, 10.0);
        }
        let y = sim.living(me).y_rot;
        let aggressive = sim.cube_can_deal_damage(me);
        sim.cube_set_direction(me, y, aggressive);
    }
}
