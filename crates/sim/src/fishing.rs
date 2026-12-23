//! Fishing rods and their bobbers: `FishingRodItem` and `FishingHook`.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::Slot;
use crate::loot::LootParams;
use crate::placing::{cos, sin};
use crate::projectile::{add, scale, sub};
use crate::random::LegacyRandom;
use crate::actor::UseResult;
use crate::vibration::GameEvent;
use crate::world::Stack;
use rdk_core::Pos;

/// `FishingHook.FishHookState`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Flying,
    Hooked,
    Bobbing,
}

/// What a `FishingHook` keeps.
#[derive(Clone, Debug)]
pub struct Hook {
    state: State,
    biting: bool,
    out_of_water: i32,
    life: i32,
    nibble: i32,
    until_lured: i32,
    until_hooked: i32,
    fish_angle: f32,
    open_water: bool,
    /// `hookedIn`, by entity id.
    hooked: Option<u64>,
    /// Whether that is a dragon's part.
    in_part: bool,
    luck: i32,
    lure_speed: i32,
    /// `synchronizedRandom`, seeded with 0 until a fish pulls at it.
    synchronized: LegacyRandom,
}

impl Hook {
    pub(crate) fn new(luck: i32, lure_speed: i32) -> Hook {
        Hook {
            state: State::Flying,
            biting: false,
            out_of_water: 0,
            life: 0,
            nibble: 0,
            until_lured: 0,
            until_hooked: 0,
            fish_angle: 0.0,
            open_water: true,
            hooked: None,
            in_part: false,
            luck: luck.max(0),
            lure_speed: lure_speed.max(0),
            synchronized: LegacyRandom::new(0),
        }
    }

    /// `isOpenWaterFishing`.
    pub fn open_water(&self) -> bool {
        self.open_water
    }

    /// Whether a fish pulls at it, so that reeling in now catches something.
    pub fn biting(&self) -> bool {
        self.biting
    }

    /// `getHookedIn`: the id of the entity it caught.
    pub fn hooked(&self) -> Option<u64> {
        self.hooked
    }
}

/// `FishingHook.OpenWaterType`.
#[derive(Clone, Copy, PartialEq)]
enum Water {
    Above,
    Inside,
    Invalid,
}

const ROD: &str = "minecraft:fishing_rod";

/// `Mth.nextInt`, both ends included.
fn next_int(r: &mut LegacyRandom, min: i32, max: i32) -> i32 {
    r.next_int(max - min + 1) + min
}

/// `Mth.nextFloat`.
fn next_float(r: &mut LegacyRandom, min: f32, max: f32) -> f32 {
    r.next_float() * (max - min) + min
}

impl Sim {
    fn hook(&self, i: usize) -> &Hook {
        match &self.entities[i].kind {
            EntityKind::FishingBobber(h) => h,
            _ => unreachable!("not a fishing bobber"),
        }
    }

    fn hook_mut(&mut self, i: usize) -> &mut Hook {
        match &mut self.entities[i].kind {
            EntityKind::FishingBobber(h) => h,
            _ => unreachable!("not a fishing bobber"),
        }
    }

    /// `Player.fishing`: the bobber player `i` has out.
    pub(crate) fn fishing(&self, i: usize) -> Option<usize> {
        let uid = self.entities[i].uid;
        self.entities
            .iter()
            .position(|e| e.alive && e.owner == Some(uid) && matches!(e.kind, EntityKind::FishingBobber(_)))
    }

    /// `FishingRodItem.use`: casts the bobber, or reels it in.
    pub(crate) fn use_fishing_rod(&mut self, i: usize, hand: Slot, rod: &Stack) -> UseResult {
        if let Some(hook) = self.fishing(i) {
            let damage = self.retrieve_hook(hook, i, rod);
            if !self.is_creative(i) {
                self.mob_hurt_equipment(i, hand, damage);
            }
            // RANDOM: 0.4F / (level.getRandom().nextFloat() * 0.4F + 0.8F), the pitch.
            self.random.next_float();
            self.entity_event(i, GameEvent::ItemInteractFinish, None);
        } else {
            // RANDOM: 0.4F / (level.getRandom().nextFloat() * 0.4F + 0.8F), the pitch.
            self.random.next_float();
            let lure = (self.ench_fishing(rod, "minecraft:fishing_time_reduction", i).max(0.0) * 20.0) as i32;
            let luck = self.ench_fishing(rod, "minecraft:fishing_luck_bonus", i) as i32;
            let k = self.new_fishing_hook(i, luck, lure);
            self.ench_projectile_spawned(rod, k);
            self.award_used(i, &rod.item);
            self.entity_event(i, GameEvent::ItemInteractStart, None);
        }
        UseResult::Success
    }

