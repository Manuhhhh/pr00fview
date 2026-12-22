---
title: 0001 — Keep the verification engine independent of the editor
owner: TBD
sources:
  - Cargo.toml
  - crates/core/src/**
  - crates/adapters/src/**
  - crates/app/src/**
verified: d744267
status: draft
---

# 0001. Keep the verification engine independent of the editor

- **Status:** proposed
- **Date:** 2026-12-20
- **Deciders:** TBD
- **Affects:** Desktop, future CLI and agent integrations

## Context

The [workspace](../../Cargo.toml) contains an app, a [dependency-free core](../../crates/core/src/lib.rs) and [adapters](../../crates/adapters/src/lib.rs). The original `verify-core` crate owned a concrete liquid-sim runner; that runner now sits in the adapters behind the check port. Reviewing larger projects should not require a server, and automation should not need a window.

## Decision

Use a local modular monolith. The composition root wires adapters to application ports. Dependencies point inward: the domain owns symbols, contracts and evidence; application use cases own orchestration. Sessions and revisions are not built yet (T3). Neither the domain nor the application imports GPUI, editor types, storage drivers or subprocess APIs.

```mermaid
flowchart LR
  clients["Desktop / future CLI / future MCP"] --> sessions["Workspace and review sessions"]
  sessions --> domain["Contracts and evidence"]
  sessions --> ports["Analysis, verification and storage ports"]
  adapters["Rust analyzer / Aeneas and Lean runner / local store"] -->|implement| ports
  ports --> domain
```

Start with modules. Extract crates only for independent consumers or dependency isolation: `pr00fview-core` has no dependencies, and `cargo tree -p pr00fview-core` checks it. The fixture-specific runner sits behind the `CheckBackend` port (`crates/adapters/src/runner.rs`); fixture paths stay in `crates/adapters/src/verify.rs`. Keep Zed optional pending the licensing and build-time spike.

## Alternatives considered

Microservices add deployment and network coordination without reducing local proof work. Embedding verification in the editor would force automation to depend on the UI.

## Consequences

A headless test can drive the same use case as the desktop with fake adapters. Maintaining ports costs translation code. Verify dependency direction with `cargo tree -p pr00fview-core`, which must list no dependencies. Only run explicitly trusted projects: staging is not a security sandbox.
