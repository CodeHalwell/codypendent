//! One projection for transcript measurement, hit testing and keyboard traversal.
//! Groups are local view state. The event transcript is never rewritten.
use super::{RunView, ToolCard, ToolOutcome, ToolStatus, TranscriptEntry};
use crate::remote_ui::sanitize_terminal_text;
use crate::render::truncate_display_width;
use crate::RunLayout;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Groups {
    pub open: std::collections::BTreeSet<usize>,
    pub on_header: bool,
}

impl Groups {
    pub fn evict_first(&mut self) {
        self.open = self.open.iter().map(|n| n.saturating_sub(1)).collect();
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub index: usize,
    /// Non-zero for a synthetic heading. Its first real child has the same index.
    pub count: usize,
}

/// A recovery notice is one logical line but includes several copies of the
/// absolute checkout path. Keep the only-copy warning visible even when folded.
pub(crate) fn recovery_note(text: &str) -> Option<(&str, bool)> {
    let (_, body) = text
        .strip_prefix("Kept the worktree ")?
        .split_once(" and its branch `")?;
    let (_, message) = body.split_once("`: it held ")?;
    let (reason, details) = message.split_once(", so nothing was deleted. ")?;
    if !details.contains(" Recover or discard it with ") {
        return None;
    }
    if details.starts_with("Its diff is saved as artifact ") {
        Some((reason, true))
    } else if details.starts_with("No patch could be exported, so the worktree is the only copy.") {
        Some((reason, false))
    } else {
        None
    }
}

// Only collapse routine routing receipts. A skipped provider, fallback or
// exploration decision adds more text and must stay visible.
pub(crate) fn subscription_receipt(text: &str) -> Option<(&str, &'static str)> {
    let (model, detail) = text
        .strip_prefix("Hosted Auto selected `")?
        .split_once("` for ")?;
    let (choice, score) = detail
        .strip_suffix(").")?
        .rsplit_once(" subscription tier, feedback score ")?;
    score.parse::<i64>().ok()?;
    let tier = match choice.rsplit_once(" (")?.1 {
        "primary" => "Primary tier",
        "stronger" => "Stronger tier",
        _ => return None,
    };
    Some((model, tier))
}

fn groupable(entry: &TranscriptEntry) -> bool {
    match entry {
        TranscriptEntry::Tool(tool) => {
            tool.status == ToolStatus::Completed
                && matches!(tool.outcome, Some(ToolOutcome::Succeeded))
        }
        TranscriptEntry::Reasoning { .. } => true,
        _ => false,
    }
}

/// A finished answer may follow a long sequence of updates and retries. Only
/// fold the contiguous work immediately before that answer. A question, notice,
/// different model, patch, pending tool or approval is always a boundary.
pub(crate) fn recap(run: &RunView, layout: RunLayout) -> Option<std::ops::Range<usize>> {
    if !matches!(layout, RunLayout::Studio | RunLayout::Workbench)
        || run.state != codypendent_protocol::RunState::Completed
    {
        return None;
    }
    let entries = &run.transcript;
    let end = entries.iter().rposition(|entry| {
        !matches!(
            entry,
            TranscriptEntry::Completed { .. }
                | TranscriptEntry::Patch(_)
                | TranscriptEntry::Backstage { .. }
                | TranscriptEntry::Note { .. }
        )
    })?;
    let TranscriptEntry::Model { text, model, .. } = &entries[end] else {
        return None;
    };
    if text.trim().is_empty() {
        return None;
    }
    let mut calls = 0;
    let mut start = end;
    for entry in entries[..end].iter().rev() {
        match entry {
            TranscriptEntry::Tool(card) if card.status == ToolStatus::Completed => calls += 1,
            TranscriptEntry::Reasoning { model: id, .. } if id.is_none() || id == model => {}
            TranscriptEntry::Model { model: id, .. } if id == model && calls > 0 => {}
            _ => break,
        }
        start -= 1;
    }
    (calls >= 2 && end - start >= 3).then_some(start..end)
}

/// During a run only successful calls are grouped. Once a final answer is
/// available the work log can include failures, counted in its heading.
pub(crate) fn items(
    run: &RunView,
    layout: RunLayout,
    selected: Option<usize>,
) -> impl Iterator<Item = Item> + '_ {
    let entries = &run.transcript;
    let mut index = 0;
    let mut end = 0;
    let recap = recap(run, layout);
    std::iter::from_fn(move || {
        let entry = entries.get(index)?;
        let log = recap.as_ref().filter(|range| range.start == index);
        if index >= end && layout != RunLayout::Console && (log.is_some() || groupable(entry)) {
            let start = index;
            end = log.map_or_else(
                || {
                    start
                        + entries[start..]
                            .iter()
                            .take_while(|item| groupable(item))
                            .count()
                },
                |range| range.end,
            );
            let members = &entries[start..end];
            if members.len() > 1
                && members
                    .iter()
                    .any(|e| matches!(e, TranscriptEntry::Tool(_)))
            {
                // Search and a tool finishing under the cursor must never hide the selection.
                if !run.groups.open.contains(&start)
                    && !selected.is_some_and(|i| !run.groups.on_header && (start..end).contains(&i))
                {
                    index = end;
                }
                return Some(Item {
                    index: start,
                    count: end - start,
                });
            }
        }
        index += 1;
        Some(Item {
            index: index - 1,
            count: 0,
        })
    })
}

