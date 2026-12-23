//! `SulfurCube`: a harmless cube mob that follows players holding what it can swallow, hops
//! after such items on the ground, and splits into two babies when it dies. A swallowed block
//! (its body item) stops its controls and goals and gives it its archetype's physics: how far
//! hits throw it, how it bounces, slides and floats, what it burns and whether it explodes.
//!
//! The archetypes are those of the game data, each picked by its own items. Game data without them
//! gets the game's own (`SulfurCubeArchetypes.bootstrap`), picked by its item tags, with a note;
//! game data without those tags too is noted, never guessed at.

use super::cube::{CubeExt, CubeType};
use crate::Sim;
use crate::enchant::{Cx, InUse};
use crate::goal_basics;
use crate::living::{DamageSource, Modifier, Operation as ModifierOp, Slot};
use crate::mob::control::{LookKind, MoveKind, Operation};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{TemptGoal, TemptNav, item_in_tag};
use crate::mob::util::dist_sqr;
use crate::mob::{MobExt, MobKind, SpawnReason};
use crate::entity::EntityKind;
use crate::placing::{cos, sin};
use crate::projectile::normalize;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, to_snbt};
use serde_json::Value;

/// `SulfurCubeArchetype.ExplosionData`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplosionData {
    pub power: i32,
    pub causes_fire: bool,
    pub fuse: i32,
}

/// `SulfurCubeArchetype.ContactDamage`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContactDamage {
    pub kind: &'static str,
    /// The `FloatProvider` as its codec writes it: a number when it is the same each time.
    pub amount: Value,
    pub attribute_to_source: bool,
}

/// What a `SulfurCubeArchetype` gives a cube.
#[derive(Debug)]
struct Gifts {
    /// Its id in the registry.
    id: String,
    /// `attributeModifiers`: the attribute, and the modifier on it.
    modifiers: Vec<(String, Modifier)>,
    buoyant: bool,
    explosion: Option<ExplosionData>,
    contact: Option<ContactDamage>,
    /// `KnockbackModifiers`: across and up.
    knockback: (f32, f32),
    /// `SoundSettings.pushSoundImpulseThreshold` and `pushSoundCooldown`.
    push_sound: (f32, f32),
    /// `locationBasedEffects`, each a `ConditionalEffect` as its codec writes it.
    location_effects: Vec<Value>,
}

impl Gifts {
    /// `SulfurCubeArchetype.DIRECT_CODEC`, from what it writes.
    fn read(id: &str, v: &Value) -> Gifts {
        let float = |v: Option<&Value>, k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let flag = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let int = |v: &Value, k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0) as i32;
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let modifiers = v.get("attribute_modifiers").and_then(Value::as_array).into_iter().flatten().map(|m| {
            let amount = m.get("amount").and_then(Value::as_f64).unwrap_or(0.0);
            (text(m, "attribute"), Modifier { id: text(m, "id"), amount, op: ModifierOp::parse(&text(m, "operation")) })
        });
        let (knockback, sound) = (v.get("knockback_modifiers"), v.get("sound_settings"));
        Gifts {
            id: id.to_string(),
            modifiers: modifiers.collect(),
            buoyant: flag(v, "buoyant"),
            explosion: v.get("explosion").map(|e| ExplosionData {
                power: int(e, "power"),
                causes_fire: flag(e, "causes_fire"),
                fuse: int(e, "fuse"),
            }),
            contact: v.get("contact_damage").map(|d| ContactDamage {
                kind: crate::enchant::intern(&text(d, "damage_type")),
                amount: d.get("amount").cloned().unwrap_or_default(),
                attribute_to_source: flag(d, "attribute_to_source"),
            }),
            knockback: (float(knockback, "horizontal_power"), float(knockback, "vertical_power")),
            push_sound: (float(sound, "push_sound_impulse_threshold"), float(sound, "push_sound_cooldown")),
            location_effects: v.get("location_based_effects").and_then(Value::as_array).cloned().unwrap_or_default(),
        }
    }
}

/// One of the game's own archetypes, picked by the items of `#sulfur_cube_archetype/<name>`.
#[derive(Debug)]
struct Archetype {
    name: &'static str,
    /// `archetype(speed, bounce, friction, drag)`, its attribute modifiers.
    speed: f32,
    bounce: f32,
    friction: f32,
    drag: f32,
    buoyant: bool,
    explosion: Option<ExplosionData>,
    /// The damage type and amount of its `ContactDamage`, never blamed on the cube itself.
    contact: Option<(&'static str, f32)>,
    knockback: (f32, f32),
    push_sound: (f32, f32),
}

const fn archetype(
    name: &'static str,
    [speed, bounce, friction, drag]: [f32; 4],
    buoyant: bool,
    knockback: (f32, f32),
    push_sound: (f32, f32),
) -> Archetype {
    Archetype { name, speed, bounce, friction, drag, buoyant, explosion: None, contact: None, knockback, push_sound }
}

/// The archetype whose cube freezes the water it slides over.
const COLD: &str = "cold";

/// The `ReplaceDisk` of `cold`, as its codec writes it: on the ground and riding nothing, the
/// cube turns still water below air within 3 blocks to frosted ice.
const FREEZES_WATER: &str = r#"{
    "effect": {
        "type": "minecraft:replace_disk",
        "block_state": { "id": "minecraft:frosted_ice", "properties": { "age": "0" } },
        "height": 1.0,
        "offset": [0, -1, 0],
        "predicate": {
            "type": "minecraft:all_of",
            "predicates": [
                { "type": "minecraft:matching_block_tag", "offset": [0, 1, 0], "tag": "minecraft:air" },
                { "type": "minecraft:matching_blocks", "blocks": "minecraft:water" },
                { "type": "minecraft:matching_fluids", "fluids": "minecraft:water", "state": { "source": "true" } },
                { "type": "minecraft:unobstructed" }
            ]
        },
        "radius": 3.0,
        "trigger_game_event": "minecraft:block_place"
    },
    "requirements": {
        "type": "minecraft:all_of",
        "terms": [
            {
                "type": "minecraft:entity_properties",
                "entity": "this",
                "predicate": { "minecraft:flags": { "is_on_ground": true } }
            },
            {
                "type": "minecraft:inverted",
                "term": { "type": "minecraft:entity_properties", "entity": "this", "predicate": { "minecraft:vehicle": {} } }
            }
        ]
    }
}"#;

