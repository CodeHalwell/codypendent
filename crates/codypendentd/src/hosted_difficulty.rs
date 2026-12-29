use std::collections::HashSet;

use codypendent_protocol::AgentMode;
use codypendent_routing::{classify, TaskClass, TaskSignals};

pub(crate) const DIFFICULTY_POLICY: &str = "hosted-difficulty/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostedTierPreference {
    Primary,
    Stronger,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct HostedDifficulty {
    pub tier: HostedTierPreference,
    pub reason: &'static str,
    pub task: &'static str,
}

pub(crate) fn classify_difficulty(mode: AgentMode, objective: &str) -> HostedDifficulty {
    use HostedTierPreference::{Primary, Stronger};
    let words = objective.split_whitespace().count();
    let lower = objective.trim().to_lowercase();
    let files = file_scope(objective);
    let class = match mode {
        AgentMode::Build => {
            classify(&TaskSignals::from_objective("build", "agent", 0, objective)).class
        }
        _ => TaskClass::General,
    };
    let diagnosis = matches!(
        class,
        TaskClass::FailingTestDiagnosis | TaskClass::CiDiagnosis
    );
    let (tier, reason) = match mode {
        AgentMode::Plan | AgentMode::Review => (Stronger, "planning or review"),
        _ if words >= 160 => (Stronger, "detailed task specification"),
        _ if files > 1 => (Stronger, "multiple named files"),
        _ if is_cross_cutting(&lower) => (Stronger, "broad or high-impact work"),
        AgentMode::Build if diagnosis => (Stronger, "failure diagnosis"),
        AgentMode::Build if words <= 64 && is_bounded_edit(&lower, files) => {
            (Primary, "bounded edit")
        }
        AgentMode::Ask | AgentMode::Explore if words <= 64 && is_focused_lookup(&lower) => {
            (Primary, "focused lookup")
        }
        _ => (Stronger, "scope needs deeper reasoning"),
    };
    HostedDifficulty {
        tier,
        reason,
        task: learning_task(mode, tier, class),
    }
}

fn learning_task(mode: AgentMode, tier: HostedTierPreference, class: TaskClass) -> &'static str {
    use HostedTierPreference::Primary;
    match mode {
        AgentMode::Plan => "plan",
        AgentMode::Review => "review",
        AgentMode::Ask | AgentMode::Explore if tier == Primary => "lookup",
        AgentMode::Ask | AgentMode::Explore => "investigation",
        AgentMode::Build => match class {
            TaskClass::SmallBugFix | TaskClass::General if tier == Primary => "bounded-edit",
            TaskClass::SmallBugFix => "complex-repair",
            TaskClass::General => "implementation",
            other => other.as_str(),
        },
        _ => "unknown",
    }
}

fn file_scope(objective: &str) -> usize {
    objective
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|character: char| {
                matches!(
                    character,
                    '`' | '"' | '\'' | ',' | '.' | '!' | '?' | ':' | ';' | '(' | ')' | '[' | ']'
                )
            })
        })
        .filter(|word| {
            ["readme", "changelog", "makefile", "dockerfile"]
                .iter()
                .any(|name| word.eq_ignore_ascii_case(name))
                || word.rsplit_once('.').is_some_and(|(stem, extension)| {
                    !stem.is_empty()
                        && !stem.contains("://")
                        && matches!(
                            extension.to_ascii_lowercase().as_str(),
                            "rs" | "py"
                                | "js"
                                | "ts"
                                | "tsx"
                                | "jsx"
                                | "c"
                                | "cpp"
                                | "h"
                                | "java"
                                | "go"
                                | "rb"
                                | "php"
                                | "cs"
                                | "swift"
                                | "kt"
                                | "lua"
                                | "sh"
                                | "sql"
                                | "css"
                                | "html"
                                | "md"
                                | "rst"
                                | "toml"
                                | "yaml"
                                | "yml"
                                | "json"
                                | "xml"
                                | "txt"
                        )
                })
        })
        .collect::<HashSet<_>>()
        .len()
}

fn is_cross_cutting(objective: &str) -> bool {
    let prose = prose_without_literals(objective);
    [
        "across the",
        "across all",
        "across multiple",
        "entire repo",
        "whole repo",
        "cross-cutting",
        "multi-file",
        "end-to-end",
        "migration",
        "migrate",
        "race condition",
        "deadlock",
        "concurrency",
        "concurrent",
        "distributed",
        "security",
        "authentication",
        "authorisation",
        "authorization",
        "data loss",
        "rollback",
        "atomic",
        "backwards compat",
        "backward compat",
        "public api",
        "also implement",
        "also refactor",
    ]
    .iter()
    .any(|phrase| prose.contains(phrase))
}

fn prose_without_literals(mut remaining: &str) -> String {
    let mut prose = String::with_capacity(remaining.len());
    while let Some((start, quote)) = remaining.char_indices().find(|(index, character)| {
        matches!(character, '`' | '\'' | '"')
            && remaining[..*index]
                .chars()
                .next_back()
                .is_none_or(|previous| previous.is_whitespace() || matches!(previous, '(' | '['))
    }) {
        let body = &remaining[start + 1..];
        let Some(end) = body.find(quote) else { break };
        prose.push_str(&remaining[..start]);
        prose.push(' ');
        remaining = &body[end + 1..];
    }
    prose.push_str(remaining);
    prose
}

fn is_bounded_edit(objective: &str, files: usize) -> bool {
    let words = || objective.split(|character: char| !character.is_alphabetic());
    let has_edit = words().any(|word| {
        matches!(
            word,
            "add" | "change" | "correct" | "remove" | "rename" | "replace" | "set" | "update"
        )
    });
    let small_correction = words().any(|word| matches!(word, "typo" | "spelling"));
    let bounded_bug = ["off-by-one", "trailing newline", "trailing whitespace"]
        .iter()
        .any(|description| objective.contains(description));
    (has_edit && (files == 1 || small_correction))
        || (words().any(|word| matches!(word, "fix" | "repair"))
            && (small_correction || (files == 1 && bounded_bug)))
}

fn is_focused_lookup(objective: &str) -> bool {
    let objective = objective.strip_prefix("please ").unwrap_or(objective);
    let named_test = objective.starts_with("diagnose ")
        && objective
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| word.starts_with("test_") && word.len() > 5);
    if named_test {
        return true;
    }
    [
        "find ",
        "list ",
        "locate ",
        "show ",
        "where ",
        "which file ",
        "what file ",
        "what does ",
    ]
    .iter()
    .any(|prefix| objective.starts_with(prefix))
}
