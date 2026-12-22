//! Concrete adapters for pr00fview-core: Rust and Lean analysis, the Aeneas/Lean
//! runner, and the filesystem. Depends on pr00fview-core; nothing depends on it except the app.
pub mod baseline;
mod bounded;
mod cache;
pub mod execution;
pub mod explorer;
pub mod external;
pub mod files;
pub mod git;
pub mod github;
pub mod highlight;
pub mod lean;
pub mod link;
pub mod navigation;
pub mod picture;
pub mod preferences;
pub mod project_prefs;
pub mod reading;
pub mod recent;
mod runner;
pub mod rust;
pub mod sha256;
pub mod sound;
pub mod supervisor;
pub mod terminal;
pub mod tla;
pub mod verify;
pub mod vitest;
