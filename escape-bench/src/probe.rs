//! Experimental hypothesis for the local generator. Test open plazas by
//! stopping on them. Never report a hypothesis as confirmed terrain.
use escape_bench::{
    api::{Arena, MouseCmd, P2},
    engine::TeamCmd,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
pub struct Probe {
    floor: BTreeSet<P2>,
    visited: BTreeSet<P2>,
    candidates: BTreeSet<P2>,
}
impl Probe {
    pub fn apply(&mut self, a: &Arena, cmd: &mut TeamCmd) {
        let mut changed = BTreeSet::new();
        for &p in &a.cells {
            if self.floor.insert(p) {
                changed.insert(p);
            }
        }
        for p in &a.walls {
            if self.floor.remove(p) {
                changed.insert(*p);
            }
        }
        for [x, y] in changed {
            for i in x - 1..=x + 1 {
                for j in y - 1..=y + 1 {
                    let p = [i, j];
                    if !self.visited.contains(&p)
                        && (i - 1..=i + 1)
                            .all(|u| (j - 1..=j + 1).all(|v| self.floor.contains(&[u, v])))
                    {
                        self.candidates.insert(p);
                    } else {
                        self.candidates.remove(&p);
                    }
                }
            }
        }
        let mut occupied = BTreeSet::new();
        for m in &a.mice {
            self.visited.insert(m.position);
            self.candidates.remove(&m.position);
            occupied.insert(m.position);
        }
        for m in &a.enemy {
            occupied.insert(m.position);
        }
        for c in &cmd.mice {
            if let Some(q) = c.path.as_ref().and_then(|v| v.last()) {
                occupied.insert(*q);
            }
        }
        if self.candidates.is_empty() {
            return;
        }
        for m in &a.mice {
            let mut prev = BTreeMap::from([(m.position, m.position)]);
            let mut q = VecDeque::from([(m.position, 0)]);
            while let Some((p @ [x, y], d)) = q.pop_front() {
                if self.candidates.contains(&p) && !occupied.contains(&p) {
                    let mut path = vec![p];
                    let mut k = p;
                    while prev[&k] != m.position {
                        k = prev[&k];
                        path.push(k);
                    }
                    path.reverse();
                    cmd.mice.retain(|c| c.id != m.id);
                    cmd.mice.push(MouseCmd {
                        id: m.id.clone(),
                        path: Some(path),
                        ..Default::default()
                    });
                    occupied.insert(p);
                    break;
                }
                if d < m.speed {
                    for v in [[x + 1, y], [x - 1, y], [x, y + 1], [x, y - 1]] {
                        if self.floor.contains(&v) && !prev.contains_key(&v) {
                            prev.insert(v, p);
                            q.push_back((v, d + 1));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn try_only_observed_plaza_once() {
    use escape_bench::api::MouseDto;
    let mut probe = Probe::default();
    let mut a = Arena {
        cells: (0..3).flat_map(|x| (0..3).map(move |y| [x, y])).collect(),
        mice: vec![MouseDto {
            id: "a".into(),
            position: [0, 1],
            speed: 5,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut cmd = TeamCmd::default();
    let last = a.cells.pop().unwrap();
    probe.apply(&a, &mut cmd);
    assert!(cmd.mice.is_empty());
    a.cells.push(last);
    probe.apply(&a, &mut cmd);
    assert_eq!(cmd.mice[0].path, Some(vec![[1, 1]]));
    a.mice[0].position = [1, 1];
    cmd.mice.clear();
    probe.apply(&a, &mut cmd);
    a.mice[0].position = [0, 1];
    probe.apply(&a, &mut cmd);
    assert!(cmd.mice.is_empty());
}
