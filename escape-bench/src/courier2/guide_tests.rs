use super::*;
use crate::api::{MoveResult, TrapEventDto};

const SIZE: P2 = [31; 2];

fn lane() -> Arena {
    let mut a = Arena {
        round_id: "r1".into(),
        turn_no: 30,
        cells: (1..=15).map(|x| [x, 15]).collect(),
        mice: ["carrier", "scout"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| MouseDto {
                id: id.into(),
                position: [2 + 2 * i as i32, 15],
                speed: 5,
                hp: 100,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    a.mice[0].pocket.coins = 6;
    a
}

fn path<'a>(cmd: &'a TeamCmd, id: &str) -> &'a [P2] {
    cmd.mice
        .iter()
        .find(|c| c.id == id)
        .and_then(|c| c.path.as_deref())
        .unwrap_or_default()
}

fn ready(a: &Arena) -> Cartographer {
    let mut bot = Cartographer::escorted(Escort::Guide);
    bot.map.init(a, SIZE);
    for x in 3..=4 {
        let i = bot.map.idx([x, 15]);
        bot.map.cells[i].crossed = true;
    }
    bot
}

#[test]
fn scout_opens_a_corridor_and_only_actual_steps_are_confirmed() {
    let mut a = lane();
    let mut bot = ready(&a);
    let cmd = bot.decide(&a, SIZE, 400);
    assert_eq!(path(&cmd, "carrier"), &[[3, 15], [4, 15]]);
    assert_eq!(path(&cmd, "scout").last(), Some(&[9, 15]));
    assert!(!bot.map.cells[bot.map.idx([5, 15])].crossed);
    assert!(bot.map.cells.iter().all(|c| !c.busy));
    a.turn_no += 1;
    a.mice[0].position = [4, 15];
    a.mice[1].position = [6, 15];
    a.moves = vec![
        MoveResult {
            action: "move".into(),
            mouse_id: "carrier".into(),
            alive: true,
            completed: true,
            steps: 2,
            requested: 2,
            position: [4, 15],
            ..Default::default()
        },
        MoveResult {
            action: "move".into(),
            mouse_id: "scout".into(),
            alive: true,
            reason: "trap".into(),
            steps: 2,
            requested: 5,
            position: [6, 15],
            ..Default::default()
        },
    ];
    a.trap_events = vec![TrapEventDto {
        kind: "hatch".into(),
        position: [6, 15],
        mouse_id: "scout".into(),
    }];
    let cmd = bot.decide(&a, SIZE, 399);
    assert_eq!(bot.guide_stats().unwrap().probes, 1);
    assert!(bot.map.cells[bot.map.idx([5, 15])].crossed);
    assert!(!bot.map.cells[bot.map.idx([7, 15])].crossed);
    assert!(path(&cmd, "carrier").contains(&[6, 15]));
    a.turn_no += 1;
    a.moves.truncate(1);
    a.moves[0].requested = path(&cmd, "carrier").len() as u32;
    a.moves[0].steps = a.moves[0].requested;
    a.mice[0].position = *path(&cmd, "carrier").last().unwrap();
    a.moves[0].position = a.mice[0].position;
    a.trap_events.clear();
    bot.decide(&a, SIZE, 398);
    let stats = bot.guide_stats().unwrap();
    assert_eq!((stats.followed, stats.hatch_passes), (1, 1));
}

#[test]
fn only_screen_can_send_a_side_scout_and_never_delay_twice_in_a_row() {
    let mut a = lane();
    a.mice[1].position = [3, 14];
    let mut strict = Cartographer::escorted(Escort::Guide);
    assert!(!path(&strict.decide(&a, SIZE, 400), "carrier").is_empty());
    let mut screen = Cartographer::escorted(Escort::Screen);
    let cmd = screen.decide(&a, SIZE, 400);
    assert!(path(&cmd, "carrier").is_empty());
    assert_eq!(path(&cmd, "scout").first(), Some(&[3, 15]));
    a.turn_no += 1;
    assert!(!path(&screen.decide(&a, SIZE, 399), "carrier").is_empty());
    assert_eq!(screen.guide_stats().unwrap().pairs, 1);
}

#[test]
fn no_probes_when_loaded_scout_deadline_heal_or_cap_make_them_unhelpful() {
    for case in 0..4 {
        let mut a = lane();
        let mut remaining = 400;
        match case {
            0 => a.mice[1].pocket.coins = 6,
            1 => remaining = 8,
            2 => {
                a.mice[1].hp = 50;
                a.mice[1].pocket.cheese = 1;
            }
            _ => a.mice[0].equipment.cap = 1,
        }
        let mut bot = ready(&a);
        bot.decide(&a, SIZE, remaining);
        assert_eq!(bot.guide_stats().unwrap().pairs, 0);
    }
}

#[test]
fn last_safe_turn_allows_crossing_but_not_stopping() {
    let mut a = lane();
    a.mice.truncate(1);
    let mut bot = Cartographer::escorted(Escort::Window);
    a.trap_events.push(TrapEventDto {
        kind: "hatch".into(),
        position: [7, 15],
        ..Default::default()
    });
    assert_eq!(
        path(&bot.decide(&a, SIZE, 200), "carrier").last(),
        Some(&[7, 15])
    );
    a.trap_events.clear();
    a.turn_no += 3;
    assert_eq!(
        path(&bot.decide(&a, SIZE, 197), "carrier").last(),
        Some(&[6, 15])
    );
    a.mice[0].position = [4, 15];
    assert!(path(&bot.decide(&a, SIZE, 197), "carrier").contains(&[7, 15]));
    a.turn_no += 1;
    assert!(!path(&bot.decide(&a, SIZE, 196), "carrier").contains(&[7, 15]));
}

#[test]
fn skipped_frames_drop_confirmation_and_round_reset_keeps_only_the_mode() {
    let mut a = lane();
    let mut bot = ready(&a);
    bot.decide(&a, SIZE, 400);
    assert_eq!(bot.guide_stats().unwrap().pairs, 1);
    a.turn_no += 2;
    a.moves.push(MoveResult {
        action: "move".into(),
        mouse_id: "scout".into(),
        requested: 5,
        steps: 5,
        completed: true,
        ..Default::default()
    });
    a.mice.truncate(1);
    bot.decide(&a, SIZE, 398);
    assert_eq!(bot.guide_stats().unwrap().probes, 0);
    a.round_id = "r2".into();
    bot.decide(&a, SIZE, 400);
    assert_eq!(bot.guide_stats().unwrap().pairs, 0);
}

#[test]
fn guard_limits_delay_unless_one_hatch_could_end_the_run() {
    for (hp, coins, prefix, expected) in [
        (100, 3, 3, 0),
        (100, 4, 3, 1),
        (100, 7, 2, 0),
        (50, 1, 2, 1),
    ] {
        let mut a = lane();
        a.mice[0].hp = hp;
        a.mice[0].pocket.coins = coins;
        let mut bot = Cartographer::escorted(Escort::Guard);
        bot.map.init(&a, SIZE);
        for x in 3..3 + prefix {
            let i = bot.map.idx([x, 15]);
            bot.map.cells[i].crossed = true;
        }
        bot.decide(&a, SIZE, 400);
        assert_eq!(
            bot.guide_stats().unwrap().pairs,
            expected,
            "{hp} {coins} {prefix}"
        );
    }
}

#[test]
fn near_reconsiders_the_distant_hatch_after_the_first_move() {
    let mut a = lane();
    a.mice.truncate(1);
    a.mice[0].speed = 3;
    a.cells.extend((2..=7).map(|x| [x, 13]));
    a.cells.extend([[2, 14], [7, 14]]);
    a.walls.extend((3..=6).map(|x| [x, 14]));
    let decide = |mode| {
        let mut bot = Cartographer::escorted(mode);
        bot.map.init(&a, SIZE);
        let i = bot.map.idx([6, 15]);
        bot.map.cells[i].hatch = a.turn_no + 1;
        bot.decide(&a, SIZE, 400)
    };
    assert_eq!(
        path(&decide(Escort::Near), "carrier").first(),
        Some(&[3, 15])
    );
    assert_eq!(
        path(&decide(Escort::Screen), "carrier").first(),
        Some(&[2, 14])
    );
}
