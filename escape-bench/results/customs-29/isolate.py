"""Construct a candidate-only patch and apply it against a fresh local snapshot."""
import difflib, hashlib, shutil, subprocess as sp, sys
from pathlib import Path
from run import ROOT
BASE=Path(sys.argv[1]).resolve()
assert BASE.name=='keep28'
DST=ROOT/'candidate'
SRC=Path('escape-bench/src')
assert (ROOT/'pick.txt').read_text().strip()=='wide28'
changes=['customs_v27.rs','customs_v28.rs','lineup.rs','pack.rs']
def diff(files):
    out=[]
    for name,new in files.items():
        path=(SRC/name).as_posix()
        before=(BASE/path).read_text()
        out.append(f'diff --git a/{path} b/{path}\n')
        out.extend(difflib.unified_diff(before.splitlines(True),new.splitlines(True),'a/'+path,'b/'+path))
    return ''.join(out)
full={n:(ROOT/SRC/n).read_text() for n in changes}
(ROOT/'screening.patch').write_bytes(diff(full).encode())
only=full.copy()
only['customs_v27.rs']=only['customs_v27.rs'].replace('    pub early_rally: bool,\n','')
v=only['customs_v28.rs']
v=v[:v.index('    pub fn rally_early28')] + v[v.index('    pub(crate) fn trial28'):]
v=v.replace('    pub fn rally_wide28', '    /// Opt-in trial. At speed 8 a free patrol can close from up to 47 cells.\n    pub fn rally_wide28')
only['customs_v28.rs']=v.rstrip()[:-1]+'''
    #[test]
    fn wide_patrol_only_extends_the_upper_distance_limit() {
        use crate::api::{Arena, MouseDto};
        use crate::customs_v27::{rally, rally_with_margin};
        let m = MouseDto { speed: 8, position: [0, 0], ..Default::default() };
        let mut a = Arena::default();
        for d in [17, 18, 31, 32, 47, 48] {
            let p = [d, 0];
            a.enemy = vec![MouseDto { position: p, immunity_turns: 1, ..Default::default() }];
            assert_eq!(rally(&a, &m), (18..=31).contains(&d).then_some(p));
            assert_eq!(rally_with_margin(&a, &m, 30), (18..=47).contains(&d).then_some(p));
            a.enemy[0].immunity_turns = 2;
            assert_eq!(rally_with_margin(&a, &m, 30), None);
        }
    }

    #[test]
    fn wide_patrol_turns_only_the_free_mouse_and_survives_round_reset() {
        use crate::api::{Arena, MouseDto};
        let mouse = |id: &str, x, cd| MouseDto {
            id: id.into(), position: [x, 18], facing: "right".into(),
            hp: 100, speed: 8, dash_cooldown: cd, ..Default::default()
        };
        let mut a = Arena {
            mice: vec![mouse("free", 411, 0), mouse("b", 469, 2), mouse("c", 485, 2)],
            enemy: vec![mouse("enemy", 371, 0)],
            cells: (400..=422).map(|x| [x, 18]).collect(),
            ..Default::default()
        };
        let mut base = Bot::by_name("customs28").unwrap();
        let mut trial = Bot::by_name("wide28").unwrap();
        let mut mask = Bot::by_name("m28-7").unwrap();
        for round in ["A", "B"] {
            a.round_id = round.into();
            let x = base.decide(&a, 900, 823);
            let y = trial.decide(&a, 900, 823);
            assert_eq!(x.mice, mask.decide(&a, 900, 823).mice);
            assert_eq!(x.mice[0].path.as_ref().unwrap().last(), Some(&[419, 18]));
            assert_eq!(y.mice[0].path.as_ref().unwrap().last(), Some(&[403, 18]));
            assert_eq!(x.mice[1..], y.mice[1..]);
        }
        a.round_id = "C".into();
        a.mice[0].dash_cooldown = 2;
        assert_eq!(base.decide(&a, 900, 823).mice, trial.decide(&a, 900, 823).mice);
    }
}
'''
v=only['pack.rs']
v=v[:v.index('            let early = next.early_rally')]+v[v.index('            let rally = if next.wide_rally'):]
only['pack.rs']=v.replace('(sweep.is_some() || early)','sweep.is_some()')
v=''.join(line for line in only['lineup.rs'].splitlines(True) if '"early28"' not in line)
# Keep the ordinal of every baseline entry, including the first one.
only['lineup.rs']=v.replace('60]', '59]').replace('"surveyor",\n];','"surveyor",\n    "wide28",\n];')
patch=ROOT/'wide28.patch'
assert 'early' not in diff(only)
patch.write_bytes(diff(only).encode())
for crate in ('escape-engine','escape-strategy','escape-bench'):
    for path in (BASE/crate/'src').rglob('*.rs'):
        rel=path.relative_to(BASE)
        if path.name not in changes: assert (ROOT/rel).read_bytes()==path.read_bytes()
        (DST/rel).parent.mkdir(exist_ok=True,parents=True)
        shutil.copyfile(path,DST/rel)
    if crate!='escape-engine':
        shutil.copyfile(BASE/crate/'Cargo.toml',DST/crate/'Cargo.toml')
rel=Path('escape-bench/results/customs-genome/balance-7x8/experiment-50.json')
(DST/rel).parent.mkdir(exist_ok=True,parents=True)
shutil.copyfile(BASE/rel,DST/rel)
shutil.copyfile(ROOT/'escape-bench/Cargo.lock',DST/'escape-bench/Cargo.lock')
# Explicit target prefix within the working directory. No Git index changes.
prefix=sp.check_output(['git','rev-parse','--show-prefix'],cwd=DST,text=True).strip().rstrip('/')
assert prefix.endswith('.game-bot/pvp-final-research/candidate')
top=Path(sp.check_output(['git','rev-parse','--show-toplevel'],cwd=DST,text=True).strip())
assert (top/prefix).resolve()==DST.resolve()
for flags in [['--check'],[]]:
    sp.run(['git','apply','--no-index','--whitespace=error','--directory='+prefix,*flags,str(patch)],cwd=top,check=True)
for name,new in only.items():
    assert (DST/SRC/name).read_text()==new
print('Applied and verified',hashlib.sha256(patch.read_bytes()).hexdigest())
