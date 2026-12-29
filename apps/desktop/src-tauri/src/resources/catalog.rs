use super::{args, name};
use anyhow::{bail, ensure, Result};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Backend {
    Postgres,
    MySql,
    SqlServer,
    Redis,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Report {
    Databases,
    Tables,
    Columns,
    Indexes,
    Keyspace,
    Memory,
    Stats,
}

const TABLES: &str = "SELECT table_schema, table_name, table_type FROM information_schema.tables";
const COLUMNS: &str = "SELECT table_schema, table_name, column_name, data_type, is_nullable FROM information_schema.columns";

impl Report {
    fn postgres(&self) -> Result<String> {
        let filter = "WHERE table_schema NOT IN ('pg_catalog', 'information_schema')";
        Ok(match self {
            Self::Databases => "SELECT datname FROM pg_database WHERE datallowconn ORDER BY datname".into(),
            Self::Tables => format!("{TABLES} {filter} ORDER BY 1, 2"),
            Self::Columns => format!("{COLUMNS} {filter} ORDER BY 1, 2, ordinal_position"),
            Self::Indexes => "SELECT schemaname, tablename, indexname FROM pg_indexes WHERE schemaname NOT IN ('pg_catalog', 'information_schema') ORDER BY 1, 2, 3".into(),
            _ => bail!("Invalid PostgreSQL report"),
        })
    }

    fn mysql(&self) -> Result<String> {
        Ok(match self {
            Self::Databases => "SHOW DATABASES".into(),
            Self::Tables => format!("{TABLES} WHERE table_schema=DATABASE() ORDER BY 1, 2"),
            Self::Columns => format!("{COLUMNS} WHERE table_schema=DATABASE() ORDER BY 1, 2, ordinal_position"),
            Self::Indexes => "SELECT table_name, index_name, column_name FROM information_schema.statistics WHERE table_schema=DATABASE() ORDER BY 1, 2, seq_in_index".into(),
            _ => bail!("Invalid MySQL report"),
        })
    }

    fn sqlserver(&self) -> Result<String> {
        Ok(match self {
            Self::Databases => "SELECT name FROM sys.databases ORDER BY name".into(),
            Self::Tables => format!("{TABLES} ORDER BY 1, 2"),
            Self::Columns => format!("{COLUMNS} ORDER BY 1, 2, ordinal_position"),
            Self::Indexes => "SELECT OBJECT_SCHEMA_NAME(object_id) AS schema_name, OBJECT_NAME(object_id) AS table_name, name AS index_name FROM sys.indexes WHERE name IS NOT NULL ORDER BY 1, 2, 3".into(),
            _ => bail!("Invalid SQL Server report"),
        })
    }

    fn redis(&self) -> Result<&str> {
        Ok(match self {
            Self::Keyspace => "keyspace",
            Self::Memory => "memory",
            Self::Stats => "stats",
            _ => bail!("Invalid Redis report"),
        })
    }
}

impl Backend {
    pub(super) fn arguments(
        &self,
        report: &Report,
        port: u16,
        database: &str,
    ) -> Result<Vec<String>> {
        ensure!(port > 0, "Choose a port between 1 and 65535");
        let port = port.to_string();
        let host = "127.0.0.1";
        Ok(match self {
            Self::Postgres => args(&[
                "psql",
                "-X",
                "-w",
                "-h",
                host,
                "-p",
                &port,
                "-d",
                name(database, false)?,
                "-P",
                "pager=off",
                "-v",
                "ON_ERROR_STOP=1",
                "-c",
                &report.postgres()?,
            ]),
            Self::MySql => args(&[
                "mysql",
                "--no-defaults",
                "--batch",
                "--protocol=TCP",
                "--host",
                host,
                "--port",
                &port,
                "--database",
                name(database, false)?,
                "--execute",
                &report.mysql()?,
            ]),
            Self::SqlServer => args(&[
                "sqlcmd",
                "-X",
                "-b",
                "-E",
                "-S",
                &format!("tcp:{host},{port}"),
                "-d",
                name(database, false)?,
                "-W",
                "-Q",
                &report.sqlserver()?,
            ]),
            Self::Redis => args(&[
                "redis-cli",
                "--raw",
                "-e",
                "-h",
                host,
                "-p",
                &port,
                "INFO",
                report.redis()?,
            ]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_inspection_has_fixed_loopback_hosts_and_queries() {
        for backend in [Backend::Postgres, Backend::MySql, Backend::SqlServer] {
            for bad in [
                "postgres://remote/db",
                "test;drop",
                "--host",
                "service=remote",
            ] {
                assert!(backend.arguments(&Report::Columns, 5432, bad).is_err());
            }
            let command = backend
                .arguments(&Report::Tables, 5432, "fixture")
                .unwrap()
                .join(" ");
            assert!(command.contains("127.0.0.1"));
            assert!(command.contains("information_schema.tables"));
            assert!(backend
                .arguments(&Report::Keyspace, 5432, "fixture")
                .is_err());
        }
        assert!(Backend::Redis.arguments(&Report::Tables, 6379, "").is_err());
        assert!(Backend::Redis.arguments(&Report::Keyspace, 0, "").is_err());
        let redis = Backend::Redis.arguments(&Report::Memory, 6379, "").unwrap();
        assert!(redis.join(" ").ends_with("INFO memory"));
    }
}
