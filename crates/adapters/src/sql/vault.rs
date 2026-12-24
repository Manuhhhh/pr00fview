//! Where the passwords the user asks to keep are: the keyring of the system, encrypted.
//! The program's own files only say that there is one.
#[cfg(target_os = "linux")]
#[path = "vault/secret_service.rs"]
mod system;

/// What a password is for. It is only given back for the very same server and user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Login {
    pub host: String,
    pub port: String,
    pub user: String,
    pub database: String,
}

/// May wait for the user: never called on the window's thread.
pub trait Vault: Send + Sync {
    fn read(&self, login: &Login) -> Result<Option<String>, String>;
    fn save(&self, login: &Login, password: &str) -> Result<(), String>;
    fn forget(&self, login: &Login) -> Result<(), String>;
}

/// The keyring of the system. On Linux, the Secret Service of the desktop: GNOME Keyring,
/// KWallet or KeePassXC. Elsewhere there is none yet, and every password is asked for.
pub struct Keyring;

#[cfg(not(target_os = "linux"))]
const MISSING: &str = "there is no keyring for this system yet";

#[cfg(not(target_os = "linux"))]
impl Vault for Keyring {
    fn read(&self, _: &Login) -> Result<Option<String>, String> {
        Err(MISSING.into())
    }

    fn save(&self, _: &Login, _: &str) -> Result<(), String> {
        Err(MISSING.into())
    }

    fn forget(&self, _: &Login) -> Result<(), String> {
        Err(MISSING.into())
    }
}