/// `SulfurCubeArchetypes.bootstrap`. No item is in the tags of two.
const ARCHETYPES: [Archetype; 13] = [
    archetype("regular", [1.0, 0.5, 0.3, 0.1], true, (0.4125, 0.09), (0.2, 0.5)),
    archetype("bouncy", [2.0, 0.9, 0.3, 0.01], true, (0.4125, 0.105), (0.3, 0.7)),
    archetype("slow_bouncy", [-0.4, 0.6, 0.3, 0.05], false, (0.4125, 0.24), (0.05, 0.5)),
    archetype("slow_flat", [-0.5, 0.4, 0.4, 0.1], false, (0.4125, 0.105), (0.03, 0.9)),
    archetype("fast_flat", [1.0, 0.5, 0.2, 0.01], false, (0.9125, 0.09), (0.03, 0.9)),
    archetype("light", [1.0, 1.0, 0.3, 1.8], true, (0.4125, 0.18), (0.2, 0.7)),
    archetype("fast_sliding", [-0.5, 0.1, 0.05, 0.01], false, (0.6625, 0.09), (0.05, 1.0)),
    archetype(COLD, [-0.5, 0.1, 0.05, 0.01], false, (0.6625, 0.09), (0.05, 1.0)),
    archetype("slow_sliding", [-0.8, 0.1, 0.05, 0.01], false, (0.4125, 0.09), (0.02, 1.0)),
    archetype("sticky", [2.0, 0.0, 2.0, 0.01], false, (0.4125, 0.09), (0.05, 0.5)),
    archetype("high_resistance", [-0.7, 0.2, 1.0, 0.01], false, (0.4125, 0.09), (0.03, 0.7)),
    Archetype {
        explosion: Some(ExplosionData { power: 3, causes_fire: false, fuse: 120 }),
        ..archetype("explosive", [1.0, 0.5, 0.3, 0.3], true, (0.4125, 0.09), (0.1, 0.7))
    },
    Archetype {
        contact: Some(("minecraft:sulfur_cube_hot", 1.0)),
        ..archetype("hot", [1.0, 0.5, 0.3, 0.1], true, (0.4125, 0.09), (0.2, 0.7))
    },
];

/// `DEFAULT_KNOCKBACK_MODIFIERS` and `DEFAULT_SOUND_SETTINGS`' push sound.
const DEFAULT_KNOCKBACK: (f32, f32) = (0.33, 0.06);
const DEFAULT_PUSH_SOUND: (f32, f32) = (0.2, 0.5);

/// The item tag prefix of the archetypes.
const ARCHETYPE_TAG: &str = "minecraft:sulfur_cube_archetype/";

impl Archetype {
    /// `AttributeEntry.add` and `multiply`: the attribute, and the modifier on it.
    fn modifiers(&self) -> [(&'static str, Modifier); 5] {
        let add = |attr: &'static str, amount: f32| {
            let id = format!("minecraft:{}_add_{}", self.name, attr.trim_start_matches("minecraft:"));
            (attr, Modifier { id, amount: amount as f64, op: ModifierOp::AddValue })
        };
        let mul = |attr: &'static str, amount: f32| {
            let id = format!("minecraft:{}_mul_{}", self.name, attr.trim_start_matches("minecraft:"));
            (attr, Modifier { id, amount: amount as f64 - 1.0, op: ModifierOp::AddMultipliedTotal })
        };
        [
            add("minecraft:knockback_resistance", -self.speed),
            add("minecraft:explosion_knockback_resistance", -self.speed),
            add("minecraft:bounciness", self.bounce),
            mul("minecraft:friction_modifier", self.friction),
            mul("minecraft:air_drag_modifier", self.drag),
        ]
    }

    fn gifts(&self) -> Gifts {
        Gifts {
            id: format!("minecraft:{}", self.name),
            modifiers: self.modifiers().into_iter().map(|(attr, m)| (attr.to_string(), m)).collect(),
            buoyant: self.buoyant,
            explosion: self.explosion,
            contact: self.contact.map(|(kind, amount)| ContactDamage {
                kind,
                amount: Value::from(amount),
                attribute_to_source: false,
            }),
            knockback: self.knockback,
            push_sound: self.push_sound,
            location_effects: if self.name == COLD {
                vec![serde_json::from_str(FREEZES_WATER).expect("the effect is JSON")]
            } else {
                Vec::new()
            },
        }
    }
}

/// `SulfurCube`'s own fields.
#[derive(Clone, Debug)]
pub struct SulfurState {
    pub pickup_timer: i32,
    pub push_sound_cooldown: i32,
    /// `fuse`: -1 when not primed. Only an explosive archetype primes it.
    pub fuse: i32,
    /// `FROM_BUCKET`.
    pub from_bucket: bool,
    /// What the swallowed block's archetype gives: `floatsInLiquids`, `explosionData`,
    /// `contactDamages`, `knockbackModifier` and the push sound's threshold and cooldown.
    pub floats: bool,
    pub explosion: Option<ExplosionData>,
    pub contact: Vec<ContactDamage>,
    pub knockback: (f32, f32),
    pub push_sound: (f32, f32),
    /// `activeLocationDependentEffects`: the location effects that are on.
    pub active_effects: Vec<Value>,
}

