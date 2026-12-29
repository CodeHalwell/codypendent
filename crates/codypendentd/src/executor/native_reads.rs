//! Suppress only the adapter's duplicate prompt for an inspection served
//! by this run's own MCP connection. Native dispatch still owns the read.
use super::{AcpRunSink, PermissionOption};
use codypendent_integrations::acp_registry::agent_id_from_coordinate;
use codypendent_runtime::desktop_mcp::DesktopReads;
use serde_json::Value;

pub(super) struct NativeReads {
    pub(super) tools: DesktopReads,
    pub(super) policy: String,
}

impl AcpRunSink {
    pub(super) async fn native_read_once(
        &self,
        call: &Value,
        options: &[PermissionOption],
    ) -> Option<String> {
        let reads = self.native_reads.as_ref()?;
        let option = once(options)?;
        let agent = agent_id_from_coordinate(&self.registry_agent_id);
        let (alias, args) = inspection(&agent, call)?;
        let name = reads.tools.identify(alias, args)?;
        if !self
            .approvals
            .permits_native_read(&self.pool, self.session_id, self.run_id, &reads.policy)
            .await
            || self.cancellation.is_cancelled()
        {
            return None;
        }
        tracing::info!(run_id = %self.run_id, agent, tool = name, "native read delegated to desktop policy");
        Some(option.to_owned())
    }
}

fn once(options: &[PermissionOption]) -> Option<&str> {
    let mut candidates = options.iter().filter(|option| option.kind == "allow_once");
    let id = &candidates.next()?.option_id;
    if id.trim().is_empty()
        || candidates.next().is_some()
        || options.iter().filter(|o| o.option_id == *id).count() != 1
    {
        return None;
    }
    Some(id)
}

/// Codex reports the server and tool separately. Copilot only supplies
/// the wire name. In both cases the name must match an alias minted by
/// this particular server, and the arguments its advertised schema.
fn inspection<'a>(agent: &str, call: &'a Value) -> Option<(&'a str, &'a Value)> {
    if call.as_object()?.len() != 5 || call.get("status")? != "pending" {
        return None;
    }
    let id = call.get("toolCallId")?.as_str()?;
    let title = call.get("title")?.as_str()?;
    let raw = call.get("rawInput")?;
    let input = raw.as_object()?;
    match (agent, call.get("kind")?.as_str()?) {
        ("codex-acp", "execute") if id.starts_with("exec-") => {
            let name = title.strip_prefix("mcp.codypendent-desktop.")?;
            if input.len() != 3
                || input.get("server")? != "codypendent-desktop"
                || input.get("tool")? != name
            {
                return None;
            }
            Some((name, input.get("arguments")?))
        }
        ("copilot", "other") if id.starts_with("call_") => Some((title, raw)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_read_requires_a_unique_one_time_choice() {
        let make = |kind: &str, id: &str| PermissionOption {
            kind: kind.into(),
            name: "Allow".into(),
            option_id: id.into(),
        };
        let one = make("allow_once", "one");
        let always = make("allow_always", "always");
        assert_eq!(once(&[always.clone(), one.clone()]), Some("one"));
        assert_eq!(once(&[always]), None);
        assert_eq!(once(&[one.clone(), make("reject_once", "one")]), None);
        assert_eq!(once(&[one, make("allow_once", "two")]), None);
        assert_eq!(once(&[make("allow_once", "")]), None);
    }

    #[test]
    fn native_read_checks_the_complete_adapter_envelope() {
        let args = json!({"path":"README.md"});
        let codex = json!({"toolCallId":"exec-1","status":"pending","kind":"execute",
            "title":"mcp.codypendent-desktop.exact","rawInput":{"server":"codypendent-desktop",
            "tool":"exact","arguments":args}});
        let copilot = json!({"toolCallId":"call_1","kind":"other","status":"pending",
            "title":"exact","rawInput":args});
        assert_eq!(inspection("codex-acp", &codex), Some(("exact", &args)));
        assert_eq!(inspection("copilot", &copilot), Some(("exact", &args)));
        assert!(inspection("codex-acp", &copilot).is_none());
        assert!(inspection("copilot", &codex).is_none());
        assert!(inspection("third-party", &copilot).is_none());
        for (path, value) in [
            ("/rawInput/server", "other"),
            ("/rawInput/tool", "unrelated"),
            ("/kind", "edit"),
            ("/status", "failed"),
            ("/toolCallId", "call_1"),
        ] {
            let mut changed = codex.clone();
            *changed.pointer_mut(path).unwrap() = json!(value);
            assert!(inspection("codex-acp", &changed).is_none());
        }
        let mut command = copilot;
        command["content"] = json!([{"type":"diff"}]);
        assert!(inspection("copilot", &command).is_none());
    }
}
