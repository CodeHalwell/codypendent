use anyhow::{ensure, Context, Result};
use libsqlite3_sys as sqlite;
use serde::Serialize;
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteRow},
    AssertSqlSafe, Column, ConnectOptions, Either, Row, SqliteConnection, TypeInfo, ValueRef,
};
use std::{
    ffi::{c_char, c_int, c_void, CStr},
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const FILE_LIMIT: u64 = 64 * 1024 * 1024;
const RESULT_LIMIT: usize = 1024 * 1024;

fn verify_checkpoint(root: &Path, path: &str) -> Result<()> {
    for suffix in ["-wal", "-journal"] {
        match root.join(format!("{path}{suffix}")).symlink_metadata() {
            Ok(meta) => ensure!(
                meta.is_file() && meta.len() == 0,
                "Database has an active journal. Close its writer and checkpoint it first."
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn snapshot(root: &Path, path: &str) -> Result<NamedTempFile> {
    let mut file = crate::workspace_files::regular_file(root, path)?;
    let before = file.metadata()?;
    ensure!(
        before.len() <= FILE_LIMIT,
        "Choose a SQLite database up to 64 MiB"
    );
    verify_checkpoint(root, path)?;
    let mut header = [0; 16];
    file.read_exact(&mut header)
        .context("Missing SQLite header")?;
    ensure!(
        &header == b"SQLite format 3\0",
        "This is not a SQLite database"
    );
    let mut copy = NamedTempFile::new()?;
    copy.write_all(&header)?;
    let copied = std::io::copy(&mut (&mut file).take(FILE_LIMIT), &mut copy)?;
    verify_checkpoint(root, path)?;
    ensure!(
        copied + 16 == before.len() && file.metadata()?.modified()? == before.modified()?,
        "Database changed while reading. Try again."
    );
    Ok(copy)
}

unsafe extern "C" fn authorize(
    scratch: *mut c_void,
    op: c_int,
    _: *const c_char,
    function: *const c_char,
    _: *const c_char,
    _: *const c_char,
) -> c_int {
    use sqlite::*;
    let allowed = match op {
        SQLITE_READ | SQLITE_SELECT | SQLITE_RECURSIVE => true,
        SQLITE_FUNCTION if !function.is_null() => {
            // SQLite owns the nul-terminated name for the duration of the callback.
            !unsafe { CStr::from_ptr(function) }
                .to_bytes()
                .eq_ignore_ascii_case(b"load_extension")
        }
        SQLITE_CREATE_TABLE | SQLITE_CREATE_INDEX | SQLITE_INSERT | SQLITE_UPDATE
        | SQLITE_DELETE | SQLITE_DROP_TABLE | SQLITE_DROP_INDEX => !scratch.is_null(),
        _ => false,
    };
    if allowed {
        SQLITE_OK
    } else {
        SQLITE_DENY
    }
}

async fn connect(copy: Option<&NamedTempFile>) -> Result<SqliteConnection> {
    let opts = SqliteConnectOptions::new()
        .row_buffer_size(2)
        .disable_statement_logging()
        .pragma("trusted_schema", "OFF")
        .pragma("temp_store", "MEMORY");
    let opts = match copy {
        Some(file) => opts
            .filename(file.path())
            .read_only(true)
            .immutable(true)
            .pragma("query_only", "ON"),
        None => opts
            .filename(":memory:")
            .in_memory(true)
            .pragma("max_page_count", "4096"),
    };
    let mut conn = opts.connect().await?;
    let mut lock = conn.lock_handle().await?;
    let start = Instant::now();
    lock.set_progress_handler(1000, move || start.elapsed() < Duration::from_secs(3));
    let db = lock.as_raw_handle().as_ptr();
    let scratch = if copy.is_none() {
        std::ptr::dangling_mut()
    } else {
        std::ptr::null_mut()
    };
    // This connection is locked and the static callback uses its context as a flag only.
    unsafe {
        sqlite::sqlite3_limit(db, sqlite::SQLITE_LIMIT_ATTACHED, 0);
        sqlite::sqlite3_limit(db, sqlite::SQLITE_LIMIT_LENGTH, RESULT_LIMIT as i32);
        sqlite::sqlite3_limit(db, sqlite::SQLITE_LIMIT_COLUMN, 256);
        sqlite::sqlite3_limit(db, sqlite::SQLITE_LIMIT_VDBE_OP, 100_000);
        ensure!(
            sqlite::sqlite3_set_authorizer(db, Some(authorize), scratch) == sqlite::SQLITE_OK,
            "Cannot isolate this database"
        );
    }
    drop(lock);
    Ok(conn)
}

#[derive(Default, Serialize)]
pub(crate) struct Results {
    sets: Vec<Grid>,
    truncated: bool,
    millis: u128,
}

#[derive(Default, Serialize)]
struct Grid {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

fn cell(row: &SqliteRow, n: usize) -> Result<Option<String>> {
    let value = row.try_get_raw(n)?;
    if value.is_null() {
        return Ok(None);
    }
    let text = match value.type_info().name() {
        "INTEGER" => row.try_get::<i64, _>(n)?.to_string(),
        "REAL" => row.try_get::<f64, _>(n)?.to_string(),
        "BLOB" => format!("BLOB · {} bytes", row.try_get::<&[u8], _>(n)?.len()),
        _ => row.try_get::<String, _>(n)?,
    };
    Ok(Some(text))
}

#[derive(Default)]
struct Budget {
    rows: usize,
    bytes: usize,
}

impl Budget {
    fn add(&mut self, grid: &mut Grid, row: SqliteRow) -> Result<bool> {
        if self.rows >= 200 {
            return Ok(false);
        }
        if grid.columns.is_empty() {
            grid.columns = row.columns().iter().map(|c| c.name().to_owned()).collect();
            self.bytes += grid.columns.iter().map(String::len).sum::<usize>();
        }
        let mut cells = Vec::new();
        for n in 0..row.len() {
            let value = cell(&row, n)?;
            self.bytes += 4 + value.as_ref().map_or(0, String::len);
            if self.bytes > RESULT_LIMIT {
                return Ok(false);
            }
            cells.push(value);
        }
        grid.rows.push(cells);
        self.rows += 1;
        Ok(true)
    }
}

async fn execute(copy: Option<NamedTempFile>, query: String) -> Result<Results> {
    ensure!(
        !query.trim().is_empty() && !query.contains('\0') && query.len() <= 32768,
        "Enter SQL up to 32 KiB"
    );
    let start = Instant::now();
    let mut conn = connect(copy.as_ref()).await?;
    let mut results = Results::default();
    let mut budget = Budget::default();
    let mut grid = Grid::default();
    let mut stream = sqlx::raw_sql(AssertSqlSafe(query)).fetch_many(&mut conn);
    while let Some(row) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match row? {
            Either::Right(row) => {
                if !budget.add(&mut grid, row)? {
                    results.truncated = true;
                    break;
                }
            }
            Either::Left(_) if !grid.rows.is_empty() => {
                results.sets.push(std::mem::take(&mut grid))
            }
            Either::Left(_) => (),
        }
    }
    if !grid.rows.is_empty() {
        results.sets.push(grid);
    }
    results.millis = start.elapsed().as_millis();
    Ok(results)
}

#[tauri::command]
pub(crate) async fn database_query<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: Option<String>,
    path: Option<String>,
    query: String,
) -> Result<Results, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let copy = if let Some(path) = path {
        let root = repository.ok_or("Choose a repository first")?;
        Some(crate::workspace_files::in_repository(root, move |root| snapshot(root, &path)).await?)
    } else {
        None
    };
    let result = execute(copy, query).await.map_err(|err| err.to_string())?;
    crate::terminal::authorize(&webview, &page_key)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scratch_scripts_are_isolated_and_bounded() {
        let query = "CREATE TABLE t(i); INSERT INTO t VALUES (42); SELECT i, NULL, x'0001' FROM t; SELECT 2";
        let result = execute(None, query.into()).await.unwrap();
        assert_eq!(result.sets.len(), 2);
        assert_eq!(
            result.sets[0].rows[0],
            [Some("42".into()), None, Some("BLOB · 2 bytes".into())]
        );
        for blocked in [
            "SELECT * FROM t",
            "ATTACH ':memory:' AS extra",
            "PRAGMA writable_schema = ON",
            "SELECT load_extension('x')",
        ] {
            assert!(execute(None, blocked.into()).await.is_err());
        }
        let result = execute(
            None,
            "WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM c) SELECT i FROM c".into(),
        )
        .await
        .unwrap();
        assert!(result.truncated);
        assert_eq!(result.sets[0].rows.len(), 200);
    }

    #[tokio::test]
    async fn files_are_confined_and_read_only() {
        use sqlx::Connection;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.db");
        let mut db = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE list(id);INSERT INTO list VALUES(12)")
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
        let read = || snapshot(dir.path(), "sample.db").unwrap();
        let rows = execute(Some(read()), "SELECT * FROM list".into())
            .await
            .unwrap();
        assert_eq!(rows.sets[0].rows[0][0].as_deref(), Some("12"));
        assert!(
            execute(Some(read()), "SELECT * FROM list; DELETE FROM list".into())
                .await
                .is_err()
        );
        assert!(snapshot(dir.path(), "../sample.db").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, dir.path().join("alias.db")).unwrap();
            assert!(snapshot(dir.path(), "alias.db").is_err());
        }
        std::fs::write(dir.path().join("sample.db-wal"), b"pending").unwrap();
        assert!(snapshot(dir.path(), "sample.db").is_err());
    }
}
