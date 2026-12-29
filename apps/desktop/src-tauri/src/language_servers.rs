use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

mod discovery;
mod profiles;
#[cfg(test)]
mod tests;
use discovery::Search;

pub(crate) fn project_runtime(root: &Path, runtime: &str) -> Result<Command> {
    Search::new(root.to_owned())
        .runtime(runtime)
        .with_context(|| format!("Could not find a local {runtime} executable outside the project"))
}

static RESOURCES: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCES.set(dir);
}

pub(crate) struct Launch {
    pub command: Command,
    pub language: String,
    pub initialization_options: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    servers: Vec<Entry>,
    config_path: PathBuf,
    warning: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    name: String,
    languages: Vec<String>,
    matches: bool,
    language_id: Option<String>,
    available: bool,
    source: Option<&'static str>,
    binary: String,
    install: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    id: String,
    name: String,
    command: String,
    languages: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    initialization_options: Value,
    #[serde(default)]
    install: String,
}

impl Profile {
    fn language(&self, name: &str) -> Option<String> {
        self.languages
            .iter()
            .flat_map(|(language, patterns)| {
                patterns.iter().map(move |pattern| (language, pattern))
            })
            .filter_map(|(language, pattern)| {
                profiles::score(name, pattern).map(|priority| (priority, language))
            })
            .max_by_key(|(priority, _)| *priority)
            .map(|(_, language)| language.clone())
    }

    fn entry(self, search: &Search, file: &str) -> Entry {
        let language_id = self.language(file);
        let source = search.find(&self).map(|launch| launch.source);
        let install = if self.install.is_empty() {
            format!("Check the configured path for {}", self.name)
        } else {
            self.install
        };
        Entry {
            id: self.id,
            name: self.name,
            languages: self.languages.into_keys().collect(),
            matches: language_id.is_some(),
            language_id,
            available: source.is_some(),
            source,
            binary: self.command,
            install,
        }
    }
}

struct Workspace {
    search: Search,
    profiles: Vec<Profile>,
    config: PathBuf,
    warning: Option<String>,
}

impl Workspace {
    fn new(root: &Path) -> Result<Self> {
        let config = crate::runtime_paths::resolve()?
            .config_dir
            .join("language-servers.json");
        Self::load(root.canonicalize()?, config)
    }

    fn load(root: PathBuf, config: PathBuf) -> Result<Self> {
        let (profiles, warning) = profiles::load(&root, &config)?;
        Ok(Self {
            search: Search::new(root),
            profiles,
            config,
            warning,
        })
    }

    fn filename(&self, file: &Path) -> Result<String> {
        if file.as_os_str().is_empty() || file == self.search.root {
            return Ok(String::new());
        }
        let path = file.canonicalize().context("File unavailable")?;
        ensure!(
            path.starts_with(&self.search.root) && path.is_file(),
            "File outside this workspace"
        );
        Ok(path
            .file_name()
            .context("Invalid filename")?
            .to_string_lossy()
            .into_owned())
    }

    fn catalog(self, file: &Path) -> Result<Catalog> {
        let filename = self.filename(file)?;
        let servers = self
            .profiles
            .into_iter()
            .map(|p| p.entry(&self.search, &filename))
            .collect();
        Ok(Catalog {
            servers,
            config_path: self.config,
            warning: self.warning,
        })
    }

    fn launch(self, file: &Path, id: &str) -> Result<Launch> {
        let filename = self.filename(file)?;
        let server = self
            .profiles
            .into_iter()
            .find(|s| s.id == id)
            .context("Unknown language server")?;
        let language = server
            .language(&filename)
            .context("This server does not support this file")?;
        let program = self
            .search
            .find(&server)
            .with_context(|| format!("{} is not installed or unavailable", server.name))?;
        let mut options = server.initialization_options;
        if let Some(tsserver) = program.tsserver {
            options["tsserver"]["path"] = Value::String(tsserver.to_string_lossy().into_owned());
        }
        Ok(Launch {
            command: program.command,
            language,
            initialization_options: options,
        })
    }
}

pub(crate) fn catalog(root: &Path, file: &Path) -> Result<Catalog, String> {
    Workspace::new(root)
        .and_then(|w| w.catalog(file))
        .map_err(|e| e.to_string())
}

pub(crate) fn resolve(root: &Path, file: &Path, server_id: &str) -> Result<Launch> {
    Workspace::new(root)?.launch(file, server_id)
}

#[cfg(test)]
pub(crate) fn resolve_default(root: &Path, file: &Path, id: &str) -> Result<Launch> {
    Workspace::load(root.canonicalize()?, root.join("unused.json"))?.launch(file, id)
}
