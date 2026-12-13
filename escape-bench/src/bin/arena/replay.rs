use escape_bench::{
    api::{Arena, P2},
    engine::{Event, World},
    obs::observe,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufWriter, Write},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Config {
    pub seat: usize,
    pub path: String,
}

#[derive(Serialize)]
struct Delivery<'a> {
    mouse: &'a str,
    position: P2,
    coins: u32,
}

#[derive(Serialize)]
struct Turn<'a> {
    tick: u32,
    size: P2,
    observation: Arena,
    deliveries: Vec<Delivery<'a>>,
}

/// Keep recording outside the strategy input. Each frame is the observed
/// state after the engine resolves one turn, with the seat's own exits.
pub(super) struct Writer {
    seat: usize,
    stream: BufWriter<File>,
}

impl Writer {
    pub fn open(config: &Config, ranked_seats: usize) -> Self {
        assert!(
            config.seat < ranked_seats,
            "replay seat must be in the ranked lineup"
        );
        let file = File::create(&config.path).expect("create replay file");
        Self {
            seat: config.seat,
            stream: BufWriter::new(file),
        }
    }

    pub fn turn(&mut self, world: &World, events: &[Event]) {
        let deliveries = events
            .iter()
            .filter(|event| event.team == self.seat && event.kind == "evacuate")
            .map(|event| Delivery {
                mouse: &event.mouse,
                position: [event.pos.0, event.pos.1],
                coins: world
                    .mice
                    .iter()
                    .find(|mouse| mouse.id == event.mouse)
                    .expect("evacuated mouse")
                    .coins,
            })
            .collect();
        let frame = Turn {
            tick: world.turn,
            size: [world.p.map_size; 2],
            observation: observe(world, self.seat),
            deliveries,
        };
        serde_json::to_writer(&mut self.stream, &frame).expect("write replay frame");
        self.stream.write_all(b"\n").expect("write replay newline");
    }

    pub fn finish(mut self) {
        self.stream.flush().expect("flush replay file");
    }
}
