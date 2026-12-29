use super::catalog::source;
use crate::{
    language_servers::project_runtime,
    workspace_files::{regular_file, scan_directory},
};
use anyhow::{ensure, Result};
use serde::Serialize;
use serde_json::Value;
use std::{collections::VecDeque, io::Read, path::Path, process::Command};

#[derive(Serialize, Default)]
pub(crate) struct Catalog {
    manifests: Vec<Manifest>,
    warnings: Vec<String>,
    truncated: bool,
}

#[derive(Serialize)]
struct Manifest {
    path: String,
    manager: String,
    yarn_classic: bool,
    virtual_workspace: bool,
    venv: Option<&'static str>,
    tasks: Vec<String>,
    packages: Vec<Package>,
}

#[derive(Serialize)]
struct Package {
    name: String,
    version: String,
    dev: bool,
    workspace: bool,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.len() < 200
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@/._:-".contains(&b))
}
fn dependency(line: &str, dev: bool) -> Option<Package> {
    let line = line.trim();
    let end = line
        .find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
        .unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    valid(name).then(|| Package {
        name: name.into(),
        version: version(rest),
        workspace: false,
        dev,
    })
}
fn version(text: &str) -> String {
    if text.contains(['@', '/', ':']) {
        "custom source".into()
    } else {
        text.chars().take(80).collect()
    }
}
fn dependencies(value: &Value, dev: bool) -> Vec<Package> {
    if let Some(list) = value.as_array() {
        return list
            .iter()
            .filter_map(|v| dependency(v.as_str()?, dev))
            .collect();
    }
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| valid(k))
        .map(|(name, item)| Package {
            name: name.clone(),
            dev,
            workspace: false,
            version: version(
                item.as_str()
                    .or_else(|| item["version"].as_str())
                    .unwrap_or("custom source"),
            ),
        })
        .collect()
}

fn package_manager(data: &Value, js: &str) -> (String, bool) {
    let declared = data["packageManager"].as_str().unwrap_or("");
    let manager = declared
        .split('@')
        .next()
        .filter(|s| matches!(*s, "npm" | "pnpm" | "yarn"))
        .unwrap_or(if js == "yarn@1" { "yarn" } else { js });
    let classic = declared
        .strip_prefix("yarn@")
        .map_or(js == "yarn@1", |v| v.split('.').next() == Some("1"));
    (manager.to_owned(), classic)
}

fn venv_state(root: &Path, dir: &Path) -> &'static str {
    let relative = dir.join(".venv");
    match root.join(&relative).symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing",
        Ok(meta)
            if meta.is_dir()
                && relative
                    .join("pyvenv.cfg")
                    .to_str()
                    .is_some_and(|p| regular_file(root, p).is_ok()) =>
        {
            "ready"
        }
        _ => "blocked",
    }
}

fn parse(root: &Path, name: &str, path: String, text: &str, js: &str) -> Result<Manifest> {
    let mut yarn_classic = false;
    let mut virtual_workspace = false;
    let mut venv = None;
    let mut tasks = vec![];
    let mut packages = vec![];
    let manager = match name {
        "package.json" => {
            let data: Value = serde_json::from_str(text)?;
            if let Some(scripts) = data["scripts"].as_object() {
                tasks.extend(scripts.keys().filter(|k| valid(k)).cloned());
            }
            packages = dependencies(&data["dependencies"], false);
            packages.extend(dependencies(&data["devDependencies"], true));
            let (manager, classic) = package_manager(&data, js);
            yarn_classic = classic;
            manager
        }
        "Cargo.toml" | "pyproject.toml" => {
            let data = serde_json::to_value(toml::from_str::<toml::Value>(text)?)?;
            if name == "Cargo.toml" {
                tasks.extend(["check", "build", "test", "run"].map(String::from));
                packages = dependencies(&data["dependencies"], false);
                packages.extend(dependencies(&data["dev-dependencies"], true));
                virtual_workspace = data["workspace"].is_object() && !data["package"].is_object();
                packages.extend(
                    dependencies(&data["workspace"]["dependencies"], false)
                        .into_iter()
                        .map(|p| Package {
                            workspace: true,
                            ..p
                        }),
                );
                "cargo".into()
            } else {
                tasks.extend(["build", "run pytest"].map(String::from));
                packages = dependencies(&data["project"]["dependencies"], false);
                packages.extend(dependencies(&data["dependency-groups"]["dev"], true));
                "uv".into()
            }
        }
        "requirements.txt" => {
            venv = Path::new(&path).parent().map(|dir| venv_state(root, dir));
            packages = text.lines().filter_map(|s| dependency(s, false)).collect();
            "uv".into()
        }
        "Makefile" => {
            tasks.extend(
                text.lines()
                    .filter_map(|line| line.split_once(':').map(|(target, _)| target))
                    .filter(|target| valid(target) && !target.starts_with('.'))
                    .map(String::from),
            );
            "make".into()
        }
        _ => anyhow::bail!("Unsupported manifest"),
    };
    tasks.sort();
    tasks.dedup();
    Ok(Manifest {
        path,
        manager,
        yarn_classic,
        virtual_workspace,
        venv,
        tasks,
        packages,
    })
}

