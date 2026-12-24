use super::util::dist_sqr;
use crate::Sim;
use crate::entity::{Aabb, ClipBlock, ClipFluid, EntityKind};

/// The entities seen and not seen this tick, by entity id.
#[derive(Clone, Debug, Default)]
pub struct Sensing {
    seen: Vec<u64>,
    unseen: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityFilter {
    Living,
    Player,
    /// Any entity whose classes, as the game data lists them, include this one, such as `"Animal"`.
    Class(&'static str),
    Type(&'static str),
    Tag(&'static str),
}

/// Takes the simulator, the targeter, if any, and the target.
pub type TargetSelector = fn(&Sim, Option<usize>, usize) -> bool;

#[derive(Clone, Copy, Debug)]
pub struct Targeting {
    pub combat: bool,
    pub range: f64,
    pub check_line_of_sight: bool,
    pub test_invisible: bool,
    pub selector: Option<TargetSelector>,
}

impl Targeting {
    pub fn combat() -> Targeting {
        Targeting { combat: true, range: -1.0, check_line_of_sight: true, test_invisible: true, selector: None }
    }

    pub fn non_combat() -> Targeting {
        Targeting { combat: false, ..Targeting::combat() }
    }

    pub fn range(self, range: f64) -> Targeting {
        Targeting { range, ..self }
    }

    pub fn ignore_line_of_sight(self) -> Targeting {
        Targeting { check_line_of_sight: false, ..self }
    }

    pub fn ignore_invisibility_testing(self) -> Targeting {
        Targeting { test_invisible: false, ..self }
    }

    pub fn selector(self, selector: TargetSelector) -> Targeting {
        Targeting { selector: Some(selector), ..self }
    }
}

impl Sim {
    /// Cached for the tick.
    pub fn mob_has_line_of_sight(&mut self, i: usize, j: usize) -> bool {
        let uid = self.entities[j].uid;
        let s = &self.mob(i).sensing;
        if s.seen.contains(&uid) {
            return true;
        }
        if s.unseen.contains(&uid) {
            return false;
        }
        let kind = self.mob_kind(i);
        let r = kind.has_line_of_sight(self, i, j);
        let s = &mut self.mob_mut(i).sensing;
        if r {
            s.seen.push(uid)
        } else {
            s.unseen.push(uid)
        }
        r
    }

    pub(crate) fn sensing_tick(&mut self, i: usize) {
        let s = &mut self.mob_mut(i).sensing;
        s.seen.clear();
        s.unseen.clear();
    }

    pub fn has_line_of_sight(&self, i: usize, j: usize) -> bool {
        let (a, b) = (&self.entities[i], &self.entities[j]);
        // An entity in another level is out of sight.
        if b.stand_in {
            return false;
        }
        let from = [a.pos[0], a.pos[1] + a.eye_height() as f64, a.pos[2]];
        let to = [b.pos[0], b.pos[1] + b.eye_height() as f64, b.pos[2]];
        if dist_sqr(from, to).sqrt() > 128.0 {
            return false;
        }
        let ctx = self.coll_ctx(i);
        self.clip(from, to, ClipBlock::Collider, ClipFluid::None, &ctx).is_none()
    }

    pub fn is_alive(&self, j: usize) -> bool {
        let e = &self.entities[j];
        e.is_there()
            && match &e.kind {
                EntityKind::Living(l) => l.health > 0.0,
                _ => true,
            }
    }

    pub fn is_spectator(&self, j: usize) -> bool {
        self.player_state(j).is_some_and(|p| p.spectator)
    }

    pub fn is_creative(&self, j: usize) -> bool {
        self.player_state(j).is_some_and(|p| p.creative)
    }

    pub(crate) fn abilities_invulnerable(&self, j: usize) -> bool {
        self.is_creative(j) || self.is_spectator(j)
    }

    pub fn can_be_seen_by_anyone(&self, j: usize) -> bool {
        !self.is_spectator(j) && self.is_alive(j)
    }

    pub fn can_be_seen_as_enemy(&self, j: usize) -> bool {
        let invulnerable = self.living(j).invulnerable || self.player_state(j).is_some_and(|p| p.creative);
        let kind_lets = !self.is_mob(j) || self.mob_kind(j).can_be_seen_as_enemy(self, j);
        !invulnerable && self.can_be_seen_by_anyone(j) && kind_lets
    }

    pub fn can_attack(&self, i: usize, j: usize) -> bool {
        if !self.is_living(j) {
            return false;
        }
        if self.is_mob(i) && self.living(j).id == "minecraft:ghast" {
            return false;
        }
        let kind_ok = if self.is_mob(i) { self.mob_kind(i).can_attack(self, i, j) } else { true };
        if !kind_ok {
            return false;
        }
        if self.is_player(j) && self.difficulty_id() == 0 {
            return false;
        }
        self.can_be_seen_as_enemy(j)
    }

    pub fn visibility_percent(&self, j: usize, targeter: Option<usize>) -> f64 {
        let mut v = 1.0;
        if self.player_state(j).is_some_and(|p| p.crouching) {
            v *= 0.8;
        }
        let l = self.living(j);
        if l.has_effect("minecraft:invisibility") {
            // `getArmorCoverPercentage`.
            let slots = [super::Slot::Feet, super::Slot::Legs, super::Slot::Chest, super::Slot::Head];
            let worn = slots.iter().filter(|s| l.item(**s).is_some()).count();
            let mut cover = worn as f32 / slots.len() as f32;
            if cover < 0.1 {
                cover = 0.1;
            }
            v *= 0.7 * cover as f64;
        }
        if let (Some(t), Some(head)) = (targeter, l.item(super::Slot::Head)) {
            // `Item.Properties.loweredMobVisibility`, by head.
            let fooled: &[&str] = match head.item.as_str() {
                "minecraft:skeleton_skull" => &["minecraft:skeleton"],
                "minecraft:zombie_head" => &["minecraft:zombie"],
                "minecraft:creeper_head" => &["minecraft:creeper"],
                "minecraft:piglin_head" => &["minecraft:piglin", "minecraft:piglin_brute"],
                _ => &[],
            };
            if self.is_living(t) && fooled.contains(&self.living(t).type_id()) {
                v *= 0.5;
            }
        }
        super::util::clamp_d(v, 0.0, 10.0)
    }

    pub fn is_allied_to(&self, i: usize, j: usize) -> bool {
        i == j || self.considers_ally(i, j) || self.considers_ally(j, i)
    }

    pub fn targeting_test(&mut self, t: &Targeting, targeter: Option<usize>, target: usize) -> bool {
        if targeter == Some(target) {
            return false;
        }
        if !self.is_living(target) || !self.can_be_seen_by_anyone(target) {
            return false;
        }
        if let Some(sel) = t.selector
            && !sel(self, targeter, target)
        {
            return false;
        }
        match targeter {
            None => {
                if t.combat && (!self.can_be_seen_as_enemy(target) || self.difficulty_id() == 0) {
                    return false;
                }
            }
            Some(me) => {
                if t.combat && (!self.can_attack(me, target) || self.is_allied_to(me, target)) {
                    return false;
                }
                if t.range > 0.0 {
                    let modifier = if t.test_invisible { self.visibility_percent(target, Some(me)) } else { 1.0 };
                    let vis = (t.range * modifier).max(2.0);
                    let d = dist_sqr(self.entities[me].pos, self.entities[target].pos);
                    if d > vis * vis {
                        return false;
                    }
                }
                if t.check_line_of_sight && self.is_mob(me) && !self.mob_has_line_of_sight(me, target) {
                    return false;
                }
            }
        }
        true
    }

    pub fn entity_matches(&self, j: usize, f: EntityFilter) -> bool {
        if !self.is_living(j) {
            return false;
        }
        let id = &self.living(j).id;
        match f {
            EntityFilter::Living => true,
            EntityFilter::Player => self.is_player(j),
            EntityFilter::Type(t) => id == t,
            EntityFilter::Tag(t) => crate::living::type_in_tag(id, t),
            EntityFilter::Class(c) => self.entity_is_class(j, c),
        }
    }

    /// `instanceof`, by the classes that the game data lists.
    pub fn entity_is_class(&self, j: usize, class: &str) -> bool {
        let id = self.entity_type_id(j);
        if class == "Player" {
            return id == "minecraft:player";
        }
        self.type_classes(&id).iter().any(|c| c == class)
    }

    /// Most specific first.
    pub(crate) fn type_classes(&self, id: &str) -> &[String] {
        self.p.data.entities.iter().find(|(e, _)| e == id).map_or(&[], |(_, c)| c.as_slice())
    }

    pub fn same_class(&self, i: usize, j: usize) -> bool {
        let (a, b) = (self.entity_type_id(i), self.entity_type_id(j));
        a == b || self.type_classes(&a).first().is_some_and(|c| self.type_classes(&b).first() == Some(c))
    }

    /// In the order they joined.
    pub fn player_indices(&self) -> Vec<usize> {
        self.entities.players()
    }

    pub fn nearest_player_targeted(&mut self, t: &Targeting, source: Option<usize>, at: [f64; 3]) -> Option<usize> {
        let players = self.player_indices();
        self.nearest_of(players, t, source, at)
    }

    pub fn nearest_of(
        &mut self,
        list: Vec<usize>,
        t: &Targeting,
        source: Option<usize>,
        at: [f64; 3],
    ) -> Option<usize> {
        let mut best = -1.0;
        let mut result = None;
        for j in list {
            if self.targeting_test(t, source, j) {
                let d = dist_sqr(self.entities[j].pos, at);
                if best == -1.0 || d < best {
                    best = d;
                    result = Some(j);
                }
            }
        }
        result
    }

    /// A negative `range` is any distance.
    pub fn nearest_player(&self, at: [f64; 3], range: f64, keep: impl Fn(&Sim, usize) -> bool) -> Option<usize> {
        let mut best = -1.0;
        let mut result = None;
        for j in self.player_indices() {
            if keep(self, j) {
                let d = dist_sqr(self.entities[j].pos, at);
                if (range < 0.0 || d < range * range) && (best == -1.0 || d < best) {
                    best = d;
                    result = Some(j);
                }
            }
        }
        result
    }

    /// In the level's order.
    pub fn living_in(&self, area: &Aabb, f: EntityFilter) -> Vec<usize> {
        let mut out = self.entities_in(area, |e| matches!(e.kind, EntityKind::Living(_)));
        out.retain(|&j| self.entity_matches(j, f));
        out
    }

    pub fn nearby_targeted(&mut self, f: EntityFilter, t: &Targeting, source: usize, area: &Aabb) -> Vec<usize> {
        let found = self.living_in(area, f);
        found.into_iter().filter(|&j| self.targeting_test(t, Some(source), j)).collect()
    }

    pub fn dist_sqr_between(&self, i: usize, j: usize) -> f64 {
        dist_sqr(self.entities[i].pos, self.entities[j].pos)
    }

    /// Worked out in floats, with each difference rounded first.
    pub fn distance_to(&self, i: usize, j: usize) -> f32 {
        let (a, b) = (self.entities[i].pos, self.entities[j].pos);
        let d: [f32; 3] = std::array::from_fn(|k| (a[k] - b[k]) as f32);
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    /// Whether `j` rides `i`, or something that does.
    pub fn has_indirect_passenger(&self, i: usize, j: usize) -> bool {
        let mut at = j;
        while let Some(v) = self.entities[at].vehicle.and_then(|u| self.entities.iter().position(|e| e.uid == u)) {
            if v == i {
                return true;
            }
            at = v;
        }
        false
    }

    pub fn eye_y(&self, i: usize) -> f64 {
        self.entities[i].pos[1] + self.entities[i].eye_height() as f64
    }
}

pub fn inflate(b: &Aabb, x: f64, y: f64, z: f64) -> Aabb {
    [b[0] - x, b[1] - y, b[2] - z, b[3] + x, b[4] + y, b[5] + z]
}