    /// `new FishingHook(player, level, luck, lureSpeed)`: 0.3 before the player's eyes, thrown
    /// where it looks.
    fn new_fishing_hook(&mut self, i: usize, luck: i32, lure_speed: i32) -> usize {
        const RAD: f32 = std::f32::consts::PI / 180.0;
        const PI: f32 = std::f32::consts::PI;
        let (x_rot, y_rot) = (self.living(i).x_rot, self.living(i).y_rot);
        let (y_cos, y_sin) = (cos((-y_rot * RAD - PI) as f64), sin((-y_rot * RAD - PI) as f64));
        let (x_cos, x_sin) = (-cos((-x_rot * RAD) as f64), sin((-x_rot * RAD) as f64));
        let p = self.entities[i].pos;
        let at = [p[0] - y_sin as f64 * 0.3, self.eye_y(i), p[2] - y_cos as f64 * 0.3];
        let toward = [-y_sin as f64, (-(x_sin / x_cos)).clamp(-5.0, 5.0) as f64, -y_cos as f64];
        let k = self.add_entity(EntityKind::FishingBobber(Hook::new(luck, lure_speed)), at, [0.0; 3]);
        self.set_projectile_owner(k, Some(i));
        let dist = crate::entity::len_sqr(toward).sqrt();
        let r = &mut self.entities[k].random;
        // RANDOM: `0.6 / dist + this.random.triangle(0.5, 0.0103365)` for each axis.
        let vel = toward.map(|v| v * (0.6 / dist + r.triangle(0.5, 0.0103365)));
        self.entities[k].vel = vel;
        self.entities[k].rot = crate::projectile::movement_rotation(vel);
        let here = self.entities[k].block_pos();
        self.chance(here, "a fishing bobber is thrown at a speed drawn by chance");
        k
    }

    /// `FishingHook.tick`.
    pub(crate) fn bobber_tick(&mut self, i: usize) {
        self.projectile_base_tick(i);
        let Some(owner) = self.projectile_owner(i).filter(|&o| self.is_player(o)) else {
            self.entities[i].alive = false;
            return;
        };
        if self.should_stop_fishing(i, owner) {
            return;
        }
        if self.entities[i].on_ground {
            self.hook_mut(i).life += 1;
            if self.hook(i).life >= 1200 {
                self.entities[i].alive = false;
                return;
            }
        } else {
            self.hook_mut(i).life = 0;
        }
        let pos = self.entities[i].block_pos();
        let water = self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        let height = if water { self.fluid_height(pos) } else { 0.0 };
        let in_water = height > 0.0;
        match self.hook(i).state {
            State::Flying => {
                if self.hook(i).hooked.is_some() {
                    self.entities[i].vel = [0.0; 3];
                    self.hook_mut(i).state = State::Hooked;
                    return;
                }
                if in_water {
                    let v = self.entities[i].vel;
                    self.entities[i].vel = [v[0] * 0.3, v[1] * 0.2, v[2] * 0.3];
                    self.hook_mut(i).state = State::Bobbing;
                    return;
                }
                // `checkCollision`.
                let hit = self.hit_on_move_vector(i);
                self.hit_target_or_deflect(i, hit);
            }
            State::Hooked => {
                if let Some(uid) = self.hook(i).hooked {
                    // `canInteractWithLevel`, which a part always can.
                    let able = |&(j, k): &(usize, Option<usize>)| k.is_some() || self.is_alive(j) && !self.is_spectator(j);
                    match self.entity_or_part(uid).filter(able) {
                        Some((j, part)) => {
                            let p = self.spot_of(j, part);
                            let y = self.y_of(j, part, 0.8);
                            self.set_entity_pos(i, [p[0], y, p[2]]);
                        }
                        // A part is not removed with its dragon, and stays where it was.
                        None if self.hook(i).in_part => {}
                        None => {
                            let h = self.hook_mut(i);
                            h.hooked = None;
                            h.state = State::Flying;
                        }
                    }
                }
                return;
            }
            State::Bobbing => self.bob(i, pos, height, in_water),
        }
        if !water && !self.entities[i].on_ground && self.hook(i).hooked.is_none() {
            self.entities[i].vel[1] -= 0.03f32 as f64;
        }
        let vel = self.entities[i].vel;
        self.entity_move(i, vel);
        self.apply_block_effects(i);
        self.update_rotation(i);
        let e = &mut self.entities[i];
        if matches!(&e.kind, EntityKind::FishingBobber(h) if h.state == State::Flying) && (e.on_ground || e.horizontal_collision) {
            e.vel = [0.0; 3];
        }
        e.vel = scale(e.vel, 0.92);
    }