impl Default for SulfurState {
    fn default() -> SulfurState {
        SulfurState {
            pickup_timer: 0,
            push_sound_cooldown: 0,
            fuse: -1,
            from_bucket: false,
            floats: false,
            explosion: None,
            contact: Vec::new(),
            knockback: DEFAULT_KNOCKBACK,
            push_sound: DEFAULT_PUSH_SOUND,
            active_effects: Vec::new(),
        }
    }
}

/// `minecraft:sulfur_cube`.
#[derive(Debug)]
pub struct SulfurCube;

impl Sim {
    /// `SulfurCube.hasBodyItem`.
    fn sulfur_has_body_item(&self, i: usize) -> bool {
        self.living(i).item(Slot::Body).is_some_and(|s| s.count > 0)
    }

    /// `getAttachments().getAverage(EntityAttachment.PASSENGER)`: the top of its box.
    fn sulfur_passenger_offset(&self, i: usize) -> [f64; 3] {
        let b = self.entities[i].aabb();
        let p = self.entities[i].pos;
        [p[0], p[1] + (b[4] - b[1]), p[2]]
    }

    /// `SulfurCube.equipItem`: a grown cube that is not primed swallows one of `held`, spitting out the block it
    /// had unless that is the same item; the new one drops for sure when it dies and keeps
    /// it from despawning. Returns whether it swallowed.
    pub(crate) fn sulfur_cube_equip_item(&mut self, i: usize, held: &Stack) -> bool {
        if self.living(i).is_baby() || self.sulfur_is_primed(i) {
            return false;
        }
        if self.sulfur_has_body_item(i) {
            let swallowed = self.living(i).item(Slot::Body).cloned().expect("a body item");
            if swallowed.item == held.item {
                return false;
            }
            // `spawnAtLocation(level, body item, passenger offset)`.
            let at = self.sulfur_passenger_offset(i);
            self.spawn_item(at, swallowed, 10);
        }
        let before = self.living(i).item(Slot::Body).cloned();
        self.sulfur_set_content(i, Stack { count: 1, ..held.clone() });
        // A block in place of another changes it at once; the next tick's equipment check does
        // the same again.
        if before.is_some() {
            SulfurCube.body_item_changed(self, i, before.as_ref());
        }
        true
    }

    /// `setItemSlotAndDropWhenKilled(BODY, stack)`.
    fn sulfur_set_content(&mut self, i: usize, stack: Stack) {
        self.mob_set_item_slot(i, Slot::Body, Some(stack));
        self.mob_set_guaranteed_drop(i, Slot::Body);
        self.mob_mut(i).persistent = true;
    }