pub(crate) fn parts(card: &ToolCard) -> (&str, &str) {
    let label = card.label.as_deref().unwrap_or_default();
    if card.tool.starts_with("acp:") || card.tool.starts_with("toolu_") {
        return label.split_once(" · ").unwrap_or((label, ""));
    }
    (&card.tool, label)
}

/// Some ACP adapters send a final generic "Tool" update with the same
/// target. Keep the previously reported verb when this happens.
pub(crate) fn updated_label(card: &ToolCard, label: String) -> String {
    let (verb, target) = parts(card);
    if !verb.is_empty()
        && !target.is_empty()
        && verb != "Tool"
        && (card.tool.starts_with("acp:") || card.tool.starts_with("toolu_"))
        && label.strip_prefix("Tool · ") == Some(target)
    {
        return format!("{verb} · {target}");
    }
    label
}

pub(crate) fn summary(entries: &[TranscriptEntry]) -> String {
    let mut counts = [0usize; 6];
    for entry in entries {
        let i = match entry {
            TranscriptEntry::Tool(card) => {
                let name = parts(card).0;
                match name {
                    "Read File" | "Read" | "workspace.read_file" | "read_file" => 0,
                    "Search" | "Grep" | "Glob" | "workspace.search" => 1,
                    "Terminal" | "Bash" | "shell.run" | "repository.test" => 2,
                    "Edit File"
                    | "Write File"
                    | "Edit"
                    | "Write"
                    | "workspace.write_file"
                    | "workspace.edit_file" => 3,
                    _ => 4,
                }
            }
            TranscriptEntry::Reasoning { .. } => 5,
            _ => continue,
        };
        counts[i] += 1;
    }
    counts
        .into_iter()
        .zip([
            ("read", "reads"),
            ("search", "searches"),
            ("command", "commands"),
            ("edit", "edits"),
            ("call", "calls"),
            ("thought", "thoughts"),
        ])
        .filter(|(n, _)| *n > 0)
        .map(|(n, (one, many))| format!("{n} {}", if n == 1 { one } else { many }))
        .collect::<Vec<_>>()
        .join("  ·  ")
}

