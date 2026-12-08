use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use serde_json::Value;

use crate::hosted_critique::{HostedCritiqueTest, CANDIDATE_TREE};
use crate::{agent::hash_json, model_feedback::is_edit, tools::ShellOutcome};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct VerificationIssue {
    key: CheckKey,
    issue: CheckIssue,
}

#[derive(Debug, PartialEq, Eq)]
struct CheckKey {
    command: String,
    scope: String,
}

impl CheckKey {
    fn refs(&self) -> (&str, &str) {
        (&self.command, &self.scope)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CheckIssue {
    Failed {
        runner: &'static str,
        exit_code: i64,
    },
    Missing {
        command: String,
    },
}

impl fmt::Display for VerificationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.issue {
            CheckIssue::Failed { runner, exit_code } => write!(f, "{runner} exited {exit_code}"),
            CheckIssue::Missing { command } => {
                write!(
                    f,
                    "required check `{command}` has no passing result after the last edit"
                )
            }
        }
    }
}

pub(crate) struct RequiredChecks {
    commands: Vec<(String, String)>,
    scope: String,
}

impl RequiredChecks {
    pub(crate) fn from_objective(objective: &str, worktree: &Path) -> Self {
        let scope = hash_json(&(
            Some(worktree.to_string_lossy()),
            Vec::<(String, String)>::new(),
        ));
        let commands = explicit_commands(objective);
        Self { commands, scope }
    }

    pub(crate) fn assess(&self, actions: &[Value]) -> Vec<VerificationIssue> {
        let mut observed = HashSet::new();
        let mut issues = Vec::new();
        for (runner, command, scope, exit_code) in final_checks(actions) {
            observed.insert((command, scope));
            if exit_code != 0 {
                issues.push(VerificationIssue {
                    key: CheckKey {
                        command: command.to_owned(),
                        scope: scope.to_owned(),
                    },
                    issue: CheckIssue::Failed { runner, exit_code },
                });
            }
        }
        for (digest, command) in &self.commands {
            if !observed.contains(&(digest.as_str(), self.scope.as_str())) {
                issues.push(VerificationIssue {
                    key: CheckKey {
                        command: digest.clone(),
                        scope: self.scope.clone(),
                    },
                    issue: CheckIssue::Missing {
                        command: command.clone(),
                    },
                });
            }
        }
        issues
    }

    pub(crate) fn critique_evidence(
        &self,
        actions: &[Value],
        tree: &str,
    ) -> anyhow::Result<Vec<HostedCritiqueTest>> {
        let issues = self.assess(actions);
        anyhow::ensure!(
            issues.is_empty(),
            "{}",
            issues
                .iter()
                .take(8)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
        let checks = self.candidate_checks(actions, tree);
        anyhow::ensure!(
            !checks.is_empty(),
            "candidate tree has no passing test receipt"
        );
        for (digest, command) in &self.commands {
            anyhow::ensure!(
                checks.iter().any(|(_, (_, tested, _, _))| tested == digest),
                "required check `{command}` has no passing receipt on this candidate tree"
            );
        }
        self.render_candidate_checks(checks)
    }

    pub(crate) fn critique_draft_evidence(
        &self,
        actions: &[Value],
        tree: &str,
    ) -> anyhow::Result<Vec<HostedCritiqueTest>> {
        self.render_candidate_checks(self.candidate_checks(actions, tree))
    }

    fn candidate_checks<'a>(
        &self,
        actions: &'a [Value],
        tree: &str,
    ) -> Vec<(&'a Value, CheckReceipt<'a>)> {
        last_test_receipts(actions)
            .filter(|(receipt, (_, _, scope, _))| {
                *scope == self.scope && receipt[CANDIDATE_TREE].as_str() == Some(tree)
            })
            .take(33)
            .collect()
    }

