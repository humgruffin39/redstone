//! `Wolf`: a tame-able, neutral animal. Wild wolves hunt sheep, rabbits, foxes, baby turtles
//! and skeletons, and keep away from strong llamas; a bone may tame one (a callable
//! [`Sim::interact_mob`]), after which it sits when told, follows and defends its owner, wears
//! wolf armor and a dyed collar, and breeds. A wet wolf shakes itself dry.

use super::tamable::TamableAnimalPanicGoal;
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    AvoidEntityGoal, BegGoal, BreedGoal, FloatGoal, FollowOwnerGoal, HurtByTargetGoal, LeapAtTargetGoal,
    LookAtPlayerGoal, MeleeAttackGoal, NearestAttackableTargetGoal, NonTameRandomTargetGoal, OwnerHurtByTargetGoal,
    OwnerHurtTargetGoal, RandomLookAroundGoal, RandomStrollGoal, ResetUniversalAngerTargetGoal, SitWhenOrderedToGoal,
    item_in_tag,
};
use crate::mob::util::sin;
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, SpawnReason};
use crate::path::PathType;
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use std::any::Any;

/// `Wolf`'s own state.
#[derive(Clone, Debug)]
pub struct WolfExt {
    /// `DATA_INTERESTED_ID`, which `BegGoal` sets.
    pub interested: bool,
    /// `DATA_COLLAR_COLOR`, as a dye color name (`red` by default).
    pub collar: String,
    /// The variant, as a `wolf_variant` id.
    pub variant: &'static str,
    /// The sound variant, as a `wolf_sound_variant` id.
    pub sound_variant: &'static str,
    pub is_wet: bool,
    pub is_shaking: bool,
    pub shake_anim: f32,
    pub shake_anim_o: f32,
}

impl Default for WolfExt {
    fn default() -> WolfExt {
        WolfExt {
            interested: false,
            collar: "red".to_string(),
            variant: "minecraft:pale",
            sound_variant: "minecraft:classic",
            is_wet: false,
            is_shaking: false,
            shake_anim: 0.0,
            shake_anim_o: 0.0,
        }
    }
}

impl MobExt for WolfExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &WolfExt {
    sim.mob_ext::<WolfExt>(i).expect("a wolf")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut WolfExt {
    sim.mob_ext_mut::<WolfExt>(i).expect("a wolf")
}

/// The wolf state of mob `uid`, if it is a wolf.
pub fn wolf_ext(sim: &Sim, uid: u64) -> Option<&WolfExt> {
    sim.index_of(uid).filter(|&i| sim.is_mob(i)).and_then(|i| sim.mob_ext::<WolfExt>(i))
}

/// The `wolf_sound_variant` registry in id order, as `Registry.getRandom` sees it.
pub(crate) const WOLF_SOUND_VARIANTS: [&str; 7] = [
    "minecraft:angry",
    "minecraft:big",
    "minecraft:classic",
    "minecraft:cute",
    "minecraft:grumpy",
    "minecraft:puglin",
    "minecraft:sad",
];

/// `minecraft:wolf`.
#[derive(Debug)]
pub struct Wolf;

/// `Wolf.PREY_SELECTOR`: sheep, rabbits and foxes.
fn prey(sim: &Sim, _me: Option<usize>, t: usize) -> bool {
    matches!(sim.living(t).id.as_str(), "minecraft:sheep" | "minecraft:rabbit" | "minecraft:fox")
}

/// `Turtle.BABY_ON_LAND_SELECTOR`.
pub(crate) fn baby_turtle_on_land(sim: &Sim, _me: Option<usize>, t: usize) -> bool {
    sim.is_mob(t) && sim.mob(t).is_baby() && !sim.is_in_water(t)
}

/// `this::isAngryAt`.
fn angry_at(sim: &Sim, me: Option<usize>, t: usize) -> bool {
    me.is_some_and(|me| sim.neutral_angry_at(me, t))
}

/// The dye color of a dye item (`DataComponents.DYE`), by its id.
pub(crate) fn dye_color(st: &Stack) -> Option<&str> {
    st.item.strip_prefix("minecraft:")?.strip_suffix("_dye")
}

/// `DyeColor.getMixedColor`: the color the crafting recipes make of the two dyes, else one of
/// them by a draw from the level's generator. The two-dye recipes are hard-coded from the
/// game's recipe data.
pub(crate) fn mixed_color(sim: &mut Sim, a: &str, b: &str) -> String {
    let mix = |x: &str, y: &str| a == x && b == y || a == y && b == x;
    let made = if mix("red", "white") {
        "pink"
    } else if mix("green", "white") {
        "lime"
    } else if mix("blue", "white") {
        "light_blue"
    } else if mix("black", "white") {
        "gray"
    } else if mix("gray", "white") {
        "light_gray"
    } else if mix("blue", "green") {
        "cyan"
    } else if mix("blue", "red") {
        "purple"
    } else if mix("red", "yellow") {
        "orange"
    } else if mix("purple", "pink") {
        "magenta"
    } else {
        // RANDOM: `level.getRandom().nextBoolean() ? dyeColor1 : dyeColor2`.
        return if sim.random.next_bool() { a } else { b }.to_string();
    };
    made.to_string()
}

/// An item's `DAMAGE` component.
pub(crate) fn item_damage(st: &Stack) -> i32 {
    match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => match m.get("minecraft:damage") {
            Some(Nbt::Int(n)) => *n,
            _ => 0,
        },
        _ => 0,
    }
}

