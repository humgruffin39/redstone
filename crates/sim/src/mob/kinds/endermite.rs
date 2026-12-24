use crate::Sim;
use crate::mob::goals::{
    ClimbOnTopOfPowderSnowGoal, FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, MeleeAttackGoal,
    NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal,
};
use crate::mob::{EntityFilter, MobExt, MobKind};

#[derive(Debug)]
pub struct Endermite;

pub const ENDERMITE_MAX_LIFE: i32 = 2400;

#[derive(Clone, Debug, Default)]
pub struct EndermiteExt {
    pub life: i32,
}

impl MobExt for EndermiteExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl MobKind for Endermite {
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(1, float);
        m.goals.add(1, ClimbOnTopOfPowderSnowGoal);
        m.goals.add(2, MeleeAttackGoal::new(1.0, false));
        m.goals.add(3, RandomStrollGoal::water_avoiding(1.0));
        m.goals.add(7, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(8, RandomLookAroundGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(Vec::new()).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(EndermiteExt::default()))
    }

    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let l = sim.living_mut(i);
        l.y_body_rot = l.y_rot;
    }

    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let persistent = sim.mob(i).persistent;
        let Some(e) = sim.mob_ext_mut::<EndermiteExt>(i) else { return };
        if !persistent {
            e.life += 1;
        }
        if e.life >= ENDERMITE_MAX_LIFE {
            sim.remove_entity(i);
        }
    }

    /// `MovementEmission.EVENTS`.
    fn movement_emission(&self) -> (bool, bool) {
        (false, true)
    }
}
