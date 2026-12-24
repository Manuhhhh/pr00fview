//! Concrete adapters for pr00fview-core: Rust and Lean analysis, the Aeneas/Lean
//! runner, and the filesystem. Depends on pr00fview-core; nothing depends on it except the app.
pub mod actions;
pub mod activation;
pub mod appearance;
pub mod baseline;
pub mod blood_contracts;
pub mod blood_tests;
mod bounded;
pub mod bun;
mod cache;
pub mod drafts;
#[cfg(unix)]
pub mod execution;
#[cfg(windows)]
#[path = "execution/unavailable.rs"]
pub mod execution;
pub mod explorer;
pub mod external;
pub mod files;
pub mod git;
pub mod github;
pub mod highlight;
pub mod icons;
pub mod lean;
pub mod link;
mod lsp;
pub mod markdown;
pub mod native_lsp;
pub mod navigation;
pub mod palettes;
mod panels;
pub mod picture;
mod platform;
pub mod preferences;
pub mod project_prefs;
pub mod reading;
pub mod recent;
#[cfg(unix)]
mod runner;
#[cfg(windows)]
#[path = "runner/unavailable.rs"]
mod runner;
pub mod rust;
mod rust_names;
pub mod rust_tests;
pub mod sha256;
pub mod sound;
pub mod sql;
pub mod supervisor;
#[cfg(unix)]
pub mod terminal;
#[cfg(windows)]
#[path = "terminal/unavailable.rs"]
pub mod terminal;
pub mod tla;
pub mod trust;
pub mod update;
pub mod verify;
pub mod vitest;
