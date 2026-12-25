---
title: Pr00fview architecture
owner: TBD
sources:
  - Cargo.toml
  - crates/core/src/**
  - crates/adapters/src/**
  - crates/app/src/**
verified: d744267
status: draft
---

# Pr00fview architecture

Pr00fview pairs Rust functions with Lean contracts for human review. See the [project README](../README.md) for local execution. The crate layout in 0001 is implemented in commit `d744267`. Every ADR below stays **proposed** until reviewed.

## Guides

- [The agent workflow](agent-workflow.md) · the words and how orchestration works

## Research

- [Agent integrations](agent-integrations.md) · proposal, not implemented

## Architecture decision records

- [0001 — Keep the verification engine independent of the editor](adr/0001-local-first-core.md) · proposed
- [0002 — Verify immutable revisions incrementally](adr/0002-incremental-verification.md) · proposed
- [0003 — Separate proof, freshness and human review](adr/0003-evidence-and-review.md) · proposed
- [0004 — Editing surface: minimal editor over Zed crates](adr/0004-editing-surface.md) · proposed
- [0005 — One module per operating system](adr/0005-platform-layer.md) · proposed

## Suggested adoption order

T1 (the domain boundary, see 0001) is in place and precedes T3. Introduce cache invalidation in T3, expose independent proof and freshness in T4, then bind review decisions in T7. CLI and MCP are possible later consumers, not MVP commitments.