    fn render_candidate_checks(
        &self,
        checks: Vec<(&Value, CheckReceipt<'_>)>,
    ) -> anyhow::Result<Vec<HostedCritiqueTest>> {
        anyhow::ensure!(checks.len() <= 32, "candidate has too many test receipts");
        checks
            .into_iter()
            .map(|(receipt, (runner, digest, _, exit_code))| {
                let command = self
                    .commands
                    .iter()
                    .find_map(|(sha, command)| (sha == digest).then_some(command.as_str()));
                Ok(HostedCritiqueTest {
                    command: command.unwrap_or(runner).to_owned(),
                    exit_code: i32::try_from(exit_code)?,
                    stdout_artifact: receipt["stdout_artifact"].as_str().map(str::to_owned),
                    stderr_artifact: receipt["stderr_artifact"].as_str().map(str::to_owned),
                })
            })
            .collect()
    }
}

pub(crate) fn verification_repaired(issues: &[VerificationIssue], actions: &[Value]) -> bool {
    let mut passed = HashSet::new();
    for (_, command, scope, exit_code) in final_checks(actions) {
        if exit_code != 0 {
            return false;
        }
        passed.insert((command, scope));
    }
    issues
        .iter()
        .all(|issue| passed.contains(&issue.key.refs()))
}

fn explicit_commands(objective: &str) -> Vec<(String, String)> {
    let mut commands = Vec::new();
    let mut seen = HashSet::new();
    let mut command_list = false;
    let mut fence = None;
    let mut record = |command: &str| {
        if let Some(argv) = required_argv(command) {
            let digest = hash_json(&argv);
            if seen.insert(digest.clone()) {
                commands.push((digest, argv.join(" ")));
            }
            true
        } else {
            false
        }
    };
    for line in objective
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Some((marker, language)) = fence_marker(line) {
            if fence == Some(marker) && language.is_empty() {
                fence = None;
                command_list = false;
            } else if fence.is_none() {
                fence = Some(marker);
                command_list &=
                    matches!(language, "" | "sh" | "bash" | "shell" | "zsh" | "console");
            }
            continue;
        }
        let line = strip_list_marker(line);
        if fence.is_some() {
            if command_list {
                record(line);
            }
        } else if let Some(tail) =
            explicit_instruction(line).or_else(|| trailing_command_list(line))
        {
            command_list = introduces_command_list(tail);
            if !record_bare_test_instruction(tail, &mut record) {
                record_inline_commands(tail, &mut record);
            }
        } else if command_list {
            command_list = record(line);
        }
    }
    commands
}

fn trailing_command_list(line: &str) -> Option<&str> {
    let boundary = line.to_ascii_lowercase().rfind(". after ")? + 2;
    if !line[..boundary].matches('`').count().is_multiple_of(2) {
        return None;
    }
    let tail = explicit_instruction(&line[boundary..])?;
    introduces_command_list(tail).then_some(tail)
}

fn fence_marker(line: &str) -> Option<(&str, &str)> {
    ["```", "~~~"].into_iter().find_map(|marker| {
        line.strip_prefix(marker)
            .map(|language| (marker, language.trim()))
    })
}

fn strip_list_marker(line: &str) -> &str {
    if let Some(text) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return text.trim();
    }
    if let Some((number, text)) = line.split_once(". ") {
        if number.parse::<u32>().is_ok() {
            return text.trim();
        }
    }
    line
}

fn explicit_instruction(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "run:" | "execute:" | "verification commands:"
    ) {
        return Some("commands:");
    }
    let verbs = [
        "run ",
        "rerun ",
        "execute ",
        "verify by running ",
        "test by running ",
    ];
    let start = if lower.starts_with("after ") {
        verbs.iter().find_map(|verb| {
            let (preamble, _) = lower.split_once(&format!(" {verb}"))?;
            let mentions_change = ["edit", "change", "fix", "patch"]
                .iter()
                .any(|word| preamble.contains(word));
            mentions_change.then_some(preamble.len() + 1 + verb.len())
        })
    } else {
        verbs
            .iter()
            .find(|verb| lower.starts_with(**verb))
            .map(|verb| verb.len())
    }?;
    let lower_tail = &lower[start..];
    let prose = lower_tail
        .split('`')
        .step_by(2)
        .collect::<Vec<_>>()
        .join(" ");
    let optional = prose.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
        matches!(
            word,
            "if" | "unless" | "maybe" | "optionally" | "optional" | "not" | "never" | "example"
        )
    });
    (!optional).then_some(line[start..].trim())
}

fn introduces_command_list(tail: &str) -> bool {
    let words: Vec<_> = tail.split(|c: char| !c.is_ascii_alphabetic()).collect();
    let any = |options: &[&str]| {
        words.iter().any(|word| {
            options
                .iter()
                .any(|option| word.eq_ignore_ascii_case(option))
        })
    };
    if tail.ends_with(':') {
        return any(&["checks", "commands", "tests", "following"]);
    }
    any(&["checks", "commands", "tests"]) && any(&["following", "both", "these", "below", "listed"])
}