type Folder = (String, &'static str, usize);

fn yarn_lock(root: &Path, dir: &str) -> &'static str {
    let lock = Path::new(dir).join("yarn.lock");
    let mut header = Vec::new();
    if let Some(file) = lock.to_str().and_then(|s| regular_file(root, s).ok()) {
        if file.take(512).read_to_end(&mut header).is_ok()
            && String::from_utf8_lossy(&header)
                .lines()
                .any(|s| s == "# yarn lockfile v1")
        {
            return "yarn@1";
        }
    }
    "yarn"
}

fn js_manager(
    root: &Path,
    dir: &str,
    entries: &[(String, bool)],
    inherited: &'static str,
) -> &'static str {
    let has = |file: &str| entries.iter().any(|(name, _)| name == file);
    if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        yarn_lock(root, dir)
    } else if has("package-lock.json") {
        "npm"
    } else {
        inherited
    }
}

#[derive(Default)]
struct Discovery {
    catalog: Catalog,
    queue: VecDeque<Folder>,
    budget: usize,
}

fn child_path(dir: &str, name: &str) -> Option<String> {
    if name.starts_with('.')
        || matches!(
            name,
            "node_modules" | "target" | "vendor" | "build" | "dist" | "__pycache__"
        )
    {
        return None;
    }
    Some(if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    })
}

impl Discovery {
    fn add(&mut self, root: &Path, name: &str, path: String, js: &str) {
        match source(root, &path).and_then(|text| parse(root, name, path.clone(), &text, js)) {
            Ok(mut manifest) => {
                self.catalog.truncated |=
                    manifest.tasks.len() + manifest.packages.len() > self.budget;
                manifest.tasks.truncate(self.budget);
                self.budget -= manifest.tasks.len();
                manifest.packages.truncate(self.budget);
                self.budget -= manifest.packages.len();
                self.catalog.manifests.push(manifest)
            }
            Err(_) => self
                .catalog
                .warnings
                .push(format!("Cannot read or parse {path}")),
        }
    }

    fn visit(&mut self, root: &Path, folder: Folder) -> Result<()> {
        let (dir, inherited, depth) = folder;
        let mut entries = match scan_directory(root, &dir) {
            Ok(entries) => entries,
            Err(e) if dir.is_empty() => return Err(e),
            Err(_) => {
                self.catalog.warnings.push(format!("Cannot read {dir}"));
                return Ok(());
            }
        };
        entries.sort();
        self.catalog.truncated |= entries.len() >= 4096;
        let js = js_manager(root, &dir, &entries, inherited);
        for (name, is_dir) in entries {
            let Some(path) = child_path(&dir, &name) else {
                continue;
            };
            if is_dir {
                self.enqueue(path, js, depth);
            } else if matches!(
                name.as_str(),
                "package.json" | "Cargo.toml" | "Makefile" | "pyproject.toml" | "requirements.txt"
            ) {
                if self.full() {
                    self.catalog.truncated = true;
                    break;
                }
                self.add(root, &name, path, js);
            }
        }
        Ok(())
    }

    fn enqueue(&mut self, path: String, js: &'static str, depth: usize) {
        if depth < 3 && self.queue.len() < 160 {
            self.queue.push_back((path, js, depth + 1));
        } else {
            self.catalog.truncated = true;
        }
    }

    fn full(&self) -> bool {
        self.catalog.manifests.len() >= 80 || self.budget == 0
    }
}

pub(super) fn discover(root: &Path) -> Result<Catalog> {
    let mut scan = Discovery {
        budget: 5000,
        ..Default::default()
    };
    scan.queue.push_back((String::new(), "npm", 0));
    for _ in 0..160 {
        let Some(folder) = scan.queue.pop_front() else {
            break;
        };
        scan.visit(root, folder)?;
        if scan.full() {
            break;
        }
    }
    scan.catalog.truncated |= !scan.queue.is_empty();
    Ok(scan.catalog)
}