    /// `FishingHook.tick` while it bobs: it is drawn to the surface, and waits for a fish.
    fn bob(&mut self, i: usize, pos: Pos, height: f32, in_water: bool) {
        let v = self.entities[i].vel;
        let mut force = self.entities[i].pos[1] + v[1] - pos.y as f64 - height as f64;
        if force.abs() < 0.01 {
            // `Math.signum`, which is 0 for 0.
            force += if force == 0.0 { 0.0 } else { force.signum() * 0.1 };
        }
        // RANDOM: `force * this.random.nextFloat() * 0.2`.
        let f = self.entities[i].random.next_float();
        self.entities[i].vel = [v[0] * 0.9, v[1] - force * f as f64 * 0.2, v[2] * 0.9];
        let h = self.hook(i);
        let open = if h.nibble <= 0 && h.until_hooked <= 0 {
            true
        } else {
            h.open_water && h.out_of_water < 10 && self.calculate_open_water(pos)
        };
        let h = self.hook_mut(i);
        h.open_water = open;
        if !in_water {
            h.out_of_water = (h.out_of_water + 1).min(10);
            return;
        }
        h.out_of_water = (h.out_of_water - 1).max(0);
        if h.biting {
            // RANDOM: `-0.1 * synchronizedRandom.nextFloat() * synchronizedRandom.nextFloat()`,
            // the generator seeded anew first.
            let mut r = self.synchronized_random(i);
            let (a, b) = (r.next_float() as f64, r.next_float() as f64);
            self.hook_mut(i).synchronized = r;
            self.entities[i].vel[1] += -0.1 * a * b;
        }
        self.catching_fish(i, pos);
    }

    /// `FishingHook.shouldStopFishing`: the bobber goes when its player holds no rod or is over
    /// 32 blocks off.
    fn should_stop_fishing(&mut self, i: usize, owner: usize) -> bool {
        let rod = [Slot::MainHand, Slot::OffHand].iter().any(|&h| self.living(owner).item(h).is_some_and(|s| s.item == ROD));
        let near = crate::projectile::dist_sqr(self.entities[i].pos, self.entities[owner].pos) <= 1024.0;
        if self.is_alive(owner) && !self.is_spectator(owner) && rod && near {
            return false;
        }
        self.entities[i].alive = false;
        true
    }

