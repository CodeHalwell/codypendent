use super::Profile;
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::{collections::HashSet, fs, io::Read, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    servers: Vec<Profile>,
}

pub(super) fn score(name: &str, pattern: &str) -> Option<(bool, usize, bool)> {
    if name.is_empty() {
        return None;
    }
    let exact = !pattern.starts_with('.') && !pattern.ends_with(".*");
    let lower = name.to_ascii_lowercase();
    let key = pattern.to_ascii_lowercase();
    let matches = if let Some(prefix) = key.strip_suffix('*') {
        lower.starts_with(prefix)
    } else if exact {
        lower == key
    } else {
        lower.ends_with(&key)
    };
    matches.then(|| (exact, pattern.len(), name.ends_with(pattern)))
}

fn validate(profile: &Profile) -> Result<()> {
    let simple = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
    };
    ensure!(
        simple(&profile.id) && !profile.name.trim().is_empty() && profile.name.len() <= 96,
        "Invalid server id or name"
    );
    ensure!(
        Path::new(&profile.command).is_absolute(),
        "Custom servers require an absolute executable path"
    );
    ensure!(
        profile.args.len() <= 64
            && profile
                .args
                .iter()
                .all(|v| v.len() <= 2048 && !v.contains('\0')),
        "Invalid server arguments"
    );
    ensure!(
        !profile.languages.is_empty() && profile.languages.len() <= 64,
        "Define the server languages"
    );
    for (language, patterns) in &profile.languages {
        ensure!(
            simple(language) && !patterns.is_empty(),
            "Invalid language or missing filename patterns"
        );
        ensure!(
            patterns.iter().all(|p| simple(p.trim_end_matches(".*"))),
            "Use filename, prefix.* or extension patterns"
        );
    }
    Ok(())
}

fn custom(root: &Path, config: &Path) -> Result<Vec<Profile>> {
    if !config.try_exists()? {
        return Ok(vec![]);
    }
    const LIMIT: u64 = 128 * 1024;
    let path = config.canonicalize()?;
    ensure!(
        config.is_absolute() && !config.starts_with(root) && !path.starts_with(root),
        "Language server configuration cannot come from this workspace"
    );
    let metadata = path.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= LIMIT,
        "Expected a settings file up to 128 KiB"
    );
    let data: Settings =
        serde_json::from_reader(fs::File::open(path)?.take(LIMIT + 1)).map_err(|e| {
            anyhow::anyhow!(
                "Invalid language-servers.json at line {}, column {}",
                e.line(),
                e.column()
            )
        })?;
    ensure!(data.servers.len() <= 64, "Use up to 64 custom servers");
    let mut ids = HashSet::new();
    for profile in &data.servers {
        validate(profile)?;
        ensure!(ids.insert(&profile.id), "Duplicate server id");
    }
    Ok(data.servers)
}

pub(super) fn load(root: &Path, config: &Path) -> Result<(Vec<Profile>, Option<String>)> {
    let defaults: Vec<Profile> = serde_json::from_slice(include_bytes!("defaults.json"))?;
    let (mut profiles, warning) = match custom(root, config) {
        Ok(profiles) => (profiles, None),
        Err(err) => (
            Vec::new(),
            Some(format!("Ignored language-servers.json. {err}")),
        ),
    };
    let ids: HashSet<_> = profiles.iter().map(|p| p.id.clone()).collect();
    profiles.extend(defaults.into_iter().filter(|p| !ids.contains(&p.id)));
    Ok((profiles, warning))
}
