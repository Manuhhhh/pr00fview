//! Where the service listens: a place only this user can reach.

use std::{collections::HashMap, ffi::OsString};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// The environment the service is found and started with.
pub type Env = HashMap<OsString, OsString>;

/// Shells must not believe they run inside an enclosing Herdr.
pub fn shell_env(env: &Env) -> Env {
    env.iter()
        .filter(|(name, _)| !name.to_string_lossy().starts_with("HERDR_"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shells_never_inherit_an_enclosing_herdr() {
        let env = Env::from([
            ("HERDR_PANE".into(), "1".into()),
            ("HOME".into(), "/h".into()),
        ]);
        assert_eq!(shell_env(&env), Env::from([("HOME".into(), "/h".into())]));
    }
}