    /// `FishingHook.catchingFish`: a wait of 5 to 30 seconds less the lure's, then 1 to 4 for the
    /// fish to swim up, then 1 to 2 in which it bites. Rain hurries it, a roof slows it.
    fn catching_fish(&mut self, i: usize, pos: Pos) {
        let mut r = self.entities[i].random.clone();
        let mut h = self.hook(i).clone();
        let above = pos.above();
        let mut speed = 1;
        if r.next_float() < 0.25 && self.is_raining_at(above) {
            speed += 1;
        }
        if r.next_float() < 0.5 && !self.can_see_sky(above) {
            speed -= 1;
        }
        let [x, y, z] = self.entities[i].pos;
        let surface = y.floor() as f32 + 1.0;
        let is_water = |x: f64, z: f64| {
            let p = Pos::new(x.floor() as i32, (surface - 1.0).floor() as i32, z.floor() as i32);
            self.fluid_at(p).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
        };
        const RAD: f32 = std::f32::consts::PI / 180.0;
        let mut bite = None;
        if h.nibble > 0 {
            h.nibble -= 1;
            if h.nibble <= 0 {
                h.until_lured = 0;
                h.until_hooked = 0;
                h.biting = false;
            }
        } else if h.until_hooked > 0 {
            h.until_hooked -= speed;
            if h.until_hooked > 0 {
                h.fish_angle += r.triangle(0.0, 9.188) as f32;
                let a = (h.fish_angle * RAD) as f64;
                let d = |v: f32| (v * h.until_hooked as f32 * 0.1) as f64;
                if is_water(x + d(sin(a)), z + d(cos(a))) {
                    // RANDOM: `this.random.nextFloat() < 0.15F` shows a bubble.
                    r.next_float();
                }
            } else {
                // RANDOM: `1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.4F`,
                // the splash's pitch.
                r.next_float();
                r.next_float();
                h.nibble = next_int(&mut r, 20, 40);
                if !h.biting {
                    h.biting = true;
                    // `onSyncedDataUpdated`: the bobber is pulled under.
                    bite = Some((-0.4f32 * next_float(&mut h.synchronized, 0.6, 1.0)) as f64);
                }
            }
        } else if h.until_lured > 0 {
            h.until_lured -= speed;
            let mut tease = 0.15f32;
            if h.until_lured < 20 {
                tease += (20 - h.until_lured) as f32 * 0.05;
            } else if h.until_lured < 40 {
                tease += (40 - h.until_lured) as f32 * 0.02;
            } else if h.until_lured < 60 {
                tease += (60 - h.until_lured) as f32 * 0.01;
            }
            if r.next_float() < tease {
                let a = (next_float(&mut r, 0.0, 360.0) * RAD) as f64;
                let dist = next_float(&mut r, 25.0, 60.0);
                if is_water(x + (sin(a) * dist) as f64 * 0.1, z + (cos(a) * dist) as f64 * 0.1) {
                    // RANDOM: `2 + this.random.nextInt(2)` splash particles.
                    r.next_int(2);
                }
            }
            if h.until_lured <= 0 {
                h.fish_angle = next_float(&mut r, 0.0, 360.0);
                h.until_hooked = next_int(&mut r, 20, 80);
            }
        } else {
            h.until_lured = next_int(&mut r, 100, 600) - h.lure_speed;
            self.chance(pos, "a fish bites after a time drawn by chance");
        }
        if let Some(y) = bite {
            self.entities[i].vel[1] = y;
        }
        self.entities[i].random = r;
        *self.hook_mut(i) = h;
    }

    /// `FishingHook.calculateOpenWater`: five by five blocks of still water from one below the
    /// bobber up, and only air and lily pads over it, to two above.
    fn calculate_open_water(&self, pos: Pos) -> bool {
        let mut previous = Water::Invalid;
        for y in -1..=2 {
            let layer = self.open_water_layer(pos, y);
            match layer {
                Water::Above if previous == Water::Invalid => return false,
                Water::Inside if previous == Water::Above => return false,
                Water::Invalid => return false,
                _ => {}
            }
            previous = layer;
        }
        true
    }

