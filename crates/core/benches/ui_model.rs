//! Reference benchmark for the models the UI recomputes: `review_states` and `Buffer`.
//!
//!     cargo bench --locked -p proofview-core --bench ui_model
//!
//! Inputs are deterministic and checked before any timer starts. Timings only: no thresholds,
//! not a CI gate. It does not measure GPUI rendering. See `benches/README.md`.
use std::hint::black_box;
use std::time::{Duration, Instant};

use proofview_core::{
    application::{review::Review, standing::review_states},
    domain::{
        buffer::Buffer,
        link::Linked,
        standing::Standing,
        symbols::{RustFn, Theorem},
        verdict::{Status, Verdict},
    },
};

const WARMUP_RUNS: usize = 3;
/// Odd, so the median is one measured sample.
const SAMPLES: usize = 15;

fn main() {
    if cfg!(debug_assertions) {
        println!("warning: debug assertions are on; not comparable with release runs");
    }
    for (label, contracts, reps) in [
        ("small", 16, 2_000),
        ("medium", 128, 100),
        ("large", 512, 10),
    ] {
        let review = review(contracts);
        let verdicts = verdicts(contracts);
        let states = review_states(&review, &verdicts);
        assert_eq!(states.functions.len(), contracts);
        assert!(
            states
                .contracts
                .iter()
                .flatten()
                .all(|c| c.standing != Standing::Unverified)
        );
        let t = time(reps, || {
            review_states(black_box(&review), black_box(&verdicts))
        });
        report("review_states", label, contracts, reps, &t);
    }
    for (label, lines, reps) in [("100 lines", 100, 2_000), ("10000 lines", 10_000, 20)] {
        let text = "let x = 1; // é\n".repeat(lines - 1) + "end";
        let mut buffer = Buffer::new(text);
        assert_eq!(buffer.line_count(), lines);
        buffer.select_all();
        buffer.set_cursor(buffer.text().len());
        let t = time(reps, || buffer.line_count());
        report("buffer.line_count", label, lines, reps, &t);
        let t = time(reps, || buffer.line_col());
        report("buffer.line_col@end", label, lines, reps, &t);
        let t = time(reps, || buffer.modified());
        report("buffer.modified (clean)", label, lines, reps, &t);
        let t = time(reps, || {
            buffer.move_up(false);
            buffer.move_down(false);
        });
        report("buffer.move_up+down@end", label, lines, reps, &t);
    }
}

fn review(contracts: usize) -> Review {
    Review {
        source: String::new(),
        linked: (0..contracts)
            .map(|i| Linked {
                function: RustFn {
                    name: format!("f{i}"),
                    line: i + 1,
                },
                contracts: vec![Theorem {
                    name: format!("m.f{i}_bounds"),
                    line: 1,
                    statement: String::new(),
                    has_sorry: false,
                }],
            })
            .collect(),
        source_spans: Vec::new(),
        statement_spans: Vec::new(),
    }
}

fn verdicts(contracts: usize) -> Vec<Verdict> {
    (0..contracts)
        .map(|i| Verdict {
            theorem: format!("m.f{i}_bounds"),
            status: Status::Proved,
            detail: String::new(),
            axioms: Vec::new(),
        })
        .collect()
}

struct Timing {
    median: Duration,
    min: Duration,
    max: Duration,
}

fn time<T>(reps: u32, mut call: impl FnMut() -> T) -> Timing {
    let mut run = || {
        let start = Instant::now();
        for _ in 0..reps {
            black_box(call());
        }
        start.elapsed() / reps
    };
    for _ in 0..WARMUP_RUNS {
        run();
    }
    let mut per_call: Vec<Duration> = (0..SAMPLES).map(|_| run()).collect();
    per_call.sort_unstable();
    Timing {
        median: per_call[SAMPLES / 2],
        min: per_call[0],
        max: per_call[SAMPLES - 1],
    }
}

fn report(stage: &str, label: &str, size: usize, reps: u32, t: &Timing) {
    let Timing { median, min, max } = t;
    println!(
        "ui_model/{stage}/{label} (n={size}): median {median:?} per call (min {min:?}, max {max:?}; {SAMPLES} samples x {reps} calls)"
    );
}
