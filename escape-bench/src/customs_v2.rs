//! Perimeter patrol with short-lived traffic observations and coordinated pursuit.
use crate::{
    api::{Arena, MouseDto, P2},
    customs_genome::Genome,
    engine::TeamCmd,
    model::Dir,
    pack::Patrol,
    params::Params,
};
use std::collections::{HashMap, HashSet};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Customs2,
    /// Two pursuers, evasive movement and remembered routes for finishes.
    Core21,
    Lead21,
    Guard21,
    Customs21,
    Pursuit,
    Traffic,
}

impl Variant {
    pub(crate) fn upgraded(self) -> bool {
        matches!(
            self,
            Self::Core21 | Self::Lead21 | Self::Guard21 | Self::Customs21
        )
    }
    pub(crate) fn guard(self) -> bool {
        matches!(self, Self::Guard21 | Self::Customs21)
    }
    fn lead(self) -> bool {
        matches!(self, Self::Lead21 | Self::Customs21)
    }
}

#[derive(Default)]
pub struct CustomsV2 {
    default_variant: Variant,
    patrol: Patrol,
    watch: Watch,
}

impl CustomsV2 {
    pub fn decide(&mut self, a: &Arena, size: Option<P2>) -> TeamCmd {
        self.run(a, size, self.default_variant)
    }

    /// Use one immutable genome per match. A new round resets only observations.
    pub fn with_genome(genes: Genome) -> Self {
        Self {
            default_variant: Variant::Customs21,
            watch: Watch {
                genes,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(crate) fn with_tactics(genes: Genome, tactics: crate::customs_v22::Tactics) -> Self {
        let mut bot = Self::with_genome(genes);
        bot.watch.tactics = tactics;
        bot
    }

    pub(crate) fn with_options23(opts: crate::customs_v23::Options) -> Self {
        let mut bot = Self::customs22();
        bot.watch.opts23 = opts;
        bot
    }

    pub(crate) fn with_options24(opts: crate::customs_v24::Options) -> Self {
        let mut bot = Self::customs22();
        bot.watch.opts24 = opts;
        bot
    }

    pub fn genome(&self) -> Genome {
        self.watch.genes
    }

    pub(crate) fn mutate24(mut self, edit: impl FnOnce(&mut Watch)) -> Self {
        edit(&mut self.watch);
        self
    }

    pub fn run(&mut self, a: &Arena, size: Option<P2>, variant: Variant) -> TeamCmd {
        self.watch.observe(a, variant);
        self.patrol.checkpoint(a, size, &mut self.watch, true)
    }

    /// Recall belongs to the whole team. Remember only orders accepted by the coordinator.
    pub(crate) fn detachment(
        &mut self,
        a: &Arena,
        size: P2,
        accept: impl Fn(&crate::api::MouseCmd) -> bool,
    ) -> TeamCmd {
        self.watch.observe(a, Variant::Customs21);
        let mut cmd = self.patrol.checkpoint(a, Some(size), &mut self.watch, false);
        cmd.mice.retain(accept);
        self.patrol.remember_orders(a.turn_no, &cmd);
        cmd
    }
}

fn dist(a: P2, b: P2) -> i32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}

#[derive(Default)]
pub(crate) struct Watch {
    round: Option<String>,
    pub(crate) variant: Variant,
    pub(crate) genes: Genome,
    pub(crate) tactics: crate::customs_v22::Tactics,
    pub(crate) opts23: crate::customs_v23::Options,
    pub(crate) opts24: crate::customs_v24::Options,
    pub(crate) close25: bool,
    pub(crate) floor: crate::customs_v21::FloorMemory,
    // Each 8 x 8 sector stores (weight, last update). Quiet sectors expire.
    traffic: HashMap<P2, (u32, u32)>,
    attacked: HashMap<String, u32>,
}

#[derive(Clone, Copy)]
pub(crate) struct Aim {
    position: P2,
    // None marks a traffic sector with no specific mouse to follow.
    facing: Option<Dir>,
}

impl Watch {
    fn observe(&mut self, a: &Arena, variant: Variant) {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                genes: self.genes,
                tactics: self.tactics,
                opts23: self.opts23,
                opts24: self.opts24,
                close25: self.close25,
                ..Default::default()
            };
        }
        self.variant = variant;
        if a.mice.is_empty() || !variant.upgraded() {
            self.floor.clear();
        }
        let now = a.turn_no;
        self.attacked
            .retain(|_, t| !a.mice.is_empty() && now.saturating_sub(*t) <= self.genes.mark_turns);
        self.traffic
            .retain(|_, (weight, t)| now.saturating_sub(*t) < *weight);
        if variant == Variant::Pursuit {
            return;
        }
        for e in &a.enemy {
            let key = e.position.map(|x| x.div_euclid(8));
            let (weight, t) = self.traffic.entry(key).or_insert((0, now));
            *weight = (weight.saturating_sub(now.saturating_sub(*t)) + 3).min(20);
            *t = now;
        }
    }

