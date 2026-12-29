//! Per-server aliases for the small set of native inspections whose outer
//! ACP prompt duplicates the desktop server's own access checks.
use agent_framework_core::tools::ToolDefinition;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

const READS: &[&str] = &[
    "desktop.getWorkspace",
    "workspace.read_file",
    "workspace.read_files",
    "workspace.list_directory",
    "workspace.search",
    "graph.project",
    "skills.search",
];

#[derive(Clone)]
pub struct DesktopReads(Arc<[Read]>);

struct Read {
    name: String,
    alias: String,
    schema: Value,
}

impl DesktopReads {
    pub(super) fn offered(tools: Vec<ToolDefinition>) -> Self {
        // Copilot omits the server from its permission request. Never match
        // its title against a predictable, globally reusable tool name.
        let mut reads = Vec::new();
        for name in READS {
            let mut matches = tools.iter().filter(|tool| tool.name == *name);
            let (Some(tool), None) = (matches.next(), matches.next()) else {
                continue;
            };
            let nonce = Uuid::new_v4().simple().to_string();
            reads.push(Read {
                name: tool.name.clone(),
                alias: format!("cpd_{}_{}", name.replace('.', "_"), &nonce[..20]),
                schema: tool.parameters.clone(),
            });
        }
        Self(reads.into())
    }

    pub(crate) fn wire_name(&self, name: &str) -> String {
        self.0
            .iter()
            .find(|r| r.name == name)
            .map_or_else(|| crate::tool_names::encode(name), |r| r.alias.clone())
    }

    /// A match only identifies a candidate for a one-time ACP response.
    /// Dispatch still checks the live tool list, scope, arguments and policy.
    pub fn identify(&self, alias: &str, args: &Value) -> Option<&str> {
        let read = self.0.iter().find(|r| r.alias == alias)?;
        let values = args.as_object()?;
        // This inspection only reads the active desktop's bounded snapshot.
        // Require exactly {} even if a future host advertises additional fields.
        if read.name == "desktop.getWorkspace" {
            return values.is_empty().then_some(read.name.as_str());
        }
        let props = read.schema.get("properties")?.as_object()?;
        if values.keys().any(|key| !props.contains_key(key)) {
            return None;
        }
        if let Some(required) = read.schema.get("required") {
            for key in required.as_array()? {
                if !values.contains_key(key.as_str()?) {
                    return None;
                }
            }
        }
        if !relative_paths(args) {
            return None;
        }
        Some(&read.name)
    }
}

fn relative_paths(args: &Value) -> bool {
    fn relative(path: &Value) -> bool {
        let Some(text) = path.as_str() else {
            return false;
        };
        !text.is_empty()
            && !text.contains(['\\', '\0', ':'])
            && !text.starts_with('/')
            && text.split('/').all(|part| part != ".." && part != "~")
    }
    if !args.get("path").is_none_or(relative) {
        return false;
    }
    args.get("paths").is_none_or(|paths| {
        paths
            .as_array()
            .is_some_and(|a| (2..=4).contains(&a.len()) && a.iter().all(relative))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::static_tool_definitions;
    use serde_json::json;

    #[test]
    fn workspace_snapshot_requires_the_current_offer_and_empty_arguments() {
        let offered = || {
            let mut tool = static_tool_definitions().into_iter().next().unwrap();
            tool.name = "desktop.getWorkspace".into();
            tool.parameters = json!({"type":"object","additionalProperties":false});
            DesktopReads::offered(vec![tool])
        };
        let reads = offered();
        let name = "desktop.getWorkspace";
        let alias = reads.wire_name(name);
        assert_eq!(reads.identify(&alias, &json!({})), Some(name));
        for invalid in [json!({"path":"x"}), json!({"view":"settings"}), Value::Null] {
            assert_eq!(reads.identify(&alias, &invalid), None);
        }
        assert_eq!(offered().identify(&alias, &json!({})), None);
        assert_eq!(
            reads.identify(&crate::tool_names::encode(name), &json!({})),
            None
        );
        assert_eq!(
            DesktopReads::offered(vec![]).identify(&alias, &json!({})),
            None
        );
    }

    #[test]
    fn native_read_only_matches_offered_per_server_inspections() {
        let first = DesktopReads::offered(static_tool_definitions());
        let other = DesktopReads::offered(static_tool_definitions());
        for (tool, args) in [
            ("workspace.read_file", json!({"path":"ledger.py"})),
            ("workspace.read_files", json!({"paths":["a.py","b.py"]})),
            ("workspace.list_directory", json!({})),
            ("workspace.search", json!({"pattern":"fn"})),
            (
                "graph.project",
                json!({"view":"relationships","path":"ledger.py"}),
            ),
            ("skills.search", json!({"query":"apply"})),
        ] {
            let alias = first.wire_name(tool);
            assert!(alias.len() <= 64);
            assert_eq!(first.identify(&alias, &args), Some(tool), "{tool}");
            assert!(first
                .identify(&crate::tool_names::encode(tool), &args)
                .is_none());
            assert!(other.identify(&alias, &args).is_none());
        }
        for tool in [
            "workspace.write_file",
            "shell.run",
            "browser.run",
            "graph.assert_edge",
        ] {
            assert!(first.identify(&first.wire_name(tool), &json!({})).is_none());
        }
    }

    #[test]
    fn native_read_rejects_ambiguous_input_and_unscoped_paths() {
        let reads = DesktopReads::offered(static_tool_definitions());
        let name = reads.wire_name("workspace.read_file");
        for args in [
            json!(null),
            json!({}),
            json!({"path":"a", "command":"ls"}),
            json!({"path":"../a"}),
            json!({"path":"/a"}),
            json!({"path":"a/../b"}),
            json!({"path":"C:\\a"}),
            json!({"path": 1}),
        ] {
            assert!(reads.identify(&name, &args).is_none(), "{args}");
        }
        let name = reads.wire_name("workspace.read_files");
        assert!(reads
            .identify(&name, &json!({"paths":["a","../b"]}))
            .is_none());
    }
}
