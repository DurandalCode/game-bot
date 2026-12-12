use super::routing::Draft;
use super::*;
use crate::Kind;

fn movement(action: &Action, dash_phase: bool) -> &[Pos] {
    match action {
        Action::Dash { path, .. } if dash_phase => &path[..path.len() - 1],
        Action::Move(path) if !dash_phase => path,
        _ => &[],
    }
}
impl WorldModel {
    pub(super) fn coordinate(&self, state: &State, plan: &Plan, drafts: &[Draft]) -> Vec<Order> {
        let mut orders: Vec<_> = self
            .mice
            .iter()
            .map(|a| Order {
                mouse_id: a.mouse.id.clone(),
                choice: None,
                action: Action::Wait,
                expected_endpoint: a.mouse.pos,
            })
            .collect();
        let mut reserved = BTreeSet::new();
        for &idx in &plan.choices {
            let Some(opt) = state.options.get(idx) else {
                continue;
            };
            let o = &mut orders[opt.mouse];
            if o.choice.is_some() {
                continue;
            }
            if !matches!(opt.kind, Kind::Enemy | Kind::Exit) && !reserved.insert(opt.target) {
                continue;
            }
            o.choice = Some(idx);
            o.action = drafts[idx].action.clone();
        }
        let enemies: BTreeSet<_> = self
            .enemies
            .values()
            .filter(|e| e.turn == self.now)
            .map(|e| e.value.pos)
            .collect();
        for dash_phase in [true, false] {
            // Plan legal prefixes BEFORE submission. Shortest moving contender
            // has priority. Break exact ties by stable ID so the server won't
            // shorten all tied contenders. Never shorten a dash into an invalid
            // attack: withdraw it and re-evaluate its now stationary origin.
            loop {
                let mut groups = BTreeMap::<Pos, Vec<(usize, usize)>>::new();
                for (i, o) in orders.iter().enumerate() {
                    let v = movement(&o.action, dash_phase);
                    groups
                        .entry(v.last().copied().unwrap_or(o.expected_endpoint))
                        .or_default()
                        .push((v.len(), i));
                }
                let mut changes = vec![];
                for (p, mut group) in groups {
                    if group.len() == 1 && !enemies.contains(&p) {
                        continue;
                    }
                    group.sort_unstable();
                    let fixed = group[0].0 == 0 || enemies.contains(&p);
                    for &(len, i) in group.iter().skip(usize::from(!fixed)) {
                        if len > 0 {
                            changes.push(i)
                        }
                    }
                }
                if changes.is_empty() {
                    break;
                }
                for i in changes {
                    match &mut orders[i].action {
                        Action::Move(v) if !dash_phase => {
                            v.pop();
                            if v.is_empty() {
                                orders[i].action = Action::Wait;
                            }
                        }
                        Action::Dash { .. } if dash_phase => {
                            orders[i].action = Action::Wait;
                        }
                        _ => unreachable!(),
                    }
                }
            }
            for o in &mut orders {
                if let Some(&p) = movement(&o.action, dash_phase).last() {
                    o.expected_endpoint = p;
                }
            }
        }
        orders
    }
}