    /// Runs `effects`, each a `ConditionalEffect` of a location-based effect at level 1: one turns
    /// on (and acts, each time) while its requirements hold, and off when they stop holding.
    fn sulfur_location_effects(&mut self, i: usize, effects: &[Value]) {
        for conditional in effects {
            let effect = &conditional["effect"];
            let active = self.cube(i).sulfur.active_effects.contains(effect);
            let at = self.entities[i].pos;
            let cx = Cx { level: 1, this: Some(i), origin: at, active: Some(active), ..Default::default() };
            if conditional.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                self.ench_location_on(effect, 1, &mut InUse::slot(i, Slot::Body), i, at, !active);
                if !active {
                    self.cube_mut(i).sulfur.active_effects.push(effect.clone());
                }
            } else if active {
                self.ench_location_off(effect, 1, Slot::Body, i);
                self.cube_mut(i).sulfur.active_effects.retain(|e| e != effect);
            }
        }
    }

    /// `matchingArchetypes`: those whose items hold the block, in the registry's order.
    fn sulfur_archetypes(&self, stack: Option<&Stack>) -> Vec<Gifts> {
        let dumped = &self.p.data.sulfur_cube_archetypes;
        if !dumped.is_empty() {
            let holds = |v: &Value| stack.is_some_and(|st| v.get("items").is_some_and(|items| self.stack_is(st, items)));
            return dumped.iter().filter(|(_, v)| holds(v)).map(|(id, v)| Gifts::read(id, v)).collect();
        }
        let Some(item) = stack.and_then(|s| self.p.data.item(&s.item)) else { return Vec::new() };
        ARCHETYPES
            .iter()
            .filter(|a| item.tags.iter().any(|t| t.strip_prefix(ARCHETYPE_TAG) == Some(a.name)))
            .map(Archetype::gifts)
            .collect()
    }

    /// `canExplode`: a cube with an explosive block, not lit yet.
    fn sulfur_can_explode(&self, i: usize) -> bool {
        let s = &self.cube(i).sulfur;
        s.explosion.is_some() && s.fuse < 0 && self.is_alive(i)
    }

    /// `SulfurCube.isPrimed` of any entity.
    pub(crate) fn sulfur_is_primed(&self, i: usize) -> bool {
        self.is_living(i) && self.living(i).id == "minecraft:sulfur_cube" && self.is_mob(i) && self.cube(i).sulfur.fuse >= 0
    }

    /// `primeTime(imminent)`: lights its fuse, a short one drawn by chance when an explosion did
    /// it, and nothing hurts it from then on. Returns whether it was lit.
    fn sulfur_prime(&mut self, i: usize, imminent: bool) -> bool {
        let Some(data) = self.cube(i).sulfur.explosion else { return false };
        if !self.is_alive(i) || !self.tnt_explodes() || self.cube(i).sulfur.fuse >= 0 {
            return false;
        }
        let fuse = if imminent {
            let p = self.entities[i].block_pos();
            self.chance(p, "a sulfur cube lit by an explosion has a fuse drawn by chance");
            // RANDOM: `PrimedTnt.getRandomShortFuse(fuse, this.getRandom())`.
            self.entities[i].random.next_int((data.fuse / 4).max(1)) + data.fuse / 8
        } else {
            data.fuse
        };
        self.living_mut(i).invulnerable = true;
        self.cube_mut(i).sulfur.fuse = fuse;
        // `makeSound(TNT_PRIMED)`.
        self.voice_pitch(i);
        self.entity_event(i, GameEvent::PrimeFuse, None);
        true
    }

    /// `IgniteDispenseBehavior.tryIgniteExplosiveEntities`: the first sulfur cube in `pos` that can
    /// explode is lit, whatever the others would do. Returns whether it was.
    pub(crate) fn light_sulfur_cube_in(&mut self, pos: Pos) -> bool {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x, y, z, x + 1.0, y + 1.0, z + 1.0];
        let found = self.entities_in(&area, |e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:sulfur_cube"));
        let Some(i) = found.into_iter().find(|&j| self.sulfur_can_explode(j)) else { return false };
        self.sulfur_prime(i, false)
    }

    /// `tickFuse`: the fuse burns down, and at its end the cube explodes and is gone. A cube
    /// whose block has no explosion goes on.
    fn sulfur_tick_fuse(&mut self, i: usize) {
        let s = &mut self.cube_mut(i).sulfur;
        if s.fuse > 0 {
            s.fuse -= 1;
        }
        let (Some(data), 0) = (s.explosion, s.fuse) else { return };
        self.drop_leash(i);
        self.living_mut(i).dead = true;
        if self.tnt_explodes() {
            use crate::explosion::{Calculator, Interaction};
            let interaction = if self.rule_on("mob_griefing", true) { Interaction::Tnt } else { Interaction::None };
            let calc = (self.entities[i].portal_cooldown > 0).then_some(Calculator::UsedPortal);
            let [x, y, z] = self.entities[i].pos;
            let at = [x, y + self.entities[i].size().1 as f64 * 0.0625, z];
            self.explode(Some(i), None, calc, at, data.power as f32, data.causes_fire, interaction);
        }
        // `triggerOnDeathMobEffects`, which `remove_entity` runs too, then `discard`.
        self.remove_entity(i);
    }

    /// `applyContactDamage`: a hot block burns what the cube touches, as the cube's doing only
    /// for a player.
    fn sulfur_contact_damage(&mut self, i: usize, other: usize) {
        let uid = self.entities[i].uid;
        let target = self.entities[other].uid;
        for d in self.cube(i).sulfur.contact.clone() {
            let (Some(i), Some(j)) = (self.index_of(uid), self.index_of(target)) else { return };
            let by = (d.attribute_to_source || self.is_player(j)).then_some(uid);
            // RANDOM: `damage.amount().sample(this.getRandom())`, which draws unless it is constant.
            let amount = self.float_provider(&d.amount, crate::enchant::Rng::Entity(i));
            self.hurt_with(j, &DamageSource { kind: d.kind, direct: by, causing: by, at: None }, amount);
        }
    }

    /// `playerPush` of cube `cube` by `player`, whose vehicle went `speed` last tick, for tests.
    #[doc(hidden)]
    pub fn sulfur_push_at_speed(&mut self, cube: u64, player: u64, speed: [f64; 3]) {
        let (Some(i), Some(j)) = (self.index_of(cube), self.index_of(player)) else { return };
        if let Some(v) = self.entities[j].vehicle.and_then(|v| self.index_of(v)) {
            self.entities[v].last_known_speed = speed;
        }
        self.sulfur_player_push(i, j);
    }

    /// `playerPush`: a player (or what it rides) walking into a cube with a block shoves it
    /// ahead by how fast it goes, and is burnt by a hot one.
    pub(crate) fn sulfur_player_push(&mut self, i: usize, player: usize) {
        if !self.sulfur_has_body_item(i) {
            return;
        }
        let riding = self.entities[player].vehicle.is_some();
        let root = self.root_vehicle(&self.entities[player]);
        let pusher = self.index_of(root).unwrap_or(player);
        let (c, p) = (self.entities[i].pos, self.entities[pusher].pos);
        let (dx, dz) = (c[0] - p[0], c[2] - p[2]);
        let top = c[1] + self.entities[i].size().1 as f64;
        let pusher_top = p[1] + self.entities[pusher].size().1 as f64;
        if (dx * dx + dz * dz).sqrt() >= 1.3f32 as f64 || p[1] > top || pusher_top <= c[1] {
            return;
        }
        let resistance = self.living(i).attributes.value("minecraft:knockback_resistance");
        let knockback = (1.0 - resistance).max(0.0);
        let dir = normalize([dx, 0.0, dz]).map(|v| v * knockback);
        let scale = if riding { 0.16f32 } else { 0.3f32 };
        let v = self.known_speed(player);
        let speed = ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * 2.0 * scale as f64).clamp(0.0, 0.5);
        let up = if self.entities[i].on_ground { knockback * 0.3f32 as f64 } else { 0.0 };
        let push = [dir[0] * speed, up * speed, dir[2] * speed];
        let (threshold, cooldown) = self.cube(i).sulfur.push_sound;
        let s = &mut self.cube_mut(i).sulfur;
        let len = push[0] * push[0] + push[1] * push[1] + push[2] * push[2];
        if len > (threshold * threshold) as f64 && s.push_sound_cooldown <= 0 {
            s.push_sound_cooldown = (cooldown * 20.0) as i32;
        }
        let vel = &mut self.entities[i].vel;
        for k in 0..3 {
            vel[k] += push[k];
        }
        self.sulfur_contact_damage(i, player);
    }

    /// `bucketMobPickup` with a bucket: the filled bucket, with the cube's age and its block.
    fn sulfur_bucket(&mut self, i: usize) -> Stack {
        let mut data = super::fish::bucket_default_data(self, i);
        let m = self.mob(i);
        data.insert("age".to_string(), Nbt::Int(m.age));
        data.insert("age_locked".to_string(), Nbt::Byte(m.age_locked as i8));
        let mut comps = std::collections::HashMap::new();
        comps.insert("minecraft:bucket_entity_data".to_string(), Nbt::Compound(data));
        if let Some(body) = self.living(i).item(Slot::Body) {
            // `ItemStackTemplate` leaves out a count of 1.
            if let Nbt::Compound(mut st) = crate::held::stack_to_nbt(body) {
                st.remove("count");
                comps.insert("minecraft:sulfur_cube_content".to_string(), Nbt::Compound(st));
            }
        }
        let mut bucket = self.stack_of("minecraft:sulfur_cube_bucket");
        bucket.components = Some(to_snbt(&Nbt::Compound(comps)));
        bucket
    }
}

