use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Component, Path};

use super::{ProjectEvidence, ProjectRelation};

pub(super) fn supported(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("package.json" | "Cargo.toml" | "pyproject.toml")
    )
}

struct Manifest<'a> {
    path: &'a str,
    files: &'a BTreeSet<&'a str>,
    rows: Vec<ProjectRelation>,
}

impl Manifest<'_> {
    fn declare(
        &mut self,
        key: &[&str],
        name: &str,
        relation: &str,
        kind: &str,
        target_path: Option<String>,
    ) {
        self.rows.push(ProjectRelation {
            from: self.path.to_owned(),
            relation: relation.to_owned(),
            to: name.to_owned(),
            target_kind: kind.to_owned(),
            target_path,
            evidence: ProjectEvidence {
                kind: "manifest",
                path: self.path.to_owned(),
                line: None,
                key: key.iter().map(|s| (*s).to_owned()).collect(),
            },
        });
    }

    fn table(&mut self, value: &Value, keys: &[&str], relation: &str, kind: &str, cargo: bool) {
        let Some(table) = keys
            .iter()
            .try_fold(value, |node, key| node.get(*key))
            .and_then(Value::as_object)
        else {
            return;
        };
        for (name, spec) in table {
            let inherited = cargo && spec.get("workspace").and_then(Value::as_bool) == Some(true);
            let target = if cargo && !inherited {
                spec.get("package").and_then(Value::as_str).unwrap_or(name)
            } else {
                name
            };
            let mut key = keys.to_vec();
            key.push(name);
            let local = (cargo && !inherited)
                .then(|| spec.get("path")?.as_str())
                .flatten()
                .and_then(|p| local_manifest(self.path, p, self.files));
            let target_kind = if inherited {
                "workspace_dependency_key"
            } else {
                kind
            };
            self.declare(&key, target, relation, target_kind, local);
        }
    }

    fn python_requirements(&mut self, value: Option<&Value>, prefix: &[&str], relation: &str) {
        let Some(items) = value.and_then(Value::as_array) else {
            return;
        };
        for (index, item) in items.iter().enumerate() {
            if let Some(name) = item.as_str().and_then(requirement_name) {
                let index = index.to_string();
                let mut key = prefix.to_vec();
                key.push(&index);
                self.declare(&key, name, relation, "package", None);
            }
        }
    }

    fn python(&mut self, value: &Value) {
        let project = &value["project"];
        self.python_requirements(
            project.get("dependencies"),
            &["project", "dependencies"],
            "declares_dependency",
        );
        if let Some(groups) = project["optional-dependencies"].as_object() {
            for (group, list) in groups {
                self.python_requirements(
                    Some(list),
                    &["project", "optional-dependencies", group],
                    "declares_optional_dependency",
                );
            }
        }
        self.table(
            value,
            &["project", "scripts"],
            "declares_command",
            "command",
            false,
        );
    }

    fn cargo(&mut self, value: &Value) {
        for (section, relation) in [
            ("dependencies", "declares_dependency"),
            ("dev-dependencies", "declares_dev_dependency"),
            ("build-dependencies", "declares_build_dependency"),
        ] {
            self.table(value, &[section], relation, "package", true);
            if let Some(targets) = value["target"].as_object() {
                for target in targets.keys() {
                    self.table(
                        value,
                        &["target", target, section],
                        relation,
                        "package",
                        true,
                    );
                }
            }
        }
        self.table(
            value,
            &["workspace", "dependencies"],
            "declares_workspace_dependency",
            "package",
            true,
        );
    }

    fn node(&mut self, value: &Value) {
        for (section, relation) in [
            ("dependencies", "declares_dependency"),
            ("devDependencies", "declares_dev_dependency"),
            ("optionalDependencies", "declares_optional_dependency"),
            ("peerDependencies", "declares_peer_dependency"),
        ] {
            self.table(value, &[section], relation, "package_key", false);
        }
        self.table(value, &["scripts"], "declares_script", "script", false);
        self.table(value, &["bin"], "declares_command", "command", false);
        if value["bin"].is_string() {
            if let Some(name) = value["name"]
                .as_str()
                .and_then(|name| name.rsplit('/').next())
                .filter(|n| !n.is_empty())
            {
                self.declare(&["bin"], name, "declares_command", "command", None);
            }
        }
    }
}

fn requirement_name(requirement: &str) -> Option<&str> {
    let requirement = requirement.trim();
    let name = requirement
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
        .next()?;
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name.ends_with(|c: char| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let next = requirement[name.len()..].trim_start().chars().next();
    matches!(
        next,
        None | Some('[' | '>' | '<' | '=' | '~' | '!' | ';' | '@' | '(')
    )
    .then_some(name)
}

fn local_manifest(path: &str, declared_path: &str, files: &BTreeSet<&str>) -> Option<String> {
    if declared_path.starts_with('/') || declared_path.contains(['\\', ':']) {
        return None;
    }
    let base = Path::new(path).parent()?;
    let mut parts = Vec::new();
    let joined = base.join(declared_path);
    for part in joined.components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    parts.push("Cargo.toml");
    let candidate = parts.join("/");
    files.contains(candidate.as_str()).then_some(candidate)
}

pub(super) fn declarations(
    path: &str,
    source: &str,
    files: &BTreeSet<&str>,
) -> Option<Vec<ProjectRelation>> {
    let name = Path::new(path).file_name()?.to_str()?;
    let value: Value = if name == "package.json" {
        serde_json::from_str(source).ok()?
    } else {
        serde_json::to_value(toml::from_str::<toml::Value>(source).ok()?).ok()?
    };
    if !value.is_object() {
        return None;
    }
    let mut manifest = Manifest {
        path,
        files,
        rows: Vec::new(),
    };
    match name {
        "package.json" => manifest.node(&value),
        "pyproject.toml" => manifest.python(&value),
        "Cargo.toml" => manifest.cargo(&value),
        _ => return None,
    }
    Some(manifest.rows)
}
