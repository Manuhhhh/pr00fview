---
title: 0003 — Separate proof, freshness and human review
owner: TBD
sources:
  - Cargo.toml
  - crates/core/src/**
  - crates/adapters/src/**
  - crates/app/src/**
verified: d744267
status: draft
---

# 0003. Separate proof, freshness and human review

- **Status:** proposed
- **Date:** 2026-12-20
- **Deciders:** TBD
- **Affects:** Contract panel, coverage and review history

## Context

[Linking](../../crates/core/src/domain/link.rs) associates names. [Grading](../../crates/core/src/domain/verdict.rs) classifies Lean evidence; the [verification adapter](../../crates/adapters/src/verify.rs) collects it. Neither tells us whether the statement captures the intended Rust behavior.

## Decision

Preserve the proof observed on the snapshot. Compute freshness separately and bind human approval to the reviewed contract, source and evidence identity.

| Dimension | Proposed states | Authority |
|---|---|---|
| Proof | Unknown, Proved, HasSorry, Failed | Backend evidence and axiom policy |
| Freshness | Unknown, Current, Stale | Snapshot comparison and dependency index |
| Review | Pending, Approved, Rejected, NeedsAttention | Human decision and change detection |

Only report a current proof for **Proved + Current**. Never infer approval from that pair. Missing evidence after a successful check is a failure, not a proof. A changed contract requires renewed review even if Lean accepts it.

## Alternatives considered

T2's single status is convenient for display, but replacing a verdict with Stale hides what was proved on the previous snapshot.

## Consequences

Consumers must handle combinations rather than one badge. Preserve T2's snapshot verdicts during migration. Test that weakening an approved theorem produces NeedsAttention, not inherited approval, even when the new proof is current.
