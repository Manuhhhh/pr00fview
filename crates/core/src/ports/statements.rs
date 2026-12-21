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

    /// Whether `undo` has something to restore: the last `save` for `key` kept what was there
    /// before it. `Err(reason)` when that kept copy exists but cannot be used.
    fn has_previous(&self, key: &Path) -> Result<bool, String>;

    /// Puts back what `key` held before the last `save` (including "nothing accepted") and
    /// forgets it, so only one level can be undone. `Err` when there is nothing to undo or the
    /// kept copy is unusable; the current baseline is then left untouched.
    fn undo(&self, key: &Path) -> Result<(), String>;
}