fn basename(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

// The compact view and the checks panel should agree on the executable. Only
// unwrap familiar launchers in the first command, never scan output or script
// text for a test runner. The full tool label is retained for expansion.
fn command_parts(command: &str) -> (&str, impl Iterator<Item = &str> + Clone) {
    let command = &command[..command.floor_char_boundary(command.len().min(1024))];
    let mut words = command
        .trim_start()
        .split([';', '|', '&', '\n'])
        .next()
        .unwrap_or_default()
        .split_ascii_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .peekable();
    loop {
        let Some(word) = words.next() else {
            return ("", words);
        };
        if word.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }) {
            continue;
        }
        let bin = basename(word);
        match bin {
            "env" => continue,
            "sh" | "bash" | "zsh" if matches!(words.peek(), Some(&"-lc" | &"-c")) => {
                words.next();
            }
            "uv" if words.peek() == Some(&"run") => {
                words.next();
                while let Some(flag) = words.next_if(|w| w.starts_with('-')) {
                    match flag {
                        "--" => break,
                        "--with"
                        | "--with-editable"
                        | "--with-requirements"
                        | "--python"
                        | "-p"
                        | "--project"
                        | "--directory"
                        | "--extra"
                        | "--group" => {
                            words.next();
                        }
                        _ => {}
                    }
                }
            }
            "python" | "python3" => {
                while words
                    .next_if(|w| matches!(*w, "-B" | "-u" | "-I"))
                    .is_some()
                {}
                if words.peek() == Some(&"-m") {
                    words.next();
                    return (words.next().unwrap_or(bin), words);
                }
                return (bin, words);
            }
            _ => return (bin, words),
        }
    }
}

fn has_check_flag<'a>(words: impl Iterator<Item = &'a str>) -> bool {
    words.take_while(|s| *s != "--").any(|s| s == "--check")
}

fn test_runner(bin: &str) -> bool {
    matches!(
        bin,
        "pytest" | "py.test" | "unittest" | "jest" | "vitest" | "ctest"
    )
}

// This classifies commands only. Tool outcomes determine their status.
pub(crate) fn is_check(card: &ToolCard) -> bool {
    let (name, command) = parts(card);
    if name == "repository.test" {
        return true;
    }
    if !matches!(name, "Terminal" | "Bash" | "shell.run") {
        return false;
    }
    let (bin, mut words) = command_parts(command);
    let sub = words.next();
    match bin {
        _ if test_runner(bin) => true,
        "cargo" => {
            matches!(sub, Some("check" | "test" | "clippy" | "nextest"))
                || (sub == Some("fmt") && has_check_flag(words))
        }
        "ruff" => sub == Some("check") || (sub == Some("format") && has_check_flag(words)),
        "npm" | "yarn" | "pnpm" | "bun" => {
            let script = if sub == Some("run") {
                words.next()
            } else {
                sub
            };
            matches!(script, Some("test" | "check" | "lint" | "typecheck"))
        }
        "go" | "dotnet" | "make" | "swift" | "mvn" => matches!(sub, Some("test" | "check")),
        "node" => sub == Some("--test"),
        "git" => sub == Some("diff") && has_check_flag(words),
        _ => false,
    }
}

fn compact_command(command: &str) -> String {
    let (bin, mut words) = command_parts(command);
    let sub = words.next().unwrap_or_default();
    let target = |verb: &str, path: &str| {
        if path.is_empty() || path == "." {
            verb.to_owned()
        } else {
            format!("{verb} · {}", basename(path))
        }
    };
    match (bin, sub) {
        ("", _) => "Run command".into(),
        ("git", "diff") if has_check_flag(words.clone()) => "Check diff".into(),
        ("git", "diff") => "View diff".into(),
        ("git", "status") => "Check git status".into(),
        ("cat" | "head" | "tail" | "less", _) => target("Read", words.last().unwrap_or(sub)),
        ("sed", "-n") => target("Read", words.last().unwrap_or_default()),
        _ if test_runner(bin) => {
            let mut args = std::iter::once(sub).chain(words);
            let file = args
                .clone()
                .find(|s| s.contains(".py") && !s.starts_with('-'))
                .or_else(|| args.find(|s| !s.starts_with('-')))
                .unwrap_or_default();
            target(&format!("Run {bin}"), file)
        }
        ("ruff", "check") => target(
            "Lint",
            words.find(|s| !s.starts_with('-')).unwrap_or_default(),
        ),
        ("ruff", "format") if has_check_flag(words.clone()) => "Check formatting".into(),
        ("python" | "python3", "-c" | "-") => "Run Python script".into(),
        _ => {
            let mut label = format!("Run {bin}");
            for arg in std::iter::once(sub)
                .chain(words)
                .filter(|arg| !arg.is_empty())
                .take(3)
            {
                label.push(' ');
                label.push_str(if arg.starts_with('/') {
                    basename(arg)
                } else {
                    arg
                });
            }
            label
        }
    }
}

