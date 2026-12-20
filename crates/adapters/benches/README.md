# Contract pipeline benchmark

`contracts` gives a reproducible reference for the three pure stages of the contract pipeline: `rust::parse_functions`, `lean::parse_theorems` and `link::link`. It reports timings only. It has no pass/fail thresholds and is not a CI gate.

## Quick path

1. From the workspace root, run:

   ```bash
   cargo bench --offline --locked -p verify-core --bench contracts
   ```

2. Check the `verified` lines. Each size asserts expected function, theorem and link counts before timing. A panic means the scanners or the generated inputs changed, not that performance changed.
3. Read `median` per stage and size. Record the toolchain (`rustc -V`), the machine and background load next to the numbers.

## Workloads

| Size | Functions | Theorems | Rust bytes | Lean bytes |
|------|-----------|----------|------------|------------|
| small | 64 | 16 | 3,523 | 2,189 |
| medium | 512 | 128 | 28,539 | 17,575 |
| large | 2,048 | 512 | 116,651 | 71,479 |

| Input | Decision |
|-------|----------|
| Generation | Pure code, no randomness: the same sizes always produce the same bytes. |
| Links | Theorem `j` names function `j`, so each theorem links to exactly one function. |
| Proofs | Every eighth proof is `sorry`, so `has_sorry` is exercised. |
| Noise | The Rust source ends with a `#[cfg(test)]` module the scanner must skip. |

## Method

| Step | Detail |
|------|--------|
| Setup | Build inputs and verify counts, lines and links before any timer starts. |
| Warmup | 3 discarded runs per stage and size. |
| Sampling | 15 samples. Each sample runs a fixed call count (`rust_reps`, `lean_reps`, `link_reps` in `SIZES`). |
| Result | Median per call. Min and max show the spread of the run. |
| Optimizer | Inputs and outputs pass through `std::hint::black_box`. |

Each timing includes allocating and dropping the returned `Vec`. Inputs are not cloned inside the timed loop.

## Interpretation

- Compare numbers only on the same machine, toolchain, load and profile. `cargo bench` builds optimized code; the bench prints a warning if debug assertions are on.
- Treat a difference smaller than the min–max spread of a run as noise. For performance claims, run before and after on the same machine, as `AGENTS.md` requires.
- Stages are timed separately, so a regression shows in its own row.
- `link` compares every function with every theorem. Its cost grows faster than the scanners as the sizes increase.

## Limits

- Inputs are synthetic with one idiom. Real Aeneas output and real Rust code will differ.
- The scanners are line-based spikes. The numbers describe these implementations, not a future parser.
- No CPU pinning, frequency control or isolation. Concurrent load skews medians.
- Results are not portable across machines or toolchains.

## Checklist

- [ ] `cargo bench` exits 0 and prints three stages for each of the three sizes (9 timing lines).
- [ ] `cargo clippy --offline --locked -p verify-core --bench contracts --no-deps -- -D warnings` exits 0.
- [ ] Toolchain, machine and load are recorded with the results.

## Pre-T3 reference

Optimized `bench` profile, rustc 1.99.1, x86_64 Linux, AMD Ryzen 9 5900HX (16 logical CPUs). No concurrent project builds during sampling; one-minute system load average at launch: 3.69. Medians per call from one run, in microseconds:

| Size | Rust scan | Lean scan | Link |
| --- | ---: | ---: | ---: |
| Small | 11.523 | 5.595 | 27.856 |
| Medium | 88.456 | 42.112 | 1,561.276 |
| Large | 351.989 | 176.839 | 24,159.957 |

From medium to large, both input counts grow 4× and linking takes about 15.5× longer. Investigate matching before optimizing the scanners. These are not Lean execution times, UI latencies or CI thresholds.
