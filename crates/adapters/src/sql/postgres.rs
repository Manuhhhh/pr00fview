//! PostgreSQL. Everything goes through the simple protocol, which answers any type as the
//! text `psql` would show.
use std::{pin::pin, sync::Arc, time::Duration};

use smol::stream::StreamExt;
use tokio::runtime::{Builder, Runtime};
use tokio_postgres::{Client, Config, Error, SimpleQueryMessage, config::SslMode};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::database::{Answer, Cancel, Column, Database, Kind, Object, cut};

const CONNECT: Duration = Duration::from_secs(10);

pub(super) struct Postgres {
    client: Client,
    tls: MakeRustlsConnect,
    runtime: Runtime,
}

/// The message of the server with its detail and hint, or why there is none.
fn said(error: &Error) -> String {
    if let Some(db) = error.as_db_error() {
        let mut text = format!("{}: {}", db.severity(), db.message());
        for more in [db.detail(), db.hint()].into_iter().flatten() {
            text.push('\n');
            text.push_str(more);
        }
        return format!("{text} ({})", db.code().code());
    }
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(error);
    while let Some(inner) = cause {
        let inner_text = inner.to_string();
        if !text.contains(&inner_text) {
            text = format!("{text}: {inner_text}");
        }
        cause = inner.source();
    }
    text
}

/// Certificates are always checked against those of the system.
fn tls() -> Result<MakeRustlsConnect, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

pub(super) struct Server<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: &'a str,
    pub database: &'a str,
    pub ssl: &'a str,
}

impl Postgres {
    pub(super) fn connect(server: &Server) -> Result<Self, String> {
        let mut config = Config::new();
        config
            .host(server.host)
            .port(server.port)
            .connect_timeout(CONNECT)
            .application_name("pr00fview")
            .ssl_mode(match server.ssl {
                "off" => SslMode::Disable,
                "require" => SslMode::Require,
                _ => SslMode::Prefer,
            });
        if !server.user.is_empty() {
            config.user(server.user);
        }
        if !server.password.is_empty() {
            config.password(server.password);
        }
        if !server.database.is_empty() {
            config.dbname(server.database);
        }
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let tls = tls()?;
        let connecting = async {
            // The time limit of the driver leaves out the handshake.
            tokio::time::timeout(CONNECT, config.connect(tls.clone())).await
        };
        let (client, connection) = runtime
            .block_on(connecting)
            .map_err(|_| "the server did not answer in time".to_owned())?
            .map_err(|e| said(&e))?;
        // It ends with the client; its errors reach whoever is asking.
        runtime.spawn(async move { connection.await.ok() });
        Ok(Self {
            client,
            tls,
            runtime,
        })
    }

