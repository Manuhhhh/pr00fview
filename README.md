# proofview

GPUI app for human review of AI-written Rust: shows each function next to the
Lean (Aeneas) theorems that state its contract.

- `crates/verify-core`: UI-free parsing and fn↔theorem linking (tested).
- `crates/app`: GPUI spike (read-only code view + contract panel).

Run the spike against the liquid-sim fixture:

    cargo run -p proofview -- ../bevy/src/sim/grid_index.rs ../bevy/verification/GridBounds.lean grid_index
