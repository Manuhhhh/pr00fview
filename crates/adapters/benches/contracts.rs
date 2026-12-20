//! Reference benchmark for the contract pipeline in `verify-core`.
//!
//! Times the three pure stages (Rust function scan, Lean theorem scan, linking)
//! separately on deterministic synthetic inputs. Inputs are built and checked
//! before any timer starts. Run with:
//!
//!     cargo bench --offline --locked -p verify-core --bench contracts
//!
//! See `benches/README.md` for interpretation and limits.

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::{Duration, Instant};

use verify_core::{lean, link, rust};

/// Runs discarded before sampling, to settle caches and the allocator.
const WARMUP_RUNS: usize = 3;
/// Odd, so the median is one measured sample.
const SAMPLES: usize = 15;
/// Module qualifier Aeneas gives the generated Rust module.
const MODULE: &str = "m";

/// One deterministic workload. Theorem `j` names function `j`, so `theorems <= functions`.
struct Size {
    label: &'static str,
    functions: usize,
    theorems: usize,
    /// Calls per sample for each stage. Chosen so one sample lasts several milliseconds.
    rust_reps: u32,
    lean_reps: u32,
    link_reps: u32,
}

const SIZES: [Size; 3] = [
    Size {
        label: "small",
        functions: 64,
        theorems: 16,
        rust_reps: 2_000,
        lean_reps: 2_000,
        link_reps: 2_000,
    },
    Size {
        label: "medium",
        functions: 512,
        theorems: 128,
        rust_reps: 200,
        lean_reps: 200,
        link_reps: 100,
    },
    Size {
        label: "large",
        functions: 2_048,
        theorems: 512,
        rust_reps: 20,
        lean_reps: 20,
        link_reps: 2,
    },
];

fn main() {
    println!(
        "contracts benchmark (verify-core): {WARMUP_RUNS} warmup runs, {SAMPLES} samples, median per call"
    );
    if cfg!(debug_assertions) {
        println!(
            "warning: debug assertions are on; these timings are not comparable with release runs"
        );
    }

    for size in &SIZES {
        let &Size {
            label,
            functions,
            theorems,
            rust_reps,
            lean_reps,
            link_reps,
        } = size;

        let rust_src = rust_source(functions);
        let lean_src = lean_source(theorems);

        // Verify expected counts and links before any timer starts.
        let fns = rust::parse_functions(&rust_src);
        verify_functions(&fns, functions);
        let ths = lean::parse_theorems(&lean_src);
        verify_theorems(&ths, theorems);
        let linked = link::link(MODULE, &fns, &ths);
        assert_eq!(linked.len(), functions, "preserve uncontracted functions");
        verify_links(&linked, theorems);

        println!(
            "{label}: verified {functions} functions, {theorems} theorems, {} bytes Rust, {} bytes Lean",
            rust_src.len(),
            lean_src.len()
        );

        let t = time_calls(rust_reps, || rust::parse_functions(black_box(&rust_src)));
        report("rust_parse", label, rust_reps, &t);

        let t = time_calls(lean_reps, || lean::parse_theorems(black_box(&lean_src)));
        report("lean_parse", label, lean_reps, &t);

        let t = time_calls(link_reps, || {
            link::link(black_box(MODULE), black_box(&fns), black_box(&ths))
        });
        report("link", label, link_reps, &t);
    }
}

/// `functions` public functions, then a `#[cfg(test)]` module the scanner must skip.
/// Function `i` starts on line `4 * i + 1`.
fn rust_source(functions: usize) -> String {
    let mut s = String::new();
    for i in 0..functions {
        writeln!(s, "pub fn f{i}(x: i32, y: i32) -> i32 {{").unwrap();
        writeln!(s, "    x * {i} + y").unwrap();
        writeln!(s, "}}").unwrap();
        writeln!(s).unwrap();
    }
    s.push_str(
        "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    fn helper() -> i32 {\n        0\n    }\n}\n",
    );
    s
}

/// `theorems` contract blocks of 7 lines each, after a 4-line header.
/// Theorem `j` keyword sits on line `6 + 7 * j`. Every eighth proof is `sorry`.
fn lean_source(theorems: usize) -> String {
    let mut s = String::from("import Fixture\n\nopen Aeneas Aeneas.Std Result\n\n");
    for j in 0..theorems {
        let last = if has_sorry(j) { "sorry" } else { "scalar_tac" };
        writeln!(s, "/-- Contract of f{j}. -/").unwrap();
        writeln!(s, "theorem {MODULE}.f{j}_bounds (x : I32) :").unwrap();
        writeln!(s, "    {MODULE}.f{j} x ⦃ i => 0 ≤ i.val ⦄ := by").unwrap();
        writeln!(s, "  unfold {MODULE}.f{j}").unwrap();
        writeln!(s, "  step*").unwrap();
        writeln!(s, "  {last}").unwrap();
        writeln!(s).unwrap();
    }
    s
}

fn has_sorry(j: usize) -> bool {
    j.is_multiple_of(8)
}

fn verify_functions(fns: &[rust::RustFn], functions: usize) {
    assert_eq!(
        fns.len(),
        functions,
        "scanner must find exactly the public functions outside cfg(test)"
    );
    for (i, f) in fns.iter().enumerate() {
        assert_eq!(f.name, format!("f{i}"));
        assert_eq!(f.line, 4 * i + 1);
    }
}

fn verify_theorems(ths: &[lean::Theorem], theorems: usize) {
    assert_eq!(ths.len(), theorems, "scanner must find every theorem block");
    for (j, t) in ths.iter().enumerate() {
        assert_eq!(t.name, format!("{MODULE}.f{j}_bounds"));
        assert_eq!(t.line, 6 + 7 * j);
        assert_eq!(t.has_sorry, has_sorry(j));
        assert!(t.statement.contains(&format!("{MODULE}.f{j} x")));
    }
}

/// Theorem `j` links to function `j` only. Function `i` has one contract when `i < theorems`.
fn verify_links(linked: &[link::Linked], theorems: usize) {
    let mut total = 0;
    for (i, l) in linked.iter().enumerate() {
        assert_eq!(l.function.name, format!("f{i}"));
        let expected = usize::from(i < theorems);
        assert_eq!(l.contracts.len(), expected, "contracts of f{i}");
        if let Some(t) = l.contracts.first() {
            assert_eq!(t.name, format!("{MODULE}.f{i}_bounds"));
        }
        total += l.contracts.len();
    }
    assert_eq!(total, theorems, "total links");
}

struct Timing {
    median: Duration,
    min: Duration,
    max: Duration,
}

/// Per-call time: median, min and max over `SAMPLES` samples of `reps` calls each.
fn time_calls<T>(reps: u32, mut call: impl FnMut() -> T) -> Timing {
    for _ in 0..WARMUP_RUNS {
        run(reps, &mut call);
    }
    let mut per_call: Vec<Duration> = (0..SAMPLES).map(|_| run(reps, &mut call) / reps).collect();
    per_call.sort_unstable();
    Timing {
        median: per_call[SAMPLES / 2],
        min: per_call[0],
        max: per_call[SAMPLES - 1],
    }
}

fn run<T>(reps: u32, call: &mut impl FnMut() -> T) -> Duration {
    let start = Instant::now();
    for _ in 0..reps {
        black_box(call());
    }
    start.elapsed()
}

fn report(stage: &str, label: &str, reps: u32, t: &Timing) {
    let Timing { median, min, max } = t;
    println!(
        "contracts/{stage}/{label}: median {median:?} per call (min {min:?}, max {max:?}; {SAMPLES} samples x {reps} calls)"
    );
}
