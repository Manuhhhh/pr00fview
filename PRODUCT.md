# Proofview

Proofview is a native desktop Rust application built with GPUI. Reviewers compare
Rust functions with the statements of Lean contracts found by name in a second
file. The CLI supplies the two paths and the Aeneas module.

The review window presents static links. It does not run Lean or decide whether
a contract is sufficient. A `sorry` marker describes the supplied proof text.
Keep those distinctions visible even when reading one pane in isolation.

The requested visual language is formal, compact and monochrome. The working
assumption is that readers compare both texts frequently and need to move
between functions without losing their place. Keep states legible without color.
