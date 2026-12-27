//! Concrete adapters for pr00fview-core: Rust and Lean analysis, the Aeneas/Lean
//! runner, and the filesystem. Depends on pr00fview-core; nothing depends on it except the app.
pub mod acp;
pub mod actions;
pub mod activation;
pub mod appearance;
pub mod attachments;
pub mod baseline;
pub mod blood_contracts;
pub mod blood_tests;
mod bounded;
pub mod bun;
mod cache;
pub mod claude_sessions;
pub mod command_store;
pub mod drafts;
pub mod execution;
pub mod explorer;
pub mod extension_releases;
pub mod extension_repository;
pub mod extension_watch;
pub mod external;
pub mod files;
pub mod git;
pub mod github;
pub mod highlight;
pub mod icons;
pub mod instance;
pub mod lean;
pub mod link;
mod lsp;
pub mod markdown;
pub mod media;
pub mod native_lsp;
pub mod navigation;
pub mod notes;
pub mod palettes;
mod panels;
mod per_folder;
pub mod picture;
mod platform;
pub mod preferences;
pub mod profiles;
pub mod project_prefs;
pub mod reading;
pub mod recent;
mod repository_place;
#[cfg(unix)]
mod runner;
#[cfg(windows)]
#[path = "runner/windows.rs"]
mod runner;
pub mod rust;
mod rust_names;
pub mod rust_tests;
pub mod sha256;
pub mod sound;
pub mod sql;
#[path = "runner/staged.rs"]
mod staged;
pub mod supervisor;
pub mod task_list;
pub mod terminal;
pub mod tla;
pub mod trust;
pub mod update;
pub mod verify;
pub mod vitest;
// Its tests run on any system with a POSIX shell.
#[cfg(any(windows, all(test, target_os = "linux")))]
#[path = "runner/wsl.rs"]
mod wsl;