fn validate_environment(root: &Path, path: &str, args: &[String]) -> Result<()> {
    if args == ["venv", ".venv"] {
        ensure!(
            venv_state(root, Path::new(path)) == "missing",
            "A .venv path already exists. Refresh project files."
        );
    }
    if args
        == [
            "pip",
            "install",
            "--python",
            ".venv",
            "-r",
            "requirements.txt",
        ]
    {
        ensure!(
            venv_state(root, Path::new(path)) == "ready",
            "Create the project environment first."
        );
    }
    Ok(())
}

pub(super) fn task(root: &Path, path: &str, program: &str, args: Vec<String>) -> Result<Command> {
    ensure!(
        matches!(
            program,
            "python3"
                | "uv"
                | "node"
                | "npm"
                | "pnpm"
                | "yarn"
                | "cargo"
                | "go"
                | "make"
                | "docker"
        ),
        "Unsupported runtime"
    );
    ensure!(
        args.len() <= 64
            && args
                .iter()
                .all(|s| s.len() <= 1024 && !s.chars().any(char::is_control)),
        "Invalid task arguments"
    );
    scan_directory(root, path)?;
    let cwd = root.join(path).canonicalize()?;
    ensure!(cwd.starts_with(root), "Choose a folder in this project");
    if program == "uv" {
        validate_environment(root, path, &args)?;
    }
    let mut command = project_runtime(root, program)?;
    command.current_dir(cwd).args(args);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovers_subprojects_and_restricts_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("lib")).unwrap();
        for (file, data) in [
            ("pnpm-lock.yaml", ""),
            (
                "lib/package.json",
                r#"{"scripts":{"build":"x","--help":"y"},"devDependencies":{"foo":"2"}}"#,
            ),
            ("Cargo.toml", "[dependencies]\nbar='2'"),
            ("pyproject.toml", "[project]\ndependencies=['pkg >=2']"),
        ] {
            std::fs::write(root.join(file), data).unwrap();
        }
        let list = discover(&root).unwrap();
        assert_eq!(list.manifests.len(), 3);
        let js = list.manifests.last().unwrap();
        assert_eq!(js.manager, "pnpm");
        assert_eq!(js.tasks, ["build"]);
        assert!(js.packages[0].dev);
        assert_eq!(list.manifests[1].packages[0].name, "pkg");
        assert!(task(&root, "..", "node", vec![]).is_err());
        assert!(task(&root, "", "bash", vec![]).is_err());
    }

    #[test]
    fn keeps_workspace_declarations_separate_from_package_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let text = "[workspace.dependencies]\nthing='2'\n";
        let root = dir.path();
        let parse_cargo =
            |src: &str| parse(root, "Cargo.toml", "Cargo.toml".into(), src, "npm").unwrap();
        let virtual_root = parse_cargo(text);
        assert!(virtual_root.virtual_workspace);
        assert!(virtual_root.packages[0].workspace);
        let mixed = parse_cargo(&format!(
            "{text}[package]\nname='sample'\n[dependencies]\nthing.workspace=true"
        ));
        assert!(!mixed.virtual_workspace);
        assert!(!mixed.packages[0].workspace);
        assert!(mixed.packages[1].workspace);
    }

    #[test]
    fn detects_yarn_classic_lock_and_modern_override() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(
            root.join("yarn.lock"),
            "# This file is generated\n# yarn lockfile v1\n",
        )
        .unwrap();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        let list = discover(&root).unwrap();
        assert!(list.manifests[0].yarn_classic);
        assert_eq!(list.manifests[0].manager, "yarn");
        let modern = serde_json::json!({"packageManager":"yarn@4.1.0"});
        let classic = serde_json::json!({"packageManager":"yarn@1.22.0"});
        assert!(!package_manager(&modern, "yarn@1").1);
        assert!(package_manager(&classic, "npm").1);
    }

    #[test]
    fn requirements_require_a_local_venv_and_never_recreate_an_existing_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("requirements.txt"), "pytest").unwrap();
        let state = || discover(&root).unwrap().manifests[0].venv;
        let create = ["venv", ".venv"].map(String::from);
        let install = [
            "pip",
            "install",
            "--python",
            ".venv",
            "-r",
            "requirements.txt",
        ]
        .map(String::from);
        assert_eq!(state(), Some("missing"));
        assert!(validate_environment(&root, "", &create).is_ok());
        assert!(validate_environment(&root, "", &install).is_err());
        std::fs::create_dir(root.join(".venv")).unwrap();
        assert_eq!(state(), Some("blocked"));
        assert!(validate_environment(&root, "", &create).is_err());
        std::fs::write(root.join(".venv/pyvenv.cfg"), "home = /tmp").unwrap();
        assert_eq!(state(), Some("ready"));
        assert!(validate_environment(&root, "", &install).is_ok());
        assert!(validate_environment(&root, "", &create).is_err());
    }
}
