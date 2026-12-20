---
title: 0002 — Verify immutable revisions incrementally
owner: TBD
sources:
  - Cargo.toml
  - crates/core/src/**
  - crates/adapters/src/**
  - crates/app/src/**
verified: d744267
status: draft
---

# 0002. Verify immutable revisions incrementally

- **Status:** proposed
- **Date:** 2026-12-20
- **Deciders:** TBD
- **Affects:** Workspace, scheduling and T3 cache

## Context

[T2](../../crates/adapters/src/verify.rs) stages four files per run. Freshness compares their bytes in `Freshness::verdicts_against` (core, opaque to callers), reached through `Run::verdicts_against` and the adapter's `Run::verdicts_at`. The external toolchain is shared. There is no persistent cache or dependency graph yet.

## Decision

A session captures immutable inputs and a revision ID. On change, invalidate the changed node and its reverse dependency closure. If an edge is uncertain, invalidate the enclosing module or workspace. Schedule at the smallest unit the backend can actually rebuild, initially the whole fixture.

Key reusable evidence by source, contract, transitive inputs, extraction configuration, toolchain and trust policy. Use a canonical encoding and version the key format. Unknown inputs mean a cache miss. Do not reuse process failures as proofs.

Bound concurrency, deduplicate equal keys and prioritize visible contracts. Publish typed completion events with the revision and key. Only update the current view if **both** still match. Cancellation saves work but is not a correctness guarantee.

## Alternatives considered

Rechecking everything on every edit wastes work. Hashing only a function misses changes in its callees and imported proofs.

## Consequences

The index and invalidation logic add complexity. Test that a changed callee invalidates its callers but not unrelated modules, and that a late result for revision A cannot overwrite B. Measure queue time, peak memory and cache hits before choosing limits. SQLite and BLAKE3 are candidates, not requirements.
