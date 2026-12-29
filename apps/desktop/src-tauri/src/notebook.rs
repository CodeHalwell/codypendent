//! Launch a fresh Python kernel for a reviewed notebook draft in a temporary working directory.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Line(String),
    Lines(Vec<String>),
}

#[derive(Deserialize)]
struct Cell {
    cell_type: String,
    source: Source,
}

#[derive(Deserialize)]
struct Notebook {
    nbformat: u32,
    metadata: Value,
    cells: Vec<Cell>,
}

fn prepare(document: &str, end: usize) -> Result<Vec<u8>> {
    ensure!(
        document.len() <= 512 * 1024,
        "Notebook exceeds the 512 KiB editor limit"
    );
    let book: Notebook = serde_json::from_str(document).context("Invalid notebook")?;
    ensure!(
        book.nbformat == 4 && end < book.cells.len(),
        "Invalid notebook selection"
    );
    let mut cells = vec![];
    for lang in [
        &book.metadata["language_info"]["name"],
        &book.metadata["kernelspec"]["language"],
    ] {
        ensure!(
            lang.is_null()
                || lang
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("python")),
            "Only Python notebooks can run locally"
        );
    }
    for (index, cell) in book.cells.into_iter().enumerate().take(end + 1) {
        if cell.cell_type != "code" {
            continue;
        }
        let source = match cell.source {
            Source::Line(s) => s,
            Source::Lines(s) => s.concat(),
        };
        if !source.trim().is_empty() {
            cells.push(json!({"index":index, "source":source}));
        }
    }
    ensure!(
        !cells.is_empty() && cells.len() <= 100,
        "Choose between 1 and 100 nonempty code cells"
    );
    Ok(serde_json::to_vec(&cells)?)
}

fn command(root: &Path, path: &str, dir: &Path) -> Result<tokio::process::Command> {
    ensure!(
        path.to_ascii_lowercase().ends_with(".ipynb"),
        "Choose an IPython notebook"
    );
    crate::workspace_files::regular_file(root, path)?;
    let mut cli = crate::language_servers::project_runtime(root, "python3")?;
    cli.current_dir(dir)
        .args(["-I", "-B", "-u", "-c", include_str!("notebook/execute.py")])
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("TMPDIR", dir)
        .env("TMP", dir)
        .env("TEMP", dir)
        .env("IPYTHONDIR", dir)
        .env("JUPYTER_CONFIG_DIR", dir)
        .env("JUPYTER_RUNTIME_DIR", dir)
        .env("MPLCONFIGDIR", dir)
        .env("JUPYTER_PLATFORM_DIRS", "1")
        .env_remove("APPDATA")
        .env_remove("LOCALAPPDATA")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(cli.into())
}

async fn launch(mut cli: tokio::process::Command, input: Vec<u8>) -> Result<Value> {
    let mut process = cli.kill_on_drop(true).spawn()?;
    let mut stdin = process
        .stdin
        .take()
        .context("Missing notebook input stream")?;
    stdin.write_all(&input).await?;
    drop(stdin);
    let mut output = Vec::new();
    process
        .stdout
        .take()
        .context("Missing notebook output stream")?
        .take(512 * 1024 + 1)
        .read_to_end(&mut output)
        .await?;
    ensure!(
        output.len() <= 512 * 1024,
        "Notebook returned too much output"
    );
    ensure!(
        process.wait().await?.success(),
        "The Python notebook runner stopped unexpectedly"
    );
    let result: Value = serde_json::from_slice(&output).context("Invalid kernel response")?;
    if let Some(message) = result["error"].as_str() {
        anyhow::bail!("{message}");
    }
    ensure!(result["cells"].is_array(), "Missing notebook results");
    Ok(result)
}

#[tauri::command]
pub(crate) async fn run_notebook<R: tauri::Runtime>(
    webview: tauri::Webview<R>,
    page_key: String,
    repository: String,
    path: String,
    document: String,
    end: usize,
) -> Result<Value, String> {
    crate::terminal::authorize(&webview, &page_key)?;
    let cells = prepare(&document, end).map_err(|error| error.to_string())?;
    let (dir, cli) = crate::workspace_files::in_repository(repository, move |root| {
        let dir = tempfile::tempdir()?;
        let cli = command(root, &path, dir.path())?;
        Ok((dir, cli))
    })
    .await?;
    crate::terminal::authorize(&webview, &page_key)?;
    let outcome = tokio::time::timeout(Duration::from_secs(60), launch(cli, cells)).await;
    drop(dir);
    crate::terminal::authorize(&webview, &page_key)?;
    outcome
        .map_err(|_| "Notebook stopped after 60 seconds")?
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_python_code_reaches_the_kernel() {
        let doc = json!({"nbformat":4,"metadata":{"kernelspec":{"language":"python","argv":["ignored"]}},
            "cells":[{"cell_type":"markdown","source":"skip"},
                     {"cell_type":"code","source":["a = 1\n","a"],"outputs":[{"text":"ignore"}]},
                     {"cell_type":"code","source":"other()"}]});
        let input = prepare(&doc.to_string(), 1).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&input).unwrap(),
            json!([{"index":1,"source":"a = 1\na"}])
        );
        assert!(prepare(&doc.to_string(), 0).is_err());
        assert!(prepare(&doc.to_string(), 3).is_err());
        assert!(prepare(&doc.to_string().replace("python", "julia"), 1).is_err());
        assert!(prepare(&" ".repeat(512 * 1024 + 1), 0).is_err());
    }
}