/// `ItemStack.setDamageValue`.
pub(crate) fn set_item_damage(st: &mut Stack, damage: i32) {
    let mut comps = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => Default::default(),
    };
    if damage == 0 {
        comps.remove("minecraft:damage");
    } else {
        comps.insert("minecraft:damage".to_string(), Nbt::Int(damage));
    }
    st.components = if comps.is_empty() { None } else { Some(to_snbt(&Nbt::Compound(comps))) };
}

impl Sim {
    /// `Wolf.applyTamingSideEffects`: 40 health when tame, 8 when not.
    pub(crate) fn wolf_taming_side_effects(&mut self, i: usize) {
        let tame = self.is_tame(i);
        let l = self.living_mut(i);
        if tame {
            l.attributes.set_base("minecraft:max_health", 40.0);
            self.refresh_dirty_attributes(i);
            self.living_mut(i).set_health(40.0);
        } else {
            l.attributes.set_base("minecraft:max_health", 8.0);
            self.refresh_dirty_attributes(i);
        }
    }

    /// `Wolf.tryToTame`: one bone in three tames the wolf, which then sits.
    fn wolf_try_to_tame(&mut self, i: usize, player: usize) {
        // RANDOM: `this.random.nextInt(3) == 0`.
        if self.entities[i].random.next_int(3) == 0 {
            self.tamable_tame(i, player);
            self.wolf_taming_side_effects(i);
            self.mob_nav_stop(i);
            self.mob_set_target(i, None);
            self.tamable_set_ordered_to_sit(i, true);
        }
        // `broadcastEntityEvent(7 or 6)`: the client draws the heart or smoke particles.
    }

    /// `Wolf.canArmorAbsorb`: wolf armor on, and damage that does not bypass it.
    fn wolf_can_armor_absorb(&self, i: usize, src: &DamageSource) -> bool {
        self.living(i).item(Slot::Body).is_some_and(|s| s.item == "minecraft:wolf_armor")
            && !src.is("minecraft:bypasses_wolf_armor")
    }
}

impl MobKind for Wolf {
    /// `TamableAnimal.considersEntityAsAlly`: its owner (players have no teams here).
    fn considers_entity_as_ally(&self, sim: &Sim, i: usize, other: usize) -> bool {
        sim.tamable_is_owned_by(i, other)
    }

    /// `Wolf.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let g = &mut sim.mob_mut(i).goals;
        g.add(1, float);
        g.add(1, TamableAnimalPanicGoal::new(1.5, "minecraft:panic_environmental_causes"));
        g.add(2, SitWhenOrderedToGoal::new());
        g.add(3, WolfAvoidEntityGoal { base: AvoidEntityGoal::new(EntityFilter::Class("Llama"), 24.0, 1.5, 1.5) });
        g.add(4, LeapAtTargetGoal::new(0.4));
        g.add(5, MeleeAttackGoal::new(1.0, true));
        g.add(6, FollowOwnerGoal::new(1.0, 10.0, 2.0));
        g.add(7, BreedGoal::new(1.0));
        g.add(8, RandomStrollGoal::water_avoiding(1.0));
        g.add(9, BegGoal::new(8.0));
        g.add(10, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        g.add(10, RandomLookAroundGoal::new());
        let t = &mut sim.mob_mut(i).targets;
        t.add(1, OwnerHurtByTargetGoal::new());
        t.add(2, OwnerHurtTargetGoal::new());
        t.add(3, HurtByTargetGoal::new(vec![]).set_alert_others(vec![]));
        t.add(4, NearestAttackableTargetGoal::with(EntityFilter::Player, 10, true, false, Some(angry_at)));
        t.add(5, NonTameRandomTargetGoal::new(EntityFilter::Class("Animal"), false, Some(prey)));
        t.add(
            6,
            NonTameRandomTargetGoal::new(EntityFilter::Type("minecraft:turtle"), false, Some(baby_turtle_on_land)),
        );
        t.add(7, NearestAttackableTargetGoal::new(EntityFilter::Class("AbstractSkeleton"), false));
        t.add(8, ResetUniversalAngerTargetGoal::new(true));
    }