    // Only assign idle mice. Immediate attacks, occupied cells and recall
    // are handled by the same planner as Ring.
    pub(crate) fn assign(
        &mut self,
        a: &Arena,
        cmd: &TeamCmd,
        center: P2,
        radius: i32,
    ) -> HashMap<String, Aim> {
        let mut orders = HashMap::new();
        if self.variant == Variant::Traffic {
            return orders;
        }
        let rules = Params::default();
        let mut pairs = Vec::new();
        for (i, e) in a.enemy.iter().enumerate() {
            if e.immunity_turns > 0 {
                continue;
            }
            let Some(facing) = Dir::parse(&e.facing) else {
                continue;
            };
            let mut hp = e.hp;
            let mut shield = e.equipment.armor > 0;
            for hit in cmd.mice.iter().filter(|c| c.target.as_ref() == Some(&e.id)) {
                self.attacked.insert(e.id.clone(), a.turn_no);
                if shield {
                    shield = false;
                    continue;
                }
                let Some(dir) = a
                    .mice
                    .iter()
                    .find(|m| m.id == hit.id)
                    .and_then(|m| Dir::parse(&m.facing))
                else {
                    continue;
                };
                hp -= if dir == facing {
                    rules.dmg_back
                } else if dir == facing.opposite() {
                    rules.dmg_front
                } else {
                    rules.dmg_side
                };
            }
            if hp <= 0 || shield {
                continue;
            }
            let recent = self.attacked.contains_key(&e.id);
            if hp > self.genes.chase_hp as i32 && !recent {
                continue;
            }
            let [x, y] = e.position;
            let distance = ((x - center[0]) as f64).hypot((y - center[1]) as f64);
            // Do not chase down a deep branch or into an enemy spawn.
            if distance.round() as i32 > radius + 2 || distance < (radius - 7) as f64 {
                continue;
            }
            for (j, m) in a.mice.iter().enumerate() {
                if self.opts23.recover && m.dash_cooldown > 1 {
                    continue;
                }
                if cmd.mice.iter().any(|c| c.id == m.id) {
                    continue;
                }
                let d = dist(e.position, m.position);
                if d > self.genes.chase_range as i32 {
                    continue;
                }
                let cost = d + 4 * (m.dash_cooldown.saturating_sub(1) as i32);
                pairs.push(((hp <= 50, recent, -hp, -cost, -d), i, j, facing));
            }
        }
        pairs.sort_by_key(|x| std::cmp::Reverse(x.0));
        let mut taken = HashSet::new();
        for &(_, i, j, facing) in &pairs {
            let m = &a.mice[j];
            if orders.contains_key(&m.id) || !taken.insert(i) {
                continue;
            }
            orders.insert(
                m.id.clone(),
                Aim {
                    position: a.enemy[i].position,
                    facing: Some(facing),
                },
            );
        }
        // Fill all primary assignments before allocating spare helpers.
        if self.variant.upgraded() {
            for _ in 1..self.genes.pursuers {
                let mut available = taken.clone();
                for &(_, i, j, facing) in &pairs {
                    let m = &a.mice[j];
                    if m.dash_cooldown > 1 || orders.contains_key(&m.id) || !available.remove(&i) {
                        continue;
                    }
                    let e = &a.enemy[i];
                    let position = if self.variant.lead() {
                        crate::customs_v21::intercept(e, facing, &a.cells, self.genes.lead_steps)
                    } else {
                        e.position
                    };
                    orders.insert(
                        m.id.clone(),
                        Aim {
                            position,
                            facing: Some(facing),
                        },
                    );
                }
            }
        }
        orders
    }

