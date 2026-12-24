//! Port: the program behind an extension's own panel, alive while its project is open.
use crate::domain::surface::{Event, Update};

pub type Woken = Box<dyn Fn() + Send + Sync>;

pub trait PanelProgram: Send + Sync {
    /// The id its permission is stored under.
    fn id(&self) -> &str;

    /// Starts it, to speak `language` (`en` or `es`). Blocking; refuses without permission.
    /// `woken` is called from another thread whenever there is something new to read, or the
    /// program ended.
    fn start(&self, language: &str, woken: Woken) -> Result<Box<dyn PanelSession>, String>;
}

/// A running program. Dropping it stops the program.
pub trait PanelSession: Send + Sync {
    /// Tells what the user did. Never blocks.
    fn send(&self, event: Event) -> Result<(), String>;

    /// What it sent since the last call, in order. Never blocks.
    fn poll(&self) -> Vec<Update>;

    /// Why it stopped, if it did.
    fn problem(&self) -> Option<String>;

    /// Kills it and its process group. Safe to call twice.
    fn stop(&self);
}
