//! The connections the user asked to remember. A password is never among them:
//! only whether the keyring has one.
use std::{fs, io, path::Path};

use serde_json::{Value, json};

use super::Login;
use crate::preferences;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Connection {
    /// The file of a SQLite database; empty for a server.
    pub file: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub database: String,
    pub ssl: String,
}

impl Connection {
    /// A server of this machine, as it is usually installed.
    pub(super) fn local() -> Self {
        Self {
            host: "localhost".into(),
            port: "5432".into(),
            user: "postgres".into(),
            database: "postgres".into(),
            ssl: "prefer".into(),
            ..Self::default()
        }
    }

    pub(super) fn sqlite(&self) -> bool {
        !self.file.is_empty()
    }

    pub(super) fn name(&self) -> String {
        match self.sqlite() {
            true => {
                let name = Path::new(&self.file).file_name();
                name.map_or(self.file.clone(), |n| n.to_string_lossy().into_owned())
            }
            false => format!("{} @ {}", self.database, self.host),
        }
    }

    /// Where it is, and what of it is used.
    pub(super) fn place(&self) -> (String, String) {
        if self.sqlite() {
            return (self.name(), "SQLite".into());
        }
        let place = match self.port.as_str() {
            "" | "5432" => self.host.clone(),
            port => format!("{}:{port}", self.host),
        };
        (place, self.database.clone())
    }

    /// What its password is for.
    pub(super) fn login(&self) -> Login {
        Login {
            host: self.host.clone(),
            port: match self.port.as_str() {
                "" => "5432".into(),
                port => port.into(),
            },
            user: self.user.clone(),
            database: self.database.clone(),
        }
    }

    fn json(&self, kept: bool) -> Value {
        json!({
            "file": self.file, "host": self.host, "port": self.port, "user": self.user,
            "database": self.database, "ssl": self.ssl, "keyring": kept,
        })
    }

    fn of(value: &Value) -> Self {
        let text = |field: &str| value[field].as_str().unwrap_or_default().to_owned();
        Self {
            file: text("file"),
            host: text("host"),
            port: text("port"),
            user: text("user"),
            database: text("database"),
            ssl: text("ssl"),
        }
    }
}

pub(super) fn load(path: &Path) -> io::Result<Vec<(Connection, bool)>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    let list = value["connections"].as_array();
    let list = list.ok_or_else(|| io::Error::other("no list of connections"))?;
    let entry = |v: &Value| (Connection::of(v), v["keyring"] == true);
    Ok(list.iter().map(entry).collect())
}

pub(super) fn save(path: &Path, all: &[(Connection, bool)]) -> io::Result<()> {
    let list: Vec<Value> = all.iter().map(|(c, kept)| c.json(*kept)).collect();
    let text = serde_json::to_vec_pretty(&json!({ "version": 1, "connections": list }))?;
    preferences::write_private(path, &text)
}