fn record_bare_test_instruction(tail: &str, mut record: impl FnMut(&str) -> bool) -> bool {
    let command = tail.trim_end_matches('.');
    if TEST_RUNNERS.iter().any(|runner| command == runner.label()) {
        return record(command);
    }
    false
}

fn record_inline_commands(tail: &str, mut record: impl FnMut(&str) -> bool) {
    let mut parts = tail.split('`').skip(1);
    while let (Some(command), Some(_)) = (parts.next(), parts.next()) {
        record(command);
    }
}

fn required_argv(command: &str) -> Option<Vec<&str>> {
    let command = command.trim();
    let command = command
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or(command);
    let command = command.strip_prefix("$ ").unwrap_or(command);
    if command.len() > 240 {
        return None;
    }
    let argv: Vec<_> = command.split_ascii_whitespace().collect();
    if !argv.iter().all(|word| {
        word.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'-' | b'_' | b'.' | b'/' | b'=' | b':' | b',' | b'@')
        })
    }) {
        return None;
    }
    let (program, args) = argv.split_first()?;
    let basename = Path::new(program).file_name().and_then(|s| s.to_str());
    TestRunner::from_command(
        basename,
        &args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
    )?;
    Some(argv)
}

fn final_checks(actions: &[Value]) -> impl Iterator<Item = (&'static str, &str, &str, i64)> {
    last_test_receipts(actions).map(|(_, identity)| identity)
}

type CheckReceipt<'a> = (&'static str, &'a str, &'a str, i64);

fn last_test_receipts(actions: &[Value]) -> impl Iterator<Item = (&Value, CheckReceipt<'_>)> {
    let after_edit = actions.iter().rposition(is_edit).map_or(0, |edit| edit + 1);
    let mut seen = HashSet::new();
    actions[after_edit..]
        .iter()
        .rev()
        .filter(|action| {
            matches!(
                action["tool"].as_str(),
                Some("shell.run" | "repository.test")
            )
        })
        .filter_map(|action| action.get("command_result"))
        .filter_map(|receipt| Some((receipt, check_identity(receipt)?)))
        .filter(move |(_, (_, command, scope, _))| seen.insert((*command, *scope)))
        .filter(|(receipt, (_, _, _, exit_code))| {
            let status = if *exit_code == 0 {
                "test_passed"
            } else {
                "test_failed"
            };
            receipt["timed_out"] == false && receipt[status] == true
        })
}

fn check_identity(result: &Value) -> Option<(&'static str, &str, &str, i64)> {
    let runner = TEST_RUNNERS
        .iter()
        .map(|runner| runner.label())
        .find(|label| result["test_runner"].as_str() == Some(*label))?;
    let command = result["argv_sha256"].as_str()?;
    let scope = result["command_scope_sha256"].as_str()?;
    let exit_code = result["exit_code"].as_i64()?;
    Some((runner, command, scope, exit_code))
}

#[derive(Clone, Copy)]
pub(crate) enum TestRunner {
    Unittest,
    Pytest,
    Cargo,
    Nextest,
    Go,
    Npm,
    Pnpm,
    Yarn,
}

const TEST_RUNNERS: [TestRunner; 8] = [
    TestRunner::Unittest,
    TestRunner::Pytest,
    TestRunner::Cargo,
    TestRunner::Nextest,
    TestRunner::Go,
    TestRunner::Npm,
    TestRunner::Pnpm,
    TestRunner::Yarn,
];