    /// The constructor: `setTame(false, false)` and powder snow avoided.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::PowderSnow, -1.0);
        m.set_malus(PathType::OnTopOfPowderSnow, -1.0);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(WolfExt::default()))
    }

    /// `Wolf.finalizeSpawn`: the variant for the place, then a sound variant, both from the
    /// level's generator, then `AgeableMob`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // A wolf of a pack takes the pack's variant.
        let v = match sim.group_data().map(|g| g.kind) {
            Some(GroupKind::Wolf(v)) => v,
            _ => {
                let p = sim.entities[i].block_pos();
                let v = sim.spawn_variant("minecraft:wolf_variant", p).unwrap_or("minecraft:pale");
                sim.start_group(GroupData::new(GroupKind::Wolf(v), None));
                v
            }
        };
        // RANDOM: `WolfSoundVariants.pickRandomSoundVariant`: `registry.getRandom(random)`, a
        // `nextInt(7)` over the sound variants in id order.
        let s = sim.random.next_int(7) as usize;
        let e = ext_mut(sim, i);
        e.variant = v;
        e.sound_variant = WOLF_SOUND_VARIANTS[s];
        sim.mob_finalize_spawn(i, reason);
    }

    /// `playAmbientSound` with `Wolf.getAmbientSound`: a growl when angry, else a draw between
    /// panting (or whining) and the plain sound.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if !sim.neutral_is_angry(i) {
            // RANDOM: `this.random.nextInt(3) == 0`.
            sim.entities[i].random.next_int(3);
        }
        sim.voice_pitch(i);
    }

    /// `Wolf.aiStep` after `super.aiStep()`: a wet wolf on the ground that is not going
    /// anywhere starts shaking; then `updatePersistentAnger(level, true)`.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let e = ext(sim, i);
        if e.is_wet && !e.is_shaking && sim.mob_nav_done(i) && sim.entities[i].on_ground {
            let e = ext_mut(sim, i);
            e.is_shaking = true;
            e.shake_anim = 0.0;
            e.shake_anim_o = 0.0;
        }
        sim.neutral_update_persistent_anger(i, true);
    }

    /// `Wolf.tick` after `super.tick()`: the wet wolf's shake, its sound and its drops of water.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.is_alive(i) {
            return;
        }
        // `interestedAngle` only turns the head on the client.
        if sim.is_in_water_or_rain(i) {
            let e = ext_mut(sim, i);
            e.is_wet = true;
            if e.is_shaking {
                // `cancelShake`, with entity event 56.
                e.is_shaking = false;
                e.shake_anim = 0.0;
                e.shake_anim_o = 0.0;
            }
            return;
        }
        if !ext(sim, i).is_shaking {
            return;
        }
        if ext(sim, i).shake_anim == 0.0 {
            // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F`, the
            // shake sound's pitch.
            let r = &mut sim.entities[i].random;
            r.next_float();
            r.next_float();
            sim.entity_event(i, GameEvent::EntityAction, None);
        }
        let e = ext_mut(sim, i);
        e.shake_anim_o = e.shake_anim;
        e.shake_anim += 0.05;
        if e.shake_anim_o >= 2.0 {
            e.is_wet = false;
            e.is_shaking = false;
            e.shake_anim_o = 0.0;
            e.shake_anim = 0.0;
        }
        let anim = e.shake_anim;
        if anim > 0.4 {
            let count = (sin(((anim - 0.4) * std::f32::consts::PI) as f64) * 7.0) as i32;
            for _ in 0..count {
                let r = &mut sim.entities[i].random;
                // RANDOM: `(this.random.nextFloat() * 2.0F - 1.0F) * this.getBbWidth() * 0.5F`
                // for x, then for z: a splash particle's place.
                r.next_float();
                r.next_float();
            }
        }
    }

    /// `Wolf.getMaxHeadXRot`: 20 while sitting.
    fn max_head_x_rot(&self, sim: &Sim, i: usize) -> f32 {
        if sim.mob(i).sitting { 20.0 } else { 40.0 }
    }

    /// `Wolf.hurtServer`: being hurt makes it stand.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        sim.tamable_set_ordered_to_sit(i, false);
        sim.living_hurt_server(i, src, amount)
    }

    /// `Wolf.actuallyHurt`: wolf armor takes the damage instead, wearing by its ceiling.
    fn replaces_actually_hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, damage: f32) -> bool {
        if !sim.wolf_can_armor_absorb(i, src) {
            return false;
        }
        let Some(mut st) = sim.living(i).item(Slot::Body).cloned() else { return false };
        let max = sim.p.data.item(&st.item).map_or(0, |it| it.max_damage);
        // `hurtAndBreak(Mth.ceil(damage), this, BODY)`: through its enchantments first.
        let at = sim.entities[i].pos;
        let change = if crate::mob::equipment::damageable(sim, &st) && damage.ceil() as i32 > 0 {
            sim.ench_durability_change(&st, damage.ceil() as i32, at)
        } else {
            0
        };
        if change == 0 {
            return true;
        }
        let d = (item_damage(&st) + change).min(max.max(0));
        if max > 0 && d >= max {
            sim.equipped_item_broken(i, Slot::Body, &st);
            sim.living_mut(i).equipment[Slot::Body as usize] = None;
        } else {
            set_item_damage(&mut st, d);
            sim.living_mut(i).equipment[Slot::Body as usize] = Some(st);
        }
        // The crack sound and scute particles when it cracks further draw nothing here.
        true
    }

    /// `Wolf.mobInteract`.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let st = sim.living(player).item(hand).cloned();
        let owned = sim.tamable_is_owned_by(i, player);
        if sim.is_tame(i) {
            if let Some(s) = &st
                && self.is_food(sim, s)
                && sim.living(i).health < sim.living(i).max_health()
            {
                sim.tamable_feed(i, player, hand, s, 2.0, 2.0);
                return true;
            }
            let dye = st.as_ref().is_some_and(|s| item_in_tag(sim, s, "minecraft:wolf_collar_dyes"));
            if !dye || !owned {
                let baby = sim.mob(i).is_baby();
                if let Some(s) = &st
                    && s.item == "minecraft:wolf_armor"
                    && sim.living(i).item(Slot::Body).is_none()
                    && owned
                    && !baby
                {
                    // `setItemSlotAndDropWhenKilled(BODY, copyWithCount(1))`.
                    sim.living_mut(i).equipment[Slot::Body as usize] = Some(Stack { count: 1, ..s.clone() });
                    sim.use_player_item(player, hand);
                    return true;
                }
                let armor = sim.living(i).item(Slot::Body).cloned();
                if let (Some(s), Some(mut a)) = (&st, armor)
                    && sim.mob(i).sitting
                    && owned
                    && item_damage(&a) > 0
                    && item_in_tag(sim, s, "minecraft:repairs_wolf_armor")
                {
                    // `itemStack.shrink(1)`, even in creative.
                    let l = sim.living_mut(player);
                    if let Some(h) = l.equipment[hand as usize].as_mut() {
                        h.count -= 1;
                        if h.count == 0 {
                            l.equipment[hand as usize] = None;
                        }
                    }
                    let max = sim.p.data.item(&a.item).map_or(0, |it| it.max_damage);
                    let unit = (max as f32 * 0.125) as i32;
                    let d = (item_damage(&a) - unit).max(0);
                    set_item_damage(&mut a, d);
                    sim.living_mut(i).equipment[Slot::Body as usize] = Some(a);
                    return true;
                }
                let used = sim.animal_mob_interact(i, player, hand);
                if !used && owned {
                    sim.tamable_set_ordered_to_sit(i, !sim.mob(i).ordered_to_sit);
                    sim.living_mut(i).jumping = false;
                    sim.mob_nav_stop(i);
                    sim.mob_set_target(i, None);
                    return true;
                }
                return used;
            }
            let color = st.as_ref().and_then(dye_color).map(str::to_string);
            if let Some(c) = color
                && c != ext(sim, i).collar
            {
                ext_mut(sim, i).collar = c;
                sim.use_player_item(player, hand);
                return true;
            }
        } else if st.as_ref().is_some_and(|s| s.item == "minecraft:bone") && !sim.neutral_is_angry(i) {
            sim.use_player_item(player, hand);
            sim.wolf_try_to_tame(i, player);
            return true;
        }
        sim.animal_mob_interact(i, player, hand)
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:wolf_food")
    }

    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.tamable_can_attack(i, target)
    }

    /// `Wolf.startPersistentAngerTimer`: `PERSISTENT_ANGER_TIME.sample(random)`.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `TimeUtil.rangeOfSeconds(20, 39).sample(this.random)`:
        // `nextInt(780 - 400 + 1) + 400`.
        let t = sim.entities[i].random.next_int_between(400, 780);
        sim.neutral_set_time_to_remain_angry(i, t as i64);
    }

    /// `Wolf.BABY_DIMENSIONS`.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.3, 0.425, 0.34375))
    }

    /// `Wolf.getBreedOffspring`: a new wolf taking either parent's variant, the owner and a
    /// mixed collar from a tame parent, and a sound variant drawn by this parent.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:wolf", at, &opts)?;
        let c = sim.index_of(uid)?;
        // RANDOM: `this.random.nextBoolean()`: this parent's variant, or the partner's.
        let v = if sim.entities[i].random.next_bool() { ext(sim, i).variant } else { ext(sim, partner).variant };
        ext_mut(sim, c).variant = v;
        if sim.is_tame(i) {
            sim.mob_mut(c).owner = sim.mob(i).owner;
            sim.wolf_taming_side_effects(c);
            let (a, b) = (ext(sim, i).collar.clone(), ext(sim, partner).collar.clone());
            let mixed = mixed_color(sim, &a, &b);
            ext_mut(sim, c).collar = mixed;
        }
        // RANDOM: `WolfSoundVariants.pickRandomSoundVariant(registryAccess, this.random)`:
        // `nextInt(7)` from this parent's generator.
        let s = sim.entities[i].random.next_int(7) as usize;
        ext_mut(sim, c).sound_variant = WOLF_SOUND_VARIANTS[s];
        Some(c)
    }

    /// `Wolf.setIsInterested`.
    fn set_interested(&self, sim: &mut Sim, i: usize, interested: bool) {
        ext_mut(sim, i).interested = interested;
    }

    /// `Wolf.canMate`: both tame, the partner not sitting, both in love.
    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        partner != i
            && sim.is_tame(i)
            && sim.is_mob(partner)
            && sim.living(partner).id == "minecraft:wolf"
            && sim.is_tame(partner)
            && !sim.mob(partner).sitting
            && sim.animal_in_love(i)
            && sim.animal_in_love(partner)
    }

    /// `Wolf.wantsToAttack`.
    fn wants_to_attack(&self, sim: &Sim, _i: usize, target: usize, owner: usize) -> bool {
        let id = sim.living(target).id.as_str();
        if matches!(id, "minecraft:creeper" | "minecraft:ghast" | "minecraft:armor_stand") {
            return false;
        }
        if id == "minecraft:wolf" {
            return !sim.is_tame(target) || sim.mob_owner(target) != Some(owner);
        }
        if sim.is_player(target) && sim.is_player(owner) {
            // `canHarmPlayer`: no teams in the simulator; PvP on.
            return true;
        }
        if sim.entity_is_class(target, "AbstractHorse") && sim.is_mob(target) && sim.mob(target).owner.is_some() {
            return false;
        }
        !(sim.entity_is_class(target, "TamableAnimal") && sim.is_tame(target))
    }
}

/// `Wolf.WolfAvoidEntityGoal`: an [`AvoidEntityGoal`] for llamas, which a wild wolf flees only
/// when the llama is strong enough by a draw, and which clears the wolf's target.
#[derive(Clone, Debug)]
pub struct WolfAvoidEntityGoal {
    pub base: AvoidEntityGoal,
}

impl Goal for WolfAvoidEntityGoal {
    goal_basics!("WolfAvoidEntityGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !self.base.can_use(sim, me) {
            return false;
        }
        let Some(j) = self.base.to_avoid.and_then(|u| sim.index_of(u)) else { return false };
        if !sim.entity_is_class(j, "Llama") || sim.is_tame(me) {
            return false;
        }
        // `avoidLlama`: `llama.getStrength() >= Wolf.this.random.nextInt(5)`.
        let strength = sim.mob_kind(j).llama_strength(sim, j);
        // RANDOM: `Wolf.this.random.nextInt(5)`.
        strength >= sim.entities[me].random.next_int(5)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_set_target(me, None);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_set_target(me, None);
        self.base.tick(sim, me);
    }
}