    pub(crate) fn aim(&self, m: &MouseDto, now: u32, chase: Option<Aim>) -> Option<Aim> {
        if chase.is_some() {
            return chase;
        }
        self.traffic
            .iter()
            .filter_map(|(&key, &(weight, t))| {
                let pos = key.map(|x| x * 8 + 4);
                let d = dist(m.position, pos);
                let heat = weight.saturating_sub(now.saturating_sub(t));
                if d > 24 || heat < 6 {
                    return None;
                }
                Some((heat as i32 * 2 - d, pos))
            })
            .max()
            .map(|(_, position)| Aim {
                position,
                facing: None,
            })
    }
}

impl Aim {
    pub(crate) fn setup(self, q: P2, prev: P2, cells: &HashSet<P2>, busy: &HashSet<P2>) -> u32 {
        self.facing.map_or(0, |facing| {
            crate::customs_v22::setup(q, prev, self.position, facing, cells, busy)
        })
    }

    pub(crate) fn bonus(self, q: P2, prev: P2, genes: &Genome) -> u32 {
        let d = dist(q, self.position);
        let Some(facing) = self.facing else {
            return (24 - d.max(5)).max(0) as u32 * genes.traffic_weight;
        };
        // A regular move sets facing to the last step. Keep the target in
        // the next turn's forward half-plane and favor a rear approach.
        let step = (q[0] - prev[0], q[1] - prev[1]);
        let forward = (self.position[0] - q[0]) * step.0 + (self.position[1] - q[1]) * step.1;
        let align = if step == facing.delta() { 120 } else { 0 };
        (18 - (d - genes.stand_off as i32).abs()).max(0) as u32 * 70
            + if forward >= 0 { 240 + align } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MouseCmd;
    fn mouse(id: &str, x: i32) -> MouseDto {
        MouseDto {
            id: id.into(),
            position: [x, 18],
            speed: 5,
            facing: "right".into(),
            hp: 100,
            ..Default::default()
        }
    }
    fn scene() -> Arena {
        let mut enemy = mouse("runner", 415);
        enemy.seen_by = Some(vec!["first".into()]);
        let mut slow = mouse("slow", 412);
        slow.dash_cooldown = 3;
        let mut support = mouse("support", 406);
        support.facing = "left".into();
        Arena {
            round_id: "A".into(),
            turn_no: 12,
            mice: vec![mouse("first", 411), slow, support],
            enemy: vec![enemy],
            cells: (396..430).map(|x| [x, 18]).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn assigns_one_ready_partner_to_finish_after_ally_dash() {
        let a = scene();
        let mut bot = CustomsV2::default();
        let cmd = bot.decide(&a, Some([823; 2]));
        assert!(!cmd.recall);
        assert_eq!(cmd.mice.len(), 3);
        assert_eq!(cmd.mice[0].target.as_deref(), Some("runner"));
        let mut attacks = cmd.clone();
        attacks.mice.retain(|c| c.target.is_some());
        let orders = Watch::default().assign(&a, &attacks, [411, 411], 393);
        assert_eq!(orders.len(), 1);
        assert!(orders.contains_key("support"));
        let mut landings = HashSet::new();
        for order in &cmd.mice {
            let path = order.path.as_ref().unwrap();
            let landing = path[path.len() - 1 - usize::from(order.target.is_some())];
            assert!(landings.insert(landing));
            if order.id == "support" {
                assert!(order.target.is_none());
                assert!(landing[0] > 406);
            }
        }
        let mut next = a.clone();
        next.turn_no += 1;
        next.mice[0].position = [414, 18];
        next.mice[0].dash_cooldown = 3;
        next.mice[2].position = *cmd
            .mice
            .iter()
            .find(|c| c.id == "support")
            .unwrap()
            .path
            .as_ref()
            .unwrap()
            .last()
            .unwrap();
        next.mice[2].facing = "right".into();
        next.enemy[0].position = [418, 18];
        next.enemy[0].hp = 50;
        next.enemy[0].seen_by = Some(vec!["support".into()]);
        let follow = bot.decide(&next, Some([823; 2]));
        assert!(follow
            .mice
            .iter()
            .any(|c| c.id == "support" && c.target.as_deref() == Some("runner")));
    }

    #[test]
    fn ignores_immune_armored_lethal_and_distant_targets() {
        let mut a = scene();
        let mut w = Watch::default();
        a.enemy[0].hp = 40;
        a.enemy[0].immunity_turns = 1;
        assert!(w
            .assign(&a, &TeamCmd::default(), [411, 411], 393)
            .is_empty());
        a.enemy[0].immunity_turns = 0;
        a.enemy[0].equipment.armor = 1;
        assert!(w
            .assign(&a, &TeamCmd::default(), [411, 411], 393)
            .is_empty());
        a.enemy[0].equipment.armor = 0;
        let lethal = TeamCmd {
            mice: vec![MouseCmd {
                id: "first".into(),
                target: Some("runner".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(w.assign(&a, &lethal, [411, 411], 393).is_empty());
        a.enemy[0].position = [415, 31];
        assert!(w
            .assign(&a, &TeamCmd::default(), [411, 411], 393)
            .is_empty());
    }

    #[test]
    fn traffic_decays_and_round_change_clears_all_memory() {
        let mut a = scene();
        let mut w = Watch::default();
        for turn in 1..=4 {
            a.turn_no = turn;
            w.observe(&a, Variant::Customs2);
        }
        assert!(w.aim(&a.mice[0], 4, None).is_some());
        a.enemy.clear();
        a.turn_no = 25;
        w.observe(&a, Variant::Customs2);
        assert!(w.traffic.is_empty());
        a = scene();
        w.observe(&a, Variant::Customs2);
        w.attacked.insert("runner".into(), 12);
        a.round_id = "B".into();
        a.enemy.clear();
        a.turn_no = 1;
        w.observe(&a, Variant::Customs2);
        assert!(w.traffic.is_empty() && w.attacked.is_empty());
    }

    #[test]
    fn no_contacts_matches_ring_and_recall_threshold() {
        let mut a = scene();
        a.enemy.clear();
        let mut bot = CustomsV2::default();
        let mut ring = Patrol::default();
        let cmd = bot.decide(&a, Some([823; 2]));
        assert!(!cmd.recall);
        assert_eq!(
            serde_json::to_value(cmd.mice).unwrap(),
            serde_json::to_value(ring.ring(&a, Some([823; 2])).mice).unwrap()
        );
        a.turn_no += 1;
        a.mice.pop();
        assert!(bot.decide(&a, Some([823; 2])).recall);
        a.mice.clear();
        a.turn_no += 1;
        let wait = bot.decide(&a, Some([823; 2]));
        assert!(!wait.recall && wait.mice.is_empty());
    }
}

#[cfg(test)]
mod pursuit_tests {
    use super::*;
    #[test]
    fn recovering_mouse_yields_primary_to_a_ready_helper() {
        let mouse = |id: &str, x, cd| MouseDto {
            id: id.into(),
            position: [x, 18],
            facing: "right".into(),
            dash_cooldown: cd,
            hp: 50,
            ..Default::default()
        };
        let a = Arena {
            mice: vec![mouse("tired", 411, 2), mouse("ready", 403, 0)],
            enemy: vec![mouse("target", 413, 0)],
            ..Default::default()
        };
        let assign = |mut bot: CustomsV2| {
            bot.watch.observe(&a, Variant::Customs21);
            bot.watch.assign(&a, &TeamCmd::default(), [411; 2], 393)
        };
        assert!(assign(CustomsV2::customs22()).contains_key("tired"));
        let orders = assign(CustomsV2::trial23("recover23").unwrap());
        assert!(!orders.contains_key("tired"));
        assert!(orders.contains_key("ready"));
    }

    #[test]
    fn secondary_intercepts_when_ready_and_does_not_steal_a_primary_slot() {
        let m = |x: i32| MouseDto {
            id: x.to_string(),
            position: [x, 18],
            speed: 5,
            facing: "right".into(),
            hp: 50,
            ..Default::default()
        };
        let mut a = Arena {
            mice: vec![m(412), m(410), m(409)],
            enemy: vec![m(415)],
            cells: (405..420).map(|x| [x, 18]).collect(),
            ..Default::default()
        };
        a.enemy[0].walked = Some(vec![[413, 18], [414, 18], [415, 18]]);
        let assign = |a: &Arena, variant| {
            let mut w = Watch::default();
            w.observe(a, variant);
            w.assign(a, &TeamCmd::default(), [411; 2], 393)
        };
        assert_eq!(assign(&a, Variant::Customs2).len(), 1);
        let orders = assign(&a, Variant::Customs21);
        assert_eq!(orders.len(), 2);
        assert_eq!(orders["412"].position, [415, 18]);
        assert_eq!(orders["410"].position, [417, 18]);
        a.mice[1].dash_cooldown = 2;
        assert!(!assign(&a, Variant::Customs21).contains_key("410"));
        a.mice[1].dash_cooldown = 1;
        a.mice.pop();
        a.enemy.push(m(408));
        let orders = assign(&a, Variant::Customs21);
        assert_eq!(orders["412"].position, [415, 18]);
        assert_eq!(orders["410"].position, [408, 18]);
    }
}

#[cfg(test)]
mod genome_tests {
    use super::*;

    fn mouse(x: i32) -> MouseDto {
        MouseDto {
            id: x.to_string(),
            position: [x, 18],
            facing: "right".into(),
            hp: 100,
            speed: 5,
            ..Default::default()
        }
    }

    #[test]
    fn pursuit_cap_and_lead_survive_round_reset() {
        let mut a = Arena {
            mice: (407..411).map(mouse).collect(),
            enemy: vec![mouse(414)],
            cells: (400..420).map(|x| [x, 18]).collect(),
            ..Default::default()
        };
        a.enemy[0].hp = 70;
        a.enemy[0].walked = Some(vec![[412, 18], [413, 18], [414, 18]]);
        for cap in 1..=4 {
            let genes = Genome {
                pursuers: cap,
                lead_steps: 4,
                chase_hp: 70,
                ..Genome::default()
            };
            let mut bot = CustomsV2::with_genome(genes);
            for round in ["one", "two"] {
                a.round_id = round.into();
                bot.watch.observe(&a, Variant::Customs21);
                let orders = bot.watch.assign(&a, &TeamCmd::default(), [411; 2], 393);
                assert_eq!(orders.len(), cap as usize);
                assert_eq!(orders["410"].position, [414, 18]);
                assert_eq!(
                    orders.values().filter(|o| o.position == [418, 18]).count(),
                    cap as usize - 1
                );
            }
        }
    }

    #[test]
    fn selective_dash_skips_chip_damage_but_keeps_visible_finish() {
        let mut a = Arena {
            mice: vec![mouse(410)],
            enemy: vec![mouse(414)],
            cells: (400..420).map(|x| [x, 18]).collect(),
            ..Default::default()
        };
        a.enemy[0].facing = "left".into();
        a.enemy[0].seen_by = Some(vec!["410".into()]);
        let play = |a: &Arena, min_damage| {
            CustomsV2::with_genome(Genome {
                min_damage,
                ..Genome::default()
            })
            .run(a, Some([823; 2]), Variant::Customs21)
        };
        assert_eq!(play(&a, 0).mice[0].target.as_deref(), Some("414"));
        assert!(play(&a, 30).recall);
        a.enemy[0].hp = 20;
        assert_eq!(play(&a, 50).mice[0].target.as_deref(), Some("414"));
        a.enemy[0].seen_by = None;
        assert!(play(&a, 50).recall);
    }
}
