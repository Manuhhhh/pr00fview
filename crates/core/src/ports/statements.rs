//! Where the accepted statements of a target are kept. Adapters decide how.
use std::path::Path;

pub trait StatementBaseline {
    /// The `(name, normalized statement)` pairs accepted for `key`, the Rust target's path
    /// relative to the workspace root. `Ok(None)`: nothing was accepted yet. `Err(reason)`:
    /// something is stored but cannot be used (unreadable, corrupt, another version); it is
    /// never to be treated as "nothing accepted" or "unchanged".
    fn load(&self, key: &Path) -> Result<Option<Vec<(String, String)>>, String>;

    /// Replaces what was accepted for `key` with `entries`. An interrupted save must leave
    /// the previous baseline intact.
    fn save(&self, key: &Path, entries: &[(String, String)]) -> Result<(), String>;
}