/// `Vec2.rotate`.
fn rotate(v: [f32; 2], angle: f32) -> [f32; 2] {
    let (c, s) = (cos(angle as f64), sin(angle as f64));
    [v[0] * c - v[1] * s, v[1] * c + v[0] * s]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `applyHorizontalHitAngleScale`: aiming beside the cube turns the hit further aside.
fn horizontal_hit_angle(angle: [f32; 2], eye: [f64; 3], aim: [f64; 3], center: [f64; 3]) -> [f32; 2] {
    let to = normalize(sub(center, eye));
    let diff = (aim[0] * to[2] - aim[2] * to[0]).atan2(aim[0] * to[0] + aim[2] * to[2]) as f32;
    rotate(angle, diff * 1.6)
}

/// `applyVerticalHitAnglePowerTransfer`: aiming low lifts it more, aiming high drives it on.
fn vertical_hit_power(power: [f32; 2], eye: [f64; 3], aim: [f64; 3], center: [f64; 3], height: f32) -> [f32; 2] {
    let half = (0.5 * height) as f64;
    let top = normalize(sub([center[0], center[1] + half, center[2]], eye))[1];
    let bottom = normalize(sub([center[0], center[1] - half, center[2]], eye))[1];
    // `Mth.clampedMap(aim.y, top, bottom, -1.0, 1.0)`.
    let f = (aim[1] - top) / (bottom - top);
    let factor = if f < 0.0 {
        -1.0
    } else if f > 1.0 {
        1.0
    } else {
        -1.0 + f * 2.0
    } as f32;
    let mut ratio = (factor * 0.5).abs();
    if factor < 0.0 {
        ratio = -ratio;
    }
    [power[0] * (1.0 - ratio), power[1] * (1.0 + ratio)]
}

/// `applyVerticalPositionAnglePowerRotation`: a hit from above or below turns the power with it,
/// never past either of the `original` powers.
fn vertical_position_power(power: [f32; 2], original: (f32, f32), attacker: [f64; 3], target: [f64; 3]) -> [f32; 2] {
    let d = sub(target, attacker);
    let angle = (-d[1]).atan2((d[0] * d[0] + d[2] * d[2]).sqrt()) as f32;
    let out = rotate(power, -angle * 0.8);
    let h = if original.0 > 0.0 { out[0].abs() / original.0 } else { 0.0 };
    let v = if original.1 > 0.0 { out[1].abs() / original.1 } else { 0.0 };
    let max = h.max(v);
    if max > 1.0 { out.map(|p| p * (1.0 / max)) } else { out }
}

/// `SulfurCube.isSwallowableItem`.
fn swallowable(sim: &Sim, stack: &Stack) -> bool {
    item_in_tag(sim, stack, "minecraft:sulfur_cube_swallowable")
}

impl MobKind for SulfurCube {
    /// `SulfurCube.canUseSlot`: the body only alive and grown.
    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot != Slot::Body || sim.is_alive(i) && !sim.living(i).is_baby()
    }

    /// `SulfurCube.canDispenserEquipIntoSlot`: only the body.
    fn can_dispenser_equip_into_slot(&self, _sim: &Sim, _i: usize, slot: Slot) -> bool {
        slot == Slot::Body
    }

    /// `AbstractCubeMob.registerGoals` with `SulfurCube.addBehaviourGoals`; it targets nothing.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        sim.cube_register_base_goals(i);
        let m = sim.mob_mut(i);
        // `SulfurCube.SulfurCubeTemptGoal`, a `TemptGoal.ForNonPathfinders`.
        let nav = TemptNav::Custom { stop: sulfur_tempt_stop, towards: sulfur_tempt_towards };
        let g = TemptGoal::for_non_pathfinders(1.0, sulfur_tempts, false, 1.0).subclass("SulfurCubeTemptGoal", Flags::LOOK, nav);
        m.goals.add(2, g);
        m.goals.add(3, SulfurCubeSearchForItemsGoal { target_item: None });
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.cube_construct(i);
    }

    /// `SulfurCube.loadFromBucketTag`: its age and age lock; then `setFromBucket(true)`.
    fn load_from_bucket(&self, sim: &mut Sim, i: usize, tag: &std::collections::HashMap<String, rdk_core::nbt::Nbt>) {
        use rdk_core::nbt::Nbt;
        let age = match tag.get("age") {
            Some(Nbt::Int(a)) => *a,
            _ => 0,
        };
        sim.mob_set_age(i, age);
        sim.mob_mut(i).age_locked = matches!(tag.get("age_locked"), Some(Nbt::Byte(b)) if *b != 0);
        sim.cube_mut(i).sulfur.from_bucket = true;
    }

    /// `SulfurCube.requiresCustomPersistence`: also with a block swallowed or once let out of a
    /// bucket.
    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        sim.sulfur_has_body_item(i) || sim.cube(i).sulfur.from_bucket
    }

    /// `SulfurCube.canPickUpLoot`: while it has nothing swallowed.
    fn can_pick_up_loot(&self, sim: &Sim, i: usize) -> bool {
        !sim.sulfur_has_body_item(i)
    }

    /// `SulfurCube.canHoldItem`: a grown cube with nothing swallowed, of what it can swallow.
    fn can_hold_item(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        !sim.sulfur_has_body_item(i) && swallowable(sim, stack) && !sim.living(i).is_baby()
    }

    /// `SulfurCube.pickUpItem`: one of the item goes into its body, once its pickup timer is
    /// done.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        let stack = stack.clone();
        if !self.can_hold_item(sim, i, &stack) || sim.cube(i).sulfur.pickup_timer > 0 {
            return;
        }
        if let EntityKind::Item { stack, .. } = &mut sim.entities[item].kind {
            stack.count -= 1;
            if stack.count == 0 {
                sim.entities[item].alive = false;
            }
        }
        sim.mob_set_item_slot(i, Slot::Body, Some(Stack { count: 1, ..stack }));
        sim.mob_set_guaranteed_drop(i, Slot::Body);
    }

    /// `SulfurCube.shear` of a cube `readyForShearing` (with a body item): the block comes out
    /// at its top and it will not pick up another for 5 seconds.
    fn shear(&self, sim: &mut Sim, i: usize, _tool: Option<&Stack>) -> bool {
        // `readyForShearing`.
        if !sim.sulfur_has_body_item(i) || sim.sulfur_is_primed(i) {
            return false;
        }
        let at = sim.sulfur_passenger_offset(i);
        let st = sim.living(i).item(Slot::Body).cloned().expect("a body item");
        sim.mob_set_item_slot(i, Slot::Body, None);
        sim.spawn_item(at, st, 10);
        sim.cube_mut(i).sulfur.pickup_timer = 100;
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CubeExt::new(CubeType::SulfurCube)))
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    /// `SulfurCubeMobMoveControl.tick`: nothing with a body item.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.sulfur_has_body_item(i) {
            sim.cube_move_tick(i);
        }
    }

    /// `SulfurCubeLookControl.tick`: with a body item it squares its yaw to the nearest axis.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.sulfur_has_body_item(i) {
            sim.default_look_tick(i, true);
            return;
        }
        let l = sim.living_mut(i);
        // `Mth.wrapDegrees90`.
        let mut close = l.y_rot % 90.0;
        if close >= 45.0 {
            close -= 90.0;
        }
        if close < -45.0 {
            close += 90.0;
        }
        l.y_rot -= close;
        l.y_head_rot = l.y_rot;
    }

    /// `finalizeSpawn`: `AgeableMob`'s (no group data: no baby draw), `Mob`'s, then
    /// `setSpawnSize`, which draws nothing: 1 for a baby, else 2.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.mob_finalize_spawn(i, reason);
        let size = if sim.living(i).is_baby() { 1 } else { 2 };
        sim.cube_set_size(i, size, true);
    }

    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `SulfurCube.tick`: the fuse and priming on power come before `AbstractCubeMob.tick`.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        sim.sulfur_tick_fuse(i);
        if !sim.entities[i].alive {
            return;
        }
        // `primeWhenOnPoweredPosition`.
        if sim.sulfur_can_explode(i) {
            let here = sim.entities[i].block_pos();
            if sim.best_own_or_neighbour_signal(here) != 0 {
                sim.sulfur_prime(i, false);
            }
        }
        sim.cube_tick_pre(i);
    }

    fn tick_post(&self, sim: &mut Sim, i: usize) {
        sim.cube_tick_post(i);
    }

    /// `customServerAiStep`: the pickup and push sound timers run down.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let s = &mut sim.cube_mut(i).sulfur;
        if s.pickup_timer > 0 {
            s.pickup_timer -= 1;
        }
        if s.push_sound_cooldown > 0 {
            s.push_sound_cooldown -= 1;
        }
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        0.0
    }

    fn jump_from_ground(&self, sim: &mut Sim, i: usize) -> bool {
        let power = sim.jump_power(i);
        sim.entities[i].vel[1] = power as f64;
        true
    }

    fn light_value(&self) -> Option<f32> {
        Some(1.0)
    }

    /// `SulfurCube.hurtServer`: with a body item, fire (or a burning arrow) and explosions light
    /// an explosive block, and damage of `#sulfur_cube_with_block_immune_to` only knocks it back.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.sulfur_has_body_item(i) {
            if sim.sulfur_can_explode(i) {
                let burning_arrow = src
                    .direct
                    .and_then(|u| sim.index_of(u))
                    .is_some_and(|j| matches!(sim.entities[j].kind, EntityKind::Arrow { .. }) && sim.on_fire(j));
                if src.is("minecraft:is_fire") || burning_arrow {
                    sim.sulfur_prime(i, false);
                } else if src.is("minecraft:is_explosion") {
                    sim.sulfur_prime(i, true);
                }
            }
            if src.is("minecraft:sulfur_cube_with_block_immune_to") {
                if !src.is("minecraft:no_knockback") {
                    sim.deal_default_knockback(i, src, amount);
                }
                return true;
            }
        }
        sim.living_hurt_server(i, src, amount)
    }

    /// `SulfurCube.knockback`: with a body item and something behind the damage, its archetype's
    /// powers, turned by where the attacker stands and aims, and grown by the damage's root.
    fn knockback(
        &self,
        sim: &mut Sim,
        i: usize,
        power: f64,
        dir: [f64; 2],
        src: &DamageSource,
        damage: f32,
        from_effect: bool,
    ) -> bool {
        if !sim.sulfur_has_body_item(i) {
            return false;
        }
        let Some(uid) = src.causing else { return false };
        // Only a TNT minecart holds on to who lit it after that one is gone, and the damage of an
        // explosion never knocks back.
        let Some(a) = sim.entities.iter().position(|e| e.uid == uid) else { return false };
        let original = sim.cube(i).sulfur.knockback;
        let feet = sim.entities[a].pos;
        let eye = [feet[0], sim.eye_y(a), feet[2]];
        let aim = normalize(sim.look_angle(a));
        let b = sim.entities[i].aabb();
        let center = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
        let angle = horizontal_hit_angle([dir[0] as f32, dir[1] as f32], eye, aim, center);
        let height = sim.entities[i].size().1;
        let p = vertical_hit_power([original.0, original.1], eye, aim, center, height);
        let [mut across, mut up] = vertical_position_power(p, original, feet, sim.entities[i].pos);
        let factor = damage.sqrt() * if from_effect { power as f32 * 0.25 } else { 1.0 };
        let resistance = sim.living(i).attributes.value("minecraft:knockback_resistance");
        let taken = (1.0 - resistance) as f32;
        across = across * factor * taken * 0.4;
        up = up * factor * taken;
        let across = across.clamp(-128.0, 128.0) as f64;
        let up = up.clamp(-128.0, 128.0) as f64;
        let d = normalize([angle[0] as f64, 0.0, angle[1] as f64]);
        let v = &mut sim.entities[i].vel;
        *v = [v[0] - d[0] * across, v[1] + up * 1.2, v[2] - d[2] * across];
        true
    }

    /// `SulfurCube.collectEquipmentChanges`: with a block its goals go, without one they come
    /// back; the old block's archetype comes off and the new one's goes on.
    fn body_item_changed(&self, sim: &mut Sim, i: usize, before: Option<&Stack>) {
        let now = sim.living(i).item(Slot::Body).cloned();
        if before == now.as_ref() {
            return;
        }
        if now.is_some() {
            sim.remove_goals(i, crate::mob::Selector::Goals, |_| true);
            sim.mob_set_speed(i, 0.0);
        } else {
            self.register_goals(sim, i);
        }
        let dumped = !sim.p.data.sulfur_cube_archetypes.is_empty();
        if now.is_some() && !dumped {
            let p = sim.entities[i].block_pos();
            sim.note(p, "the game data has no sulfur cube archetypes, so a swallowed block works as vanilla's do; dump the data again");
        }
        if now.is_some() && !dumped && !sim.p.data.items.iter().any(|it| it.tags.iter().any(|t| t.starts_with(ARCHETYPE_TAG))) {
            let p = sim.entities[i].block_pos();
            sim.note(p, "the game data has no sulfur_cube_archetype item tags, so a sulfur cube's block gives it nothing; dump the data again");
        }
        let previous = sim.sulfur_archetypes(before);
        for a in &previous {
            for (attr, m) in &a.modifiers {
                sim.living_mut(i).attributes.remove_modifier(attr, &m.id);
            }
        }
        let s = &mut sim.cube_mut(i).sulfur;
        s.floats = false;
        s.explosion = None;
        s.contact.clear();
        s.knockback = DEFAULT_KNOCKBACK;
        s.push_sound = DEFAULT_PUSH_SOUND;
        let mut new_effects = Vec::new();
        for a in sim.sulfur_archetypes(now.as_ref()) {
            let s = &mut sim.cube_mut(i).sulfur;
            s.floats |= a.buoyant;
            s.explosion = a.explosion.or(s.explosion);
            s.contact.extend(a.contact);
            s.knockback = a.knockback;
            s.push_sound = a.push_sound;
            for (attr, m) in a.modifiers {
                sim.living_mut(i).attributes.add_modifier(&attr, m);
            }
            if !previous.iter().any(|p| p.id == a.id) {
                new_effects.extend(a.location_effects);
            }
        }
        for effect in std::mem::take(&mut sim.cube_mut(i).sulfur.active_effects) {
            sim.ench_location_off(&effect, 1, Slot::Body, i);
        }
        sim.sulfur_location_effects(i, &new_effects);
    }

    /// `SulfurCube.onChangedBlock`: the location effects of its block's archetypes act.
    fn changed_block(&self, sim: &mut Sim, i: usize) {
        let block = sim.living(i).item(Slot::Body).cloned();
        for a in sim.sulfur_archetypes(block.as_ref()) {
            sim.sulfur_location_effects(i, &a.location_effects);
        }
    }

    /// `SulfurCube.maxUpStep`: a cube with a block steps up nothing.
    fn max_up_step(&self, sim: &Sim, i: usize) -> Option<f32> {
        sim.sulfur_has_body_item(i).then_some(0.0)
    }

    fn omnidirectional_air_mover(&self, sim: &Sim, i: usize) -> bool {
        sim.sulfur_has_body_item(i)
    }

    fn can_freeze(&self, sim: &Sim, i: usize) -> bool {
        !sim.sulfur_has_body_item(i)
    }

    fn breathes_under_water(&self, sim: &Sim, i: usize) -> Option<bool> {
        sim.sulfur_has_body_item(i).then_some(true)
    }

    /// `SulfurCube.getFluidJumpThreshold`: a fifth of its height.
    fn fluid_jump_threshold(&self, sim: &Sim, i: usize) -> Option<f64> {
        Some(sim.entities[i].size().1 as f64 * 0.2)
    }

    /// `SulfurCube.travelInFluid`: a buoyant block bobs it up to the surface.
    fn after_travel_in_fluid(&self, sim: &mut Sim, i: usize) {
        if !sim.sulfur_has_body_item(i) || !sim.cube(i).sulfur.floats {
            return;
        }
        let bob = 0.2f32 * sin((sim.entities[i].ticks as f32 * 0.4f32) as f64);
        let e = &sim.entities[i];
        let depth = if e.in_water > 0.0 { e.in_water } else { e.in_lava };
        let immersion = depth - e.size().1 as f64 * 0.2 + bob as f64;
        if immersion > 0.0 {
            sim.entities[i].vel[1] += immersion.min(1.0) * 0.04f32 as f64;
        }
    }

    /// `SulfurCube.doPush`: what it bumps into is burnt by a hot block.
    fn after_do_push(&self, sim: &mut Sim, i: usize, other: usize) {
        sim.sulfur_contact_damage(i, other);
    }

    /// `SulfurCube.applyImplicitComponent`: the block a bucket kept.
    fn apply_item_component(&self, sim: &mut Sim, i: usize, key: &str, value: &Nbt) -> bool {
        if key != "minecraft:sulfur_cube_content" {
            return false;
        }
        if let Some(st) = sim.stack_from_nbt(value) {
            sim.sulfur_set_content(i, st);
        }
        true
    }

    /// `SulfurCube.mobInteract`: slime balls grow a baby; flint and steel or a fire charge lights
    /// an explosive block; shears take the block out; a block is swallowed; a bucket scoops the
    /// cube up. A lit cube does nothing.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        let is = |id: &str| held.as_ref().is_some_and(|s| s.item == id);
        if sim.living(i).is_baby() {
            let food = held.as_ref().is_some_and(|s| item_in_tag(sim, s, "minecraft:sulfur_cube_food"));
            if !food || sim.mob(i).age_locked {
                return sim.ageable_mob_interact(i, player, hand);
            }
            let age = sim.mob(i).age;
            sim.use_player_item(player, hand);
            // `getSpeedUpSecondsWhenFeeding(-age)`.
            sim.mob_age_up(i, ((-age / 20) as f32 * 0.1) as i32, true);
            sim.voice_pitch(i);
            return true;
        }
        if sim.cube(i).sulfur.fuse >= 0 {
            return false;
        }
        let flint = is("minecraft:flint_and_steel");
        if (flint || is("minecraft:fire_charge")) && sim.sulfur_can_explode(i) {
            if !sim.tnt_explodes() {
                return false;
            }
            sim.sulfur_prime(i, false);
            if !flint {
                sim.use_player_item(player, hand);
            } else if !sim.is_creative(player) {
                sim.mob_hurt_equipment(player, hand, 1);
            }
            sim.award_used_left(player, hand);
            return true;
        }
        if is("minecraft:shears") && sim.sulfur_has_body_item(i) {
            self.shear(sim, i, held.as_ref());
            let (at, by) = (sim.entities[i].pos, sim.entities[player].uid);
            sim.game_event(GameEvent::Shear, at, Context::of(Some(Source::Entity(by)), None));
            if !sim.is_creative(player) {
                sim.mob_hurt_equipment(player, hand, 1);
            }
            return true;
        }
        if let Some(st) = held.as_ref().filter(|s| swallowable(sim, s)) {
            if !sim.sulfur_cube_equip_item(i, st) {
                return false;
            }
            sim.use_player_item(player, hand);
            sim.entity_event(i, GameEvent::EntityInteract, None);
            return true;
        }
        if is("minecraft:bucket") && sim.is_alive(i) {
            let bucket = sim.sulfur_bucket(i);
            sim.player_filled_result(player, hand, bucket, false);
            sim.drop_leash(i);
            sim.remove_entity(i);
            return true;
        }
        sim.ageable_mob_interact(i, player, hand)
    }

    fn on_remove(&self, sim: &mut Sim, i: usize) {
        sim.cube_split(i);
    }

    fn cube_size(&self, sim: &Sim, i: usize) -> Option<i32> {
        Some(sim.cube(i).size)
    }

    /// `SulfurCube.ageBoundaryReached`: a grown cube is size 2.
    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        if sim.mob_ext::<CubeExt>(i).is_some() && !sim.living(i).is_baby() {
            sim.cube_set_size(i, 2, true);
        }
    }
}

