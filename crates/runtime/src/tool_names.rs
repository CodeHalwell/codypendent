#[cfg(feature = "provider-openai")]
use agent_framework_core::types::{Content, Message};
use sha2::{Digest, Sha256};

#[cfg(feature = "provider-openai")]
use crate::agent::{ModelStep, StepOutcome, ToolDefinition};

pub fn encode(name: &str) -> String {
    if !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        return name.into();
    }
    hashed_name(name)
}

fn hashed_name(name: &str) -> String {
    let readable: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .take(36)
        .collect();
    format!(
        "cpd_{readable}_{}",
        &hex::encode(Sha256::digest(name.as_bytes()))[..20]
    )
}

#[cfg(feature = "provider-openai")]
#[derive(Clone, Copy)]
pub enum WireNames {
    Hosted,
    Ollama,
}

#[cfg(feature = "provider-openai")]
impl WireNames {
    pub fn name(self, canonical: &str) -> String {
        if matches!(self, Self::Hosted) {
            return encode(canonical);
        }
        // Reserve "__" for namespace boundaries and "cpd_" for the bounded
        // hash fallback. A literal plugin name can never shadow a short alias.
        if canonical.contains("__")
            || canonical.split('.').any(|part| {
                part.is_empty()
                    || part.starts_with('_')
                    || part.ends_with('_')
                    || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return hashed_name(canonical);
        }
        let alias = canonical.replace('.', "__");
        if alias.len() > 64 || alias.starts_with("cpd_") {
            hashed_name(canonical)
        } else {
            alias
        }
    }

    /// Translate whole tool references in harness-authored guidance only.
    /// Paths, arguments, user instructions and observations keep their bytes.
    pub fn references(self, prose: &str, tools: &[ToolDefinition]) -> String {
        if matches!(self, Self::Hosted) {
            return prose.into();
        }
        let identifier = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        let mut translated = String::with_capacity(prose.len());
        for part in prose.split_inclusive(|c| !identifier(c)) {
            let word = part.trim_end_matches(|c| !identifier(c) || c == '.');
            if word.contains('.') && tools.iter().any(|tool| tool.name == word) {
                translated.push_str(&self.name(word));
                translated.push_str(&part[word.len()..]);
            } else {
                translated.push_str(part);
            }
        }
        translated
    }

    pub fn encode_history(self, messages: &mut [Message]) {
        for message in messages {
            for content in &mut message.contents {
                if let Content::FunctionCall(call) = content {
                    call.name = self.name(&call.name);
                }
            }
        }
    }

    pub fn decode_step(self, mut outcome: StepOutcome, tools: &[ToolDefinition]) -> StepOutcome {
        let restore = |name: &mut String| {
            if let Some(tool) = tools.iter().find(|tool| self.name(&tool.name) == *name) {
                name.clone_from(&tool.name);
            }
        };
        if let ModelStep::CallTool { tool, .. } = &mut outcome.step {
            restore(tool);
        }
        for call in &mut outcome.extra_calls {
            restore(&mut call.tool);
        }
        outcome
    }
}

#[cfg(all(test, feature = "provider-openai"))]
mod tests {
    use super::*;
    use agent_framework_core::tools::{ApprovalMode, ToolKind};
    use serde_json::json;

    #[test]
    fn local_aliases_are_short_and_cannot_shadow_a_literal_or_fallback_name() {
        let style = WireNames::Ollama;
        assert_eq!(style.name("workspace.read_file"), "workspace__read_file");
        assert_eq!(style.name("plan_enter"), "plan_enter");
        let literal = "workspace__read_file";
        let fallback = style.name(literal);
        let long = "a".repeat(65);
        let names = [
            "workspace.read_file",
            literal,
            &fallback,
            "a_.b",
            "a._b",
            "a..b",
            "a__b",
            "mcp.a.b",
            "mcp.a__b",
            "cpd.x",
            "xé",
            &long,
        ];
        let encoded: std::collections::HashSet<_> =
            names.iter().map(|name| style.name(name)).collect();
        assert_eq!(encoded.len(), names.len());
        assert!(encoded
            .iter()
            .all(|name| name.len() <= 64
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')));
    }

    #[test]
    fn hosted_tool_names_are_bounded_and_do_not_collide_after_punctuation_replacement() {
        let long = "x".repeat(100);
        let names = [
            "desktop.custom.foo",
            "desktop_custom_foo",
            "desktop.custom_foo",
            &long,
        ];
        let encoded: std::collections::HashSet<String> =
            names.iter().map(|name| encode(name)).collect();
        assert_eq!(encoded.len(), names.len());
        assert!(encoded.iter().all(|name| name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))));
    }

    #[test]
    fn hosted_tool_names_restore_every_parallel_call_to_the_canonical_runtime_name() {
        let tool = ToolDefinition {
            name: "desktop.custom.double".into(),
            description: "Double".into(),
            parameters: json!({"type":"object"}),
            kind: ToolKind::Function,
            approval_mode: ApprovalMode::NeverRequire,
            executor: None,
        };
        let wire = encode(&tool.name);
        let outcome = StepOutcome::unmeasured(ModelStep::CallTool {
            tool: wire.clone(),
            args: json!({}),
        })
        .with_extra_calls(vec![crate::agent::ToolCallRequest {
            tool: wire,
            args: json!({}),
        }]);
        let decoded = WireNames::Hosted.decode_step(outcome, &[tool]);
        assert!(
            matches!(decoded.step, ModelStep::CallTool { tool, .. } if tool == "desktop.custom.double")
        );
        assert_eq!(decoded.extra_calls[0].tool, "desktop.custom.double");
    }
}
