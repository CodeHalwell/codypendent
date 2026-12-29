use super::{version, Scratch};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub(super) base: String,
    pub(super) skip: BTreeMap<usize, BTreeSet<usize>>,
}

#[derive(Serialize)]
pub(super) struct File {
    path: String,
    hunks: Vec<String>,
}

pub(super) fn chunks<'a>(patch: &'a str, marker: &str) -> Vec<&'a str> {
    let mut rest = patch;
    let mut items = Vec::new();
    while let Some((left, _)) = rest.split_once(marker) {
        items.push(&rest[..left.len() + 1]);
        rest = &rest[left.len() + 1..];
    }
    items.push(rest);
    items
}

fn separable(header: &str) -> bool {
    header
        .lines()
        .any(|line| line.starts_with("--- a/") || line.starts_with("--- \"a/"))
        && !header
            .lines()
            .any(|line| line.ends_with("/dev/null") || line.starts_with("old mode "))
}

fn describe(path: String, section: &str) -> File {
    let parts = chunks(section, "\n@@ ");
    let hunks = if parts.len() > 2 && separable(parts[0]) {
        parts[1..]
            .iter()
            .map(|s| s.lines().next().unwrap_or("").chars().take(100).collect())
            .collect()
    } else {
        vec![]
    };
    File { path, hunks }
}

fn keep(section: &str, file: &File, excluded: &BTreeSet<usize>) -> Result<String> {
    if excluded.is_empty() {
        return Ok(String::new());
    }
    let n = file.hunks.len();
    ensure!(
        excluded.len() < n && excluded.iter().all(|&h| h < n),
        "Invalid hunk selection."
    );
    let parts = chunks(section, "\n@@ ");
    let mut patch: String = parts[0]
        .split_inclusive('\n')
        .filter(|s| !s.starts_with("index "))
        .collect();
    for (index, hunk) in parts[1..].iter().enumerate() {
        if !excluded.contains(&index) {
            patch.push_str(hunk);
        }
    }
    Ok(patch)
}

pub(super) async fn filter(
    scratch: &Scratch,
    root: &Path,
    patch: String,
    selection: Option<Selection>,
) -> Result<(String, Vec<File>, String)> {
    let base = version(root, &scratch.head, &patch);
    let sections = chunks(&patch, "\ndiff --git ");
    let names = scratch.paths().await?;
    ensure!(
        names.len() == sections.len() && names.len() <= 128,
        "Review at most 128 text files at a time."
    );
    let files: Vec<_> = names
        .into_iter()
        .zip(&sections)
        .map(|(p, s)| describe(p, s))
        .collect();
    let Some(selection) = selection else {
        return Ok((patch, files, base));
    };
    ensure!(
        selection.base == base,
        "The original patch changed. Refresh the preview."
    );
    let mut result = sections.into_iter().map(String::from).collect::<Vec<_>>();
    for (index, excluded) in selection.skip {
        let section = result.get_mut(index).context("Invalid file selection.")?;
        *section = keep(section, &files[index], &excluded)?;
    }
    let selected = result.concat();
    ensure!(!selected.is_empty(), "Select at least one change.");
    Ok((scratch.restrict(selected).await?, files, base))
}
