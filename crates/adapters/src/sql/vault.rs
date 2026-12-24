//! Where the passwords the user asks to keep are: the keyring of the system, encrypted.
//! The program's own files only say that there is one.
use std::{collections::HashMap, time::Duration};

use oo7::dbus::{Collection, Error, Service};

/// Long enough to write the password of the keyring when it is locked.
const PATIENCE: Duration = Duration::from_secs(120);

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

/// The Secret Service of the desktop: GNOME Keyring, KWallet or KeePassXC.
pub struct Keyring;

fn attributes(login: &Login) -> HashMap<&str, &str> {
    HashMap::from([
        ("application", "pr00fview"),
        ("type", "sql"),
        ("host", &login.host),
        ("port", &login.port),
        ("user", &login.user),
        ("database", &login.database),
    ])
}

/// The keyring, unlocked. What goes to it and comes back is encrypted on the way too.
async fn keyring() -> Result<Collection, Error> {
    let keyring = Service::encrypted().await?.default_collection().await?;
    if keyring.is_locked().await? {
        keyring.unlock(None).await?;
    }
    Ok(keyring)
}

fn wait<T>(work: impl Future<Output = Result<T, Error>>) -> Result<T, String> {
    smol::block_on(smol::future::or(
        async { work.await.map_err(|e| e.to_string()) },
        async {
            smol::Timer::after(PATIENCE).await;
            Err("the keyring did not answer".into())
        },
    ))
}

impl Vault for Keyring {
    fn read(&self, login: &Login) -> Result<Option<String>, String> {
        let secret = wait(async {
            let found = keyring().await?.search_items(&attributes(login)).await?;
            match found.first() {
                Some(item) => Ok(Some(item.secret().await?)),
                None => Ok(None),
            }
        })?;
        let text = |secret: oo7::Secret| String::from_utf8(secret.as_bytes().to_vec());
        let text = secret.map(text).transpose();
        text.map_err(|_| "the password in the keyring is not text".into())
    }

    fn save(&self, login: &Login, password: &str) -> Result<(), String> {
        let label = format!(
            "Pr00fview SQL: {}@{}:{}/{}",
            login.user, login.host, login.port, login.database
        );
        wait(async {
            let keyring = keyring().await?;
            let attributes = attributes(login);
            keyring
                .create_item(&label, &attributes, password, true, None)
                .await?;
            Ok(())
        })
    }

    fn forget(&self, login: &Login) -> Result<(), String> {
        wait(async {
            for item in keyring().await?.search_items(&attributes(login)).await? {
                item.delete(None).await?;
            }
            Ok(())
        })
    }
}
