use anyhow::{ensure, Result};
use codypendent_cli::repo_anchor::anchor_repository_path;
use codypendent_daemon::policy::PathScope;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(clap::Args)]
pub struct Find {
    /// Search for a behaviour, symbol, path#symbol or 'caller -> callee'.
    query: String,
    /// Checkout to scan, defaults to the current checkout.
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Restrict the scan to a checkout-relative path.
    #[arg(long)]
    path: Option<String>,
    /// Number of matching definitions to show.
    #[arg(long, default_value_t = 8)]
    limit: usize,
    /// Resume at a previously reported offset.
    #[arg(long, default_value_t = 0)]
    offset: usize,
    /// Print the full graph.project response.
    #[arg(long)]
    json: bool,
}

impl Find {
    pub async fn run(self) -> Result<()> {
        let dir = match self.repo {
            Some(dir) => dir,
            None => std::env::current_dir()?,
        };
        ensure!(dir.is_dir(), "Choose an existing repository folder");
        let root = anchor_repository_path(&dir).canonicalize()?;
        let scope = PathScope::new(vec![root.clone()], vec![]);
        let args = json!({"view":"discover","query":self.query,"path":self.path,
            "limit":self.limit,"offset":self.offset});
        let answer = codypendent_runtime::tools::read_project_graph(&root, &scope, args).await?;
        if self.json {
            println!("{answer}");
        } else {
            print_matches(&serde_json::from_str(&answer)?);
        }
        Ok(())
    }
}

fn clean(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn location(site: &Value) -> String {
    format!(
        "{}  {}:{}",
        clean(&site["name"]),
        clean(&site["path"]),
        site["line"]
    )
}

fn print_matches(answer: &Value) {
    let scan = &answer["scan"];
    let noun = if answer["total"] == 1 {
        "match"
    } else {
        "matches"
    };
    println!(
        "{} {noun} · {} · {} files · {} symbols",
        answer["total"],
        clean(&answer["ranking"]),
        scan["files"],
        scan["symbols"]
    );
    println!(
        "{} file previews · {} skipped · {} syntax errors · limited {}",
        scan["file_only"], scan["skipped"], scan["syntax_errors"], scan["limited"]
    );
    if let Some(note) = answer["note"].as_str() {
        println!("{}", clean(&Value::from(note)));
    }
    for hit in answer["entries"].as_array().into_iter().flatten() {
        println!("\n{}", location(&hit["site"]));
        for link in hit["links"].as_array().into_iter().flatten() {
            let via = link["via"]
                .as_str()
                .map(|_| format!(" via {}", clean(&link["via"])))
                .unwrap_or_default();
            println!(
                "  {}{}  {}  ({})",
                clean(&link["relation"]),
                via,
                location(&link["site"]),
                clean(&link["evidence"])
            );
        }
    }
    if let Some(offset) = answer["next_offset"].as_u64() {
        println!("\nContinue with --offset {offset}");
    }
}