    fn open_water_layer(&self, pos: Pos, y: i32) -> Water {
        let mut layer = None;
        for z in -2..=2 {
            for x in -2..=2 {
                let p = Pos::new(pos.x + x, pos.y + y, pos.z + z);
                let s = self.get(p);
                let one = if self.is_air(s) || self.p.info(s).id == "minecraft:lily_pad" {
                    Water::Above
                } else if self.fluid_at(p).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water && f.source)
                    && self.collision_boxes(s, p, &crate::projectile::empty_ctx()).is_empty()
                {
                    Water::Inside
                } else {
                    Water::Invalid
                };
                if *layer.get_or_insert(one) != one {
                    return Water::Invalid;
                }
            }
        }
        layer.unwrap_or(Water::Invalid)
    }

    /// `FishingHook.setHookedEntity`, when it hits one.
    pub(crate) fn hook_entity(&mut self, i: usize, j: usize) {
        let part = self.struck_part(j).map(|p| p.id);
        let uid = self.entities[j].uid;
        let h = self.hook_mut(i);
        (h.hooked, h.in_part) = (Some(part.unwrap_or(uid)), part.is_some());
    }

    /// `FishingHook.retrieve`: pulls what it hooked, or lands what bites, and the bobber goes.
    /// Returns the damage to the rod.
    fn retrieve_hook(&mut self, i: usize, owner: usize, rod: &Stack) -> i32 {
        if self.should_stop_fishing(i, owner) {
            return 0;
        }
        let here = self.entities[i].pos;
        let to = sub(self.entities[owner].pos, here);
        let mut damage = 0;
        if let Some(uid) = self.hook(i).hooked {
            damage = 5;
            if let Some(j) = self.index_of(uid) {
                if matches!(self.entities[j].kind, EntityKind::Item { .. }) {
                    damage = 3;
                }
                // `pullEntity`; a dragon's part does not go by its own speed.
                if self.can_simulate_movement(j) {
                    self.entities[j].vel = add(self.entities[j].vel, scale(to, 0.1));
                }
            }
        } else if self.hook(i).nibble > 0 {
            let mut params = LootParams::origin(self.entities[i].block_pos());
            params.at = Some(here);
            params.tool = Some(rod.clone());
            params.this = Some(i);
            params.luck = self.hook(i).luck as f32 + self.living(owner).attributes.value("minecraft:luck") as f32;
            for stack in self.loot_table("minecraft:gameplay/fishing", &params) {
                let fish = self.p.data.item(&stack.item).is_some_and(|it| it.has_tag("minecraft:fishes"));
                let k = self.spawn_item(here, stack, 0);
                let up = crate::entity::len_sqr(to).sqrt().sqrt() * 0.08;
                self.entities[k].vel = [to[0] * 0.1, to[1] * 0.1 + up, to[2] * 0.1];
                // RANDOM: `this.random.nextInt(6) + 1` experience.
                let value = self.entities[i].random.next_int(6) + 1;
                let p = self.entities[owner].pos;
                self.new_orb([p[0], p[1] + 0.5, p[2] + 0.5], [0.0; 3], value);
                if fish {
                    self.award_custom(owner, "fish_caught", 1);
                }
            }
            damage = 1;
        }
        if self.entities[i].on_ground {
            damage = 2;
        }
        self.entities[i].alive = false;
        damage
    }

    /// The bobber player `uid` has out, by its entity id, and what it keeps.
    pub fn fishing_hook(&self, uid: u64) -> Option<(u64, &Hook)> {
        let k = self.fishing(self.index_of(uid)?)?;
        Some((self.entities[k].uid, self.hook(k)))
    }

    /// `FoodOnAStickItem.use`: a carrot or a warped fungus on a stick makes the pig or strider
    /// the player rides hurry, and wears; worn out it is a fishing rod.
    pub(crate) fn use_food_on_a_stick(&mut self, i: usize, hand: Slot, held: &Stack) -> UseResult {
        let steered = self.entities[i].vehicle.and_then(|u| self.index_of(u));
        let steered = steered.filter(|&v| self.is_mob(v) && self.mob_kind(v).controlling_player(self, v) == Some(i));
        let (boosted, wear) = match steered.map(|v| (self.entities[v].uid, held.item.as_str(), self.living(v).id.as_str())) {
            Some((uid, "minecraft:carrot_on_a_stick", "minecraft:pig")) => (self.pig_boost(uid), 7),
            Some((uid, "minecraft:warped_fungus_on_a_stick", "minecraft:strider")) => (self.strider_boost(uid), 1),
            _ => (false, 0),
        };
        if !boosted {
            // Only a use that does nothing counts.
            self.award_used(i, &held.item);
            return UseResult::Pass;
        }
        if !self.is_creative(i) {
            self.mob_hurt_equipment(i, hand, wear);
            if self.living(i).item(hand).is_none() {
                // `hurtAndConvertOnBreak`: a rod with the stick's components, but no wear.
                let mut rod = Stack { item: ROD.to_string(), count: 1, ..held.clone() };
                self.set_damage_value(&mut rod, 0);
                self.living_mut(i).equipment[hand as usize] = Some(rod);
            }
        }
        UseResult::Success
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_drawn_with_both_ends_included() {
        let mut r = LegacyRandom::new(7);
        let drawn: Vec<i32> = (0..2000).map(|_| next_int(&mut r, 20, 40)).collect();
        assert_eq!((drawn.iter().min(), drawn.iter().max()), (Some(&20), Some(&40)));
    }
}