pub(crate) fn compact_tool(card: &ToolCard, width: usize) -> String {
    let (name, desc) = parts(card);
    let name = match name {
        "" => "Tool",
        "workspace.read_file" | "Read File" | "read_file" => "Read",
        "workspace.write_file" => "Write",
        "workspace.edit_file" => "Edit",
        "workspace.search" => "Search",
        "shell.run" => "Terminal",
        other => other,
    };
    let mut label = desc.trim();
    if matches!(name, "Read" | "Write" | "Write File" | "Edit" | "Edit File")
        || (name == "Tool" && label.starts_with('/'))
    {
        if let Some((prefix, file)) = label.rsplit_once('/') {
            let parent = prefix.rsplit('/').next().unwrap_or_default();
            let budget = width.saturating_sub(name.width() + 3);
            if !file.is_empty() {
                label = if parent.starts_with("run-") || parent.width() + file.width() + 1 > budget
                {
                    file
                } else if prefix.contains('/') {
                    &label[prefix.len() - parent.len()..]
                } else {
                    label
                };
            }
        }
    } else if matches!(name, "Terminal" | "Bash") {
        return truncate_display_width(&sanitize_terminal_text(&compact_command(label)), width);
    }
    let mut short = sanitize_terminal_text(name);
    if !label.is_empty() {
        short.push_str(" · ");
        short.push_str(&sanitize_terminal_text(label));
    }
    truncate_display_width(&short.replace(['\r', '\n', '\t'], " "), width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(label: &str) -> ToolCard {
        ToolCard {
            tool: "acp:opaque".into(),
            label: Some(label.into()),
            status: ToolStatus::Running,
            action: None,
            args_digest: None,
            outcome: None,
            artifact: None,
            approval_id: None,
            output_preview: None,
            expanded: false,
        }
    }

    #[test]
    fn compact_actions_keep_the_target_and_preserve_the_full_label() {
        for (label, expected) in [
            ("Terminal · uv run --offline --isolated --no-project --python 3.12 --with '.[google-adk]' python -m pytest -q tests/test_route.py", "Run pytest · test_route.py"),
            ("Bash · /bin/zsh -lc 'git diff HEAD --check'", "Check diff"),
            ("Terminal · /Users/dev/dotfiles/bin/vault-lint", "Run vault-lint"),
            ("Terminal · sed -n '20,46p' examples/demo.py; echo hello", "Read · demo.py"),
            ("Read File · /Users/dev/work/run-abc/src/logic.py", "Read · src/logic.py"),
            ("Terminal · /Users/dev/.venv/bin/ruff check src/routes.py", "Lint · routes.py"),
        ] {
            let card = call(label);
            assert_eq!(compact_tool(&card, 30), expected);
            assert_eq!(card.label.as_deref(), Some(label));
            assert!(compact_tool(&card, 0).is_empty());
        }
    }

    #[test]
    fn check_detection_uses_the_invocation_not_mentions_or_filenames() {
        for command in [
            "uv run --offline --isolated --no-project --python 3.12 --with '.[google-adk]' python -m pytest -q tests/test_route.py",
            "/bin/zsh -lc 'PYTHONPATH=. /tmp/venv/bin/python3 -B -m unittest'",
            "uv run --with=ruff ruff check .",
            "python -m ruff format --check src",
            "cargo test --all",
            "pnpm run lint",
            "git diff --check HEAD",
        ] {
            assert!(is_check(&call(&format!("Terminal · {command}"))), "{command}");
        }
        for label in [
            "Read File · tests/pytest.ini",
            "Terminal · echo pytest",
            "Bash · uv run --with pytest echo pytest",
            "Terminal · git diff -- --check",
            "Terminal · git diff; echo --check",
            "Terminal · ruff format src",
            "Terminal · python -c 'import pytest'",
        ] {
            assert!(!is_check(&call(label)), "{label}");
        }
    }
}