    async fn statements(
        client: &Client,
        sql: &str,
        limit: usize,
        out: &mut Vec<Answer>,
    ) -> Result<(), Error> {
        let mut stream = pin!(client.simple_query_raw(sql).await?);
        let mut answer = Answer::default();
        while let Some(message) = stream.next().await {
            match message? {
                SimpleQueryMessage::RowDescription(columns) => {
                    answer.columns = Some(columns.iter().map(|c| c.name().to_owned()).collect());
                }
                // All are read, even those not kept: stopping halfway would undo a statement
                // that writes.
                SimpleQueryMessage::Row(row) => answer.add(limit, || {
                    (0..row.len()).map(|at| row.get(at).map(cut)).collect()
                }),
                SimpleQueryMessage::CommandComplete(count) => {
                    answer.count = count;
                    out.push(std::mem::take(&mut answer));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The text of a cell that a catalog query never leaves empty.
fn at(row: &mut [Option<String>], column: usize) -> String {
    row[column].take().unwrap_or_default()
}

impl Database for Postgres {
    fn objects(&mut self) -> Result<Vec<Object>, String> {
        let sql = "SELECT n.nspname, c.relname, c.relkind FROM pg_catalog.pg_class c \
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                   WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND n.nspname !~ '^pg_' \
                   AND n.nspname <> 'information_schema' \
                   ORDER BY n.nspname <> 'public', n.nspname, c.relkind IN ('v', 'm'), c.relname";
        let rows = self.rows(sql, 10_000)?.rows;
        let object = |mut row: Vec<Option<String>>| Object {
            schema: at(&mut row, 0),
            name: at(&mut row, 1),
            kind: match row[2].as_deref() {
                Some("v") => Kind::View,
                Some("m") => Kind::MaterializedView,
                _ => Kind::Table,
            },
        };
        Ok(rows.into_iter().map(object).collect())
    }

    fn columns(&mut self, object: &Object) -> Result<Vec<Column>, String> {
        let table = self.literal(&object.sql());
        let sql = format!(
            "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull, \
             CASE WHEN a.attidentity <> '' THEN 'identity' \
             ELSE pg_catalog.pg_get_expr(d.adbin, d.adrelid) END, \
             EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = a.attrelid \
             AND i.indisprimary AND a.attnum = ANY (i.indkey)) \
             FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_attrdef d \
             ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
             WHERE a.attrelid = {table}::pg_catalog.regclass AND a.attnum > 0 \
             AND NOT a.attisdropped ORDER BY a.attnum"
        );
        let column = |mut row: Vec<Option<String>>| Column {
            nullable: row[2].as_deref() != Some("t"),
            key: row[4].as_deref() == Some("t"),
            name: at(&mut row, 0),
            kind: at(&mut row, 1),
            default: row[3].take(),
        };
        let rows = self.rows(&sql, 2_000)?.rows;
        Ok(rows.into_iter().map(column).collect())
    }

    fn details(&mut self, object: &Object) -> Result<Vec<(String, String)>, String> {
        let table = self.literal(&object.sql());
        let sql = format!(
            "SELECT conname, pg_catalog.pg_get_constraintdef(oid) FROM pg_catalog.pg_constraint \
             WHERE conrelid = {table}::pg_catalog.regclass AND contype <> 'n' UNION ALL \
             SELECT c.relname, pg_catalog.pg_get_indexdef(i.indexrelid) \
             FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid \
             WHERE i.indrelid = {table}::pg_catalog.regclass UNION ALL \
             SELECT c.relname, pg_catalog.pg_get_viewdef(c.oid) FROM pg_catalog.pg_class c \
             WHERE c.oid = {table}::pg_catalog.regclass AND c.relkind IN ('v', 'm')"
        );
        let rows = self.rows(&sql, 1_000)?.rows;
        Ok(rows
            .into_iter()
            .map(|mut r| (at(&mut r, 0), at(&mut r, 1)))
            .collect())
    }

    fn run(&mut self, sql: &str, limit: usize) -> (Vec<Answer>, Option<String>) {
        let mut answers = Vec::new();
        let running = Self::statements(&self.client, sql, limit, &mut answers);
        let done = self.runtime.block_on(running);
        (answers, done.err().map(|e| said(&e)))
    }

    fn databases(&mut self) -> Vec<String> {
        let sql = "SELECT datname FROM pg_catalog.pg_database WHERE NOT datistemplate \
                   AND datallowconn ORDER BY datname";
        let rows = self.rows(sql, 1_000).map(|a| a.rows).unwrap_or_default();
        rows.into_iter()
            .filter_map(|mut row| row[0].take())
            .collect()
    }

    fn cancel(&self) -> Cancel {
        let (token, tls) = (self.client.cancel_token(), self.tls.clone());
        Arc::new(move || {
            let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
                return;
            };
            let asking = token.cancel_query(tls.clone());
            runtime.block_on(async { tokio::time::timeout(CONNECT, asking).await.ok() });
        })
    }

    fn literal(&self, text: &str) -> String {
        let quoted = text.replace('\'', "''");
        match quoted.contains('\\') {
            // Read the same whatever `standard_conforming_strings` says.
            true => format!(" E'{}'", quoted.replace('\\', "\\\\")),
            false => format!("'{quoted}'"),
        }
    }
}
