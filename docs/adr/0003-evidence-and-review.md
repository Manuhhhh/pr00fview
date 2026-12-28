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

## Implemented so far: statement changes

One part of the Review dimension exists, narrower than `NeedsAttention`: a **statement-change signal**. Pr00fview stores the statements the user accepted in `.pr00fview/baseline/` and shows, per theorem, `Sin base`, `Sin cambios`, `Cambió`, `Nuevo` or `Ambiguo`, plus the `Desaparecidos` of the file (odd/tasks/weakened-theorems.md, T7a). It is a separate badge: `Standing`, `Coverage` and the worst-of rule are untouched.

Scope and non-goals:

- It compares normalized text (Lean comments removed, whitespace collapsed). It does not say a theorem got *weaker*. Text cannot decide that; only Lean proving that the new statement implies the old one could, and that backend path does not exist.
- Accepting a baseline is not an approval of the contract, and a proof is still not a review of sufficiency. There is no `Approved` or `Rejected` state yet, so the test "weakening an approved theorem produces NeedsAttention" above is still open.
- Names match exactly; a rename is a removal plus a new theorem. Names that repeat are `Ambiguous`.
- A missing baseline is `Sin base`, never unchanged. A corrupt, unreadable or other-version baseline is an error with its reason.
- The baseline is trusted like the checkout and the result cache: whoever can write `.pr00fview/` can hide a change.
- Not done: a heuristic for probable weakening, the Lean implication check, a baseline from git history or tied to a reviewer's approval, and listing `example`, which has no name (the scanner reports it, and nothing shows that report yet).
- A verdict names a theorem, not a file. `private` theorems take no verdict, and a name that two linked theorems declare differently is never `Proved`. A duplicate whose other declaration is linked to no function is not detected yet: the review keeps only linked theorems.
- Baselines accepted before names carried their namespaces show namespaced theorems as removed plus new.
