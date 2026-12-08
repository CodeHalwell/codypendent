use std::path::{Component, Path, PathBuf};

use codypendent_daemon::policy::PathScope;
use codypendent_knowledge::project_graph::{ProjectGraphQuery, ProjectGraphView};
use codypendent_protocol::ProposedAction;
use serde_json::{json, Value};

use super::ToolError;

#[cfg(unix)]
mod inventory;

pub(crate) struct ProjectGraph;

impl ProjectGraph {
    pub(crate) const NAME: &'static str = "graph.project";
    pub(crate) const DESCRIPTION: &'static str = "Map the current worktree. Start with {} for the layout or {\"view\":\"files\"} for a file list. Add filters after seeing real paths. Use files to locate tests, manifests and entry points, then relationships with one exact file for source evidence. Follow next_offset for more results. Coverage describes limits and excluded files.";

    pub(crate) fn schema() -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "view":{"type":"string","enum":["overview","files","relationships"],"description":"Defaults to overview."},
            "path":{"type":"string","description":"Omit for the whole checkout. For a file, copy its checkout-relative path from the objective or a tool result. Use view=relationships for import targets and source lines."},
            "role":{"type":"string","description":"Optional path-role filter; omit for all roles.","enum":["manifest","source","test","entrypoint","documentation","configuration","build","ci","migration","asset","other"]},
            "query":{"type":"string","description":"Optional case-insensitive literal substring. In overview/files it matches paths; in relationships it matches edge fields. Omit for all entries."},
            "scan_after":{"type":"string","description":"For files only: after paging a partial scan, pass scan.next_scan_after with offset 0 to continue."},
            "offset":{"type":"integer","minimum":0,"description":"Use next_offset to continue."},
            "limit":{"type":"integer","minimum":1,"maximum":100,"description":"Maximum entries, default 20."}
        }})
    }

    // Only exact worktree prefixes qualify. The caller validates the resulting
    // relative path, and execution still goes through the scoped filesystem.
    fn checkout_relative(raw: &str, checkout: &Path) -> Result<String, String> {
        let path = Path::new(raw);
        let canonical;
        let relative = match path.strip_prefix(checkout) {
            Ok(relative) => relative,
            Err(_) => {
                canonical = checkout
                    .canonicalize()
                    .map_err(|_| "graph.project: unavailable worktree")?;
                path.strip_prefix(&canonical)
                    .map_err(|_| "graph.project: absolute path is outside this worktree")?
            }
        };
        Ok(if relative.as_os_str().is_empty() {
            ".".into()
        } else {
            relative.to_string_lossy().into_owned()
        })
    }

    pub(crate) fn parse(args: &Value, checkout: &Path) -> Result<ProjectGraphQuery, String> {
        let mut request: ProjectGraphQuery =
            serde_json::from_value(args.clone()).map_err(|e| format!("graph.project: {e}"))?;
        if let Some(raw) = request
            .path
            .as_deref()
            .filter(|p| Path::new(p).is_absolute())
        {
            request.path = Some(Self::checkout_relative(raw, checkout)?);
        }
        for item in [&mut request.path, &mut request.scan_after]
            .into_iter()
            .flatten()
        {
            let path = Path::new(item);
            if item.is_empty()
                || item.contains('\0')
                || path
                    .components()
                    .any(|p| !matches!(p, Component::Normal(_) | Component::CurDir))
            {
                return Err("graph.project requires a path relative to this worktree".into());
            }
            let cleaned: PathBuf = path
                .components()
                .filter(|c| *c != Component::CurDir)
                .collect();
            *item = if cleaned.as_os_str().is_empty() {
                ".".into()
            } else {
                cleaned.to_string_lossy().into_owned()
            };
        }
        if request.scan_after.is_some() && request.view != ProjectGraphView::Files {
            return Err("graph.project scan_after is only available for the files view".into());
        }
        if matches!(request.view, ProjectGraphView::Relationships)
            && request.path.as_deref().is_none_or(|p| p == ".")
        {
            return Err(
                "graph.project relationships requires the exact repository-relative path of a file"
                    .into(),
            );
        }
        if !(1..=100).contains(&request.limit) {
            return Err("graph.project limit must be between 1 and 100".into());
        }
        Ok(request)
    }

    pub(crate) fn action(
        request: &ProjectGraphQuery,
        worktree: &Path,
        scope: &PathScope,
    ) -> Result<ProposedAction, String> {
        let (root, restricted) = Self::checkout_scope(worktree, scope)?;
        let mut paths = restricted.roots;
        if let Some(path) = &request.path {
            if path != "." {
                paths.push(root.join(path));
            }
        }
        Ok(ProposedAction::ReadFiles {
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        })
    }

    fn checkout_scope(worktree: &Path, scope: &PathScope) -> Result<(PathBuf, PathScope), String> {
        let (root, _) = scope.resolve(worktree);
        let mut roots: Vec<_> = scope
            .roots
            .iter()
            .filter_map(|allowed| {
                if root.starts_with(allowed) {
                    Some(root.clone())
                } else {
                    allowed.starts_with(&root).then(|| allowed.clone())
                }
            })
            .filter(|path| !scope.deny.iter().any(|denied| path.starts_with(denied)))
            .collect();
        roots.sort();
        roots.dedup();
        let mut distinct = Vec::<PathBuf>::new();
        for path in roots {
            if !distinct.iter().any(|parent| path.starts_with(parent)) {
                distinct.push(path);
            }
        }
        if distinct.is_empty() {
            return Err("graph.project has no readable roots in this worktree".into());
        }
        Ok((root, PathScope::new(distinct, scope.deny.clone())))
    }

    #[cfg(unix)]
    pub(crate) async fn execute(
        request: ProjectGraphQuery,
        worktree: &Path,
        scope: &PathScope,
    ) -> Result<String, ToolError> {
        let (root, scope) = Self::checkout_scope(worktree, scope).map_err(anyhow::Error::msg)?;
        tokio::task::spawn_blocking(move || inventory::query(&root, &scope, request))
            .await
            .map_err(|e| anyhow::anyhow!("project graph worker failed: {e}"))?
    }

    #[cfg(not(unix))]
    pub(crate) async fn execute(
        _: ProjectGraphQuery,
        _: &Path,
        _: &PathScope,
    ) -> Result<String, ToolError> {
        Err(ToolError::Other(anyhow::anyhow!(
            "secure project inspection is unsupported on this platform"
        )))
    }
}

#[cfg(all(test, unix))]
mod tests;