impl TestRunner {
    pub(crate) fn from_command(program: Option<&str>, args: &[String]) -> Option<Self> {
        use TestRunner::*;
        if args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "-h" | "--help"
                    | "--version"
                    | "--list"
                    | "--collect-only"
                    | "--co"
                    | "--setup-only"
            )
        }) {
            return None;
        }
        let words: Vec<_> = args.iter().map(String::as_str).collect();
        match (program?, words.as_slice()) {
            ("python" | "python3", _) if is_unittest_discovery(args) => Some(Unittest),
            ("pytest", _) | ("python" | "python3", ["-m", "pytest", ..]) => Some(Pytest),
            ("cargo", ["test", ..]) => Some(Cargo),
            ("cargo", ["nextest", "run", ..]) => Some(Nextest),
            ("go", ["test", ..]) => Some(Go),
            ("npm", ["test", ..] | ["run", "test", ..]) => Some(Npm),
            ("pnpm", ["test", ..] | ["run", "test", ..]) => Some(Pnpm),
            ("yarn", ["test", ..] | ["run", "test", ..]) => Some(Yarn),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Unittest => "unittest discover",
            Self::Pytest => "pytest",
            Self::Cargo => "cargo test",
            Self::Nextest => "cargo nextest run",
            Self::Go => "go test",
            Self::Npm => "npm test",
            Self::Pnpm => "pnpm test",
            Self::Yarn => "yarn test",
        }
    }

    pub(crate) fn failed(self, outcome: &ShellOutcome) -> bool {
        let Some(code) = outcome.exit_code.filter(|code| (1..126).contains(code)) else {
            return false;
        };
        if outcome.timed_out {
            return false;
        }
        if matches!(self, Self::Pytest) {
            return code == 1;
        }
        output_lines(outcome).any(|line| self.reports_failure(code, line))
    }

    pub(crate) fn passed(self, outcome: &ShellOutcome) -> bool {
        if outcome.timed_out || outcome.exit_code != Some(0) {
            return false;
        }
        let mut lines = output_lines(outcome);
        match self {
            Self::Unittest => unittest_passed(lines),
            _ => lines.any(|line| self.reports_pass(line)),
        }
    }

    fn reports_failure(self, code: i32, line: &str) -> bool {
        match self {
            Self::Unittest => code == 1 && line.starts_with("FAILED ("),
            Self::Cargo => code == 101 && line.starts_with("test result: FAILED."),
            Self::Nextest => {
                line.starts_with("Summary [")
                    && line.contains(" tests run:")
                    && nonzero_count_before(line, "failed")
            }
            Self::Go => code == 1 && line.starts_with("--- FAIL:"),
            Self::Npm | Self::Pnpm | Self::Yarn => {
                ["Test Suites:", "Tests:", "Test Files"]
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
                    && nonzero_count_before(line, "failed")
            }
            Self::Pytest => false,
        }
    }

    fn reports_pass(self, line: &str) -> bool {
        match self {
            Self::Unittest => false,
            Self::Cargo => {
                line.starts_with("test result: ok.") && nonzero_count_before(line, "passed")
            }
            Self::Nextest => {
                line.starts_with("Summary [")
                    && line.contains(" tests run:")
                    && nonzero_count_before(line, "passed")
            }
            Self::Go => line.strip_prefix("ok").is_some_and(|rest| {
                rest.starts_with(char::is_whitespace) && !rest.contains("[no tests to run]")
            }),
            Self::Npm | Self::Pnpm | Self::Yarn => {
                ["Test Suites:", "Tests:", "Test Files"]
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
                    && nonzero_count_before(line, "passed")
            }
            Self::Pytest => {
                let summary = line.trim_matches(['=', ' ']);
                summary.starts_with(|c: char| c.is_ascii_digit())
                    && nonzero_count_before(summary, "passed")
            }
        }
    }
}

fn unittest_passed<'a>(lines: impl Iterator<Item = &'a str>) -> bool {
    let mut total = 0;
    let mut excluded = None;
    for line in lines {
        if let Some(text) = line.strip_prefix("Ran ") {
            let mut words = text.split_whitespace();
            if let (Some(count), Some("test" | "tests"), Some("in")) =
                (words.next(), words.next(), words.next())
            {
                total = count.parse::<u64>().unwrap_or(0);
            }
        }
        if line == "OK" {
            excluded = Some(0);
        }
        if let Some(summary) = line
            .strip_prefix("OK (")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            excluded = unittest_excluded_count(summary);
        }
    }
    excluded.is_some_and(|count| total > count)
}

fn unittest_excluded_count(summary: &str) -> Option<u64> {
    summary.split(", ").try_fold(0u64, |total, entry| {
        let (status, count) = entry.split_once('=')?;
        match status {
            "skipped" | "expected failures" => total.checked_add(count.parse::<u64>().ok()?),
            _ => None,
        }
    })
}

fn output_lines(outcome: &ShellOutcome) -> impl Iterator<Item = &str> {
    outcome
        .salient
        .stdout
        .lines
        .iter()
        .chain(&outcome.salient.stderr.lines)
        .map(|line| line.trim_start())
}

fn nonzero_count_before(line: &str, expected: &str) -> bool {
    let words = line.split_whitespace();
    words.clone().zip(words.skip(1)).any(|(count, label)| {
        label.trim_end_matches([',', ';']) == expected
            && count.parse::<u64>().is_ok_and(|count| count > 0)
    })
}