/// What tempts a `SulfurCubeTemptGoal`: `#sulfur_cube_food` for a baby, else what it can
/// swallow.
fn sulfur_tempts(sim: &Sim, me: usize, stack: &Stack) -> bool {
    if sim.living(me).is_baby() { item_in_tag(sim, stack, "minecraft:sulfur_cube_food") } else { swallowable(sim, stack) }
}

/// `SulfurCubeTemptGoal.stopNavigation`: `setWantedMovement(0.0)` on the cube's move control.
fn sulfur_tempt_stop(sim: &mut Sim, me: usize) {
    let mc = &mut sim.mob_mut(me).move_control;
    mc.speed_modifier = 0.0;
    mc.operation = Operation::MoveTo;
}

/// `SulfurCubeTemptGoal.navigateTowards`: turns to the player and hops that way.
fn sulfur_tempt_towards(sim: &mut Sim, me: usize, j: usize) {
    sim.mob_turn_to(me, j, 10.0, 10.0);
    let y = sim.living(me).y_rot;
    sim.cube_set_direction(me, y, true);
}

/// `SulfurCube.SulfurCubeSearchForItemsGoal`: an adult hops toward the nearest item it could
/// swallow within eight blocks.
#[derive(Clone, Debug)]
pub struct SulfurCubeSearchForItemsGoal {
    target_item: Option<u64>,
}

impl Goal for SulfurCubeSearchForItemsGoal {
    goal_basics!("SulfurCubeSearchForItemsGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).is_baby() || sim.cube(me).sulfur.pickup_timer > 0 {
            return false;
        }
        let area = crate::mob::sensing::inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let found = sim.entities_in(&area, |e| {
            matches!(&e.kind, EntityKind::Item { pickup_delay, .. } if *pickup_delay == 0) && e.alive
        });
        let at = sim.entities[me].pos;
        let mut best: Option<(usize, f64)> = None;
        for j in found {
            let EntityKind::Item { stack, .. } = &sim.entities[j].kind else { continue };
            if !swallowable(sim, stack) {
                continue;
            }
            let d = dist_sqr(sim.entities[j].pos, at);
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((j, d));
            }
        }
        self.target_item = best.map(|(j, _)| sim.entities[j].uid);
        self.target_item.is_some()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(j) = self.target_item.and_then(|u| sim.index_of(u)) {
            sim.mob_turn_to(me, j, 10.0, 10.0);
        }
        let y = sim.living(me).y_rot;
        sim.cube_set_direction(me, y, true);
    }
}