fn is_unittest_discovery(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str).peekable();
    args.next_if_eq(&"-B");
    if !["-m", "unittest", "discover"]
        .into_iter()
        .all(|want| args.next() == Some(want))
    {
        return false;
    }
    while let Some(option) = args.next() {
        match option {
            "-v" | "--verbose" | "-q" | "--quiet" | "-b" | "--buffer" | "-f" | "--failfast"
            | "-c" | "--catch" | "--locals" => {}
            "-s"
            | "--start-directory"
            | "-p"
            | "--pattern"
            | "-t"
            | "--top-level-directory"
            | "-k" => {
                if !args.next().is_some_and(|value| !value.starts_with('-')) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TASK_COMMANDS: &str = "After your final edits run both commands exactly as written and report their actual results.\n\npython3 -m unittest discover -s tests -v\npython3 -m unittest discover -s integration -v";

    fn requirements(objective: &str) -> RequiredChecks {
        RequiredChecks::from_objective(objective, Path::new("/worktree"))
    }

    fn receipt(command: &str, scope: &str, exit_code: i32, failed: bool) -> Value {
        json!({"tool":"shell.run", "command_result": {
            "test_runner":"unittest discover",
            "argv_sha256":command,
            "command_scope_sha256":scope,
            "exit_code":exit_code,
            "timed_out":false,
            "test_failed":failed,
            "test_passed":exit_code == 0,
        }})
    }

    #[test]
    fn hosted_verification_keeps_only_unresolved_failures_after_the_last_edit() {
        let edit = json!({"tool":"workspace.edit_file", "outcome":"succeeded"});
        let actions = [
            receipt("old", "root", 1, true),
            edit,
            receipt("unit", "root", 1, true),
            receipt("integration", "a", 1, true),
            receipt("unit", "root", 0, false),
            receipt("integration", "b", 0, false),
            json!({"tool":"workspace.edit_file", "outcome":"failed"}),
        ];
        let failures = requirements("").assess(&actions);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].to_string(), "unittest discover exited 1");
    }

    #[test]
    fn hosted_verification_ignores_unobserved_usage_timeout_and_fake_output() {
        let mut timeout = receipt("timed_out", "root", 1, true);
        timeout["command_result"]["timed_out"] = json!(true);
        let checks = [
            receipt("no-tests", "root", 5, false),
            receipt("usage", "root", 2, false),
            timeout,
            json!({"tool":"repository.test", "outcome":"failed"}),
            json!({"tool":"shell.run", "summary":"unittest discover exited 1"}),
        ];
        assert!(requirements("").assess(&checks).is_empty());
    }

    #[test]
    fn hosted_verification_does_not_reuse_a_pass_superseded_by_a_timeout() {
        let command = hash_json(&["cargo", "test"]);
        let scope = hash_json(&(Some("/worktree"), Vec::<(String, String)>::new()));
        let mut passed = receipt(&command, &scope, 0, false);
        passed["command_result"][CANDIDATE_TREE] = json!("tree");
        let mut timeout = receipt(&command, &scope, 1, true);
        timeout["command_result"]["timed_out"] = json!(true);
        timeout["command_result"][CANDIDATE_TREE] = json!("tree");
        let required = requirements("Run cargo test.");
        assert!(required
            .critique_evidence(std::slice::from_ref(&passed), "tree")
            .is_ok());
        assert!(required
            .critique_evidence(&[passed, timeout], "tree")
            .is_err());
    }

    #[test]
    fn hosted_verification_repair_requires_every_original_check_on_the_final_tree() {
        let failures = requirements("").assess(&[
            receipt("unit", "root", 1, true),
            receipt("integration", "root", 1, true),
        ]);
        let unit = receipt("unit", "root", 0, false);
        let integration = receipt("integration", "root", 0, false);
        let edit = json!({"tool":"workspace.write_file", "outcome":"succeeded"});
        let mut empty_suite = integration.clone();
        empty_suite["command_result"]["test_passed"] = json!(false);
        assert!(!verification_repaired(
            &failures,
            &[unit.clone(), empty_suite]
        ));
        assert!(!verification_repaired(
            &failures,
            &[unit.clone(), integration.clone(), edit.clone()]
        ));
        assert!(!verification_repaired(
            &failures,
            &[
                unit.clone(),
                integration.clone(),
                receipt("unit", "root", 1, true)
            ]
        ));
        assert!(verification_repaired(&failures, &[edit, unit, integration]));
    }

    #[test]
    fn hosted_verification_demands_both_exact_benchmark_commands_after_the_last_edit() {
        let requirements = requirements(TASK_COMMANDS);
        let unit = hash_json(&["python3", "-m", "unittest", "discover", "-s", "tests", "-v"]);
        let integration = hash_json(&[
            "python3",
            "-m",
            "unittest",
            "discover",
            "-s",
            "integration",
            "-v",
        ]);
        let scope = hash_json(&(Some("/worktree"), Vec::<(String, String)>::new()));
        let edit = json!({"tool":"git.apply_patch", "outcome":"succeeded"});
        let unit_pass = receipt(&unit, &scope, 0, false);
        let integration_pass = receipt(&integration, &scope, 0, false);
        let stale_failure = receipt(&integration, &scope, 1, true);
        let other_scope = receipt(&integration, "wrong cwd or environment", 0, false);
        let issues =
            requirements.assess(&[stale_failure, edit.clone(), unit_pass.clone(), other_scope]);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].to_string(), "required check `python3 -m unittest discover -s integration -v` has no passing result after the last edit");
        assert!(verification_repaired(
            &issues,
            std::slice::from_ref(&integration_pass)
        ));
        assert!(requirements
            .assess(&[edit.clone(), unit_pass.clone(), integration_pass.clone()])
            .is_empty());
        assert_eq!(
            requirements
                .assess(&[unit_pass, edit, integration_pass])
                .len(),
            1
        );
    }

    #[test]
    fn hosted_verification_extracts_explicit_inline_and_fenced_commands_only() {
        let objective = "The example `cargo test ignored` demonstrates usage.\n\n\
            ```md\nRun both commands:\ncargo test ignored\n```\n\n\
            Run `cargo test --lib` and `pytest -q` after your changes.\n\
            Run `cargo test optional` if desired.\n\
            Do not run `cargo test prohibited`.\n\
            Run the following checks:\n\n```bash\n- npm test\npytest -q && echo done\n```\n\
            cargo test unrelated\n\
            Run cargo test.";
        let expected = ["cargo test --lib", "pytest -q", "npm test", "cargo test"];
        let parsed = explicit_commands(objective);
        assert_eq!(
            parsed
                .iter()
                .map(|(_, command)| command.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn hosted_verification_recognizes_required_commands_after_a_prose_sentence() {
        let objective = format!("Preserve the original tests. {TASK_COMMANDS}");
        assert_eq!(
            explicit_commands(&objective),
            explicit_commands(TASK_COMMANDS)
        );
        let example = format!("The example `Previous sentence. {TASK_COMMANDS}` is optional.");
        assert!(explicit_commands(&example).is_empty());
    }

    #[test]
    fn hosted_verification_classifies_native_failures_only() {
        assert!(TestRunner::Unittest.reports_failure(1, "FAILED (failures=1)"));
        assert!(!TestRunner::Unittest.reports_failure(2, "FAILED (errors=1)"));
        assert!(TestRunner::Cargo.reports_failure(101, "test result: FAILED. 0 passed; 1 failed"));
        assert!(!TestRunner::Cargo.reports_failure(101, "error: could not find `Cargo.toml`"));
        assert!(TestRunner::Npm.reports_failure(1, "Test Suites: 1 failed, 1 total"));
        assert!(!TestRunner::Npm.reports_failure(1, "npm error Missing script: test"));
    }

    #[test]
    fn hosted_verification_requires_a_real_pass_from_python_runners() {
        for lines in [
            ["Ran 0 tests in 0.000s", "OK"],
            ["Ran 2 tests in 0.001s", "OK (skipped=2)"],
            [
                "Ran 2 tests in 0.002s",
                "OK (skipped=1, expected failures=1)",
            ],
            ["Ran 1 test in 0.003s", ""],
        ] {
            assert!(!unittest_passed(lines.into_iter()), "{lines:?}");
        }
        assert!(unittest_passed(["Ran 1 test in 0.003s", "OK"].into_iter()));
        assert!(unittest_passed(
            ["Ran 2 tests in 0.003s", "OK (skipped=1)"].into_iter()
        ));
        assert!(!TestRunner::Pytest.reports_pass("====== 2 skipped, 1 xfailed in 0.08s ======"));
        assert!(!TestRunner::Pytest.reports_pass("====== 1 xfailed in 0.05s ======"));
        assert!(!TestRunner::Pytest.reports_pass(""));
        assert!(TestRunner::Pytest.reports_pass("====== 1 passed, 1 skipped in 0.08s ======"));
    }
}
