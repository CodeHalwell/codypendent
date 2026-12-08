//! Small first-party procedures selected at run start. They add text only.
//! Imported skills and repository content keep their existing trust boundaries.

use codypendent_protocol::AgentMode;
use codypendent_routing::TaskClass;
use std::path::Path;

mod boundaries;

const NAVIGATE: &str = "Project navigation: Start layout questions with the graph overview. For a named file, inspect its relationships. A resolved import location gives both the source citation (at) and the implementation_file. Quote the requested path and file:line exactly from these fields. Finish once the evidence answers the question.";
const REPAIR: &str = "Code repair: Inspect the actual implementation and existing tests. If a regression test is requested, add one that fails on the old behaviour. Derive expected results from the user's contract before reading them back from the implementation. For each acceptance rule, consider its smallest possible input and its nearest counterexample. Check whether any earlier transformation or early return prevents that input from reaching the rule. Preserve assertions unless the requested behaviour changes them.";
const VERIFY: &str = "Test verification: Respect any limits on running checks. When tests are requested, run the requested command after the last relevant edit and read its exit status and test count. Report failures, zero tests or unavailable checks accurately. Reuse a completed result while its inputs are unchanged.";

/// Accept a single literal file spelling. Omit the hint if any other token
/// could name a file. This deliberately does no filesystem lookup.
fn named_source(objective: &str) -> Option<&str> {
    if objective.len() > 8192 {
        return None;
    }
    let mut found = None;
    for word in objective.split_whitespace() {
        let word = word.trim_end_matches([',', '.', ':', ';', '!', '?']);
        let path = [('`', '`'), ('"', '"'), ('\'', '\''), ('(', ')')]
            .iter()
            .find_map(|&(left, right)| word.strip_prefix(left)?.strip_suffix(right))
            .unwrap_or(word);
        if path == "graph.project" || !path.contains(['.', '/', '\\']) {
            continue;
        }
        let relative = path.strip_prefix("./").unwrap_or(path);
        if path.len() > 240
            || !relative
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
            || relative
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || codypendent_knowledge::language_for(Path::new(path)).is_none()
            || found.is_some_and(|previous| previous != path)
        {
            return None;
        }
        found = Some(path);
    }
    found
}

pub(super) fn append(
    guide: &mut String,
    mode: AgentMode,
    objective: &str,
    class: TaskClass,
    names: &[String],
) -> crate::model_feedback::SkillContext {
    let has_tool = |choices: &[&str]| names.iter().any(|name| choices.contains(&name.as_str()));
    let has_word = |choices: &[&str]| {
        objective.split(|c: char| !c.is_alphanumeric()).any(|word| {
            choices
                .iter()
                .any(|choice| word.eq_ignore_ascii_case(choice))
        })
    };
    let repair = mode == AgentMode::Build
        && (matches!(
            class,
            TaskClass::SmallBugFix
                | TaskClass::FailingTestDiagnosis
                | TaskClass::CiDiagnosis
                | TaskClass::RegressionTestAddition
                | TaskClass::SafeRefactor
        ) || has_word(&["fix", "repair", "implement", "refactor"]))
        && has_tool(&[
            "workspace.edit_file",
            "workspace.write_file",
            "git.apply_patch",
        ]);
    let verify = matches!(mode, AgentMode::Build | AgentMode::Review)
        && has_tool(&["shell.run", "shell.exec", "repository.test"])
        && (repair || has_word(&["test", "tests", "pytest", "unittest", "verify"]));
    let relationship_question = has_word(&[
        "import",
        "imports",
        "imported",
        "relationship",
        "relationships",
    ]);
    let navigate = !repair
        && has_tool(&["graph.project"])
        && (relationship_question
            || has_word(&[
                "layout",
                "codebase",
                "architecture",
                "graph",
                "checkout",
                "dependencies",
                "entrypoint",
                "manifest",
                "manifests",
            ]));
    for (selected, procedure) in [(navigate, NAVIGATE), (repair, REPAIR), (verify, VERIFY)] {
        if selected {
            guide.push_str("\n\n");
            guide.push_str(procedure);
        }
    }
    if repair && verify {
        boundaries::append(guide, objective);
    }
    if navigate && relationship_question {
        if let Some(path) = named_source(objective) {
            let args = serde_json::json!({"view": "relationships", "path": path});
            guide.push_str("\nCandidate arguments from the file named in the request: ");
            guide.push_str(&args.to_string());
        }
    }
    crate::model_feedback::SkillContext {
        navigation: navigate,
        verification: verify,
        tools: !names.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected(mode: AgentMode, objective: &str, class: TaskClass, tools: &[&str]) -> String {
        let names = tools
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let mut text = String::new();
        append(&mut text, mode, objective, class, &names);
        text
    }

    #[test]
    fn navigation_uses_only_advertised_graph_and_ignores_unrelated_substrings() {
        let tools = &["graph.project"];
        for objective in [
            "Map the checkout layout",
            "Trace the module IMPORT",
            "Use graph.project",
        ] {
            assert_eq!(
                selected(AgentMode::Explore, objective, TaskClass::General, tools).trim(),
                NAVIGATE
            );
        }
        assert!(selected(
            AgentMode::Explore,
            "What is important?",
            TaskClass::General,
            tools
        )
        .is_empty());
        assert!(selected(
            AgentMode::Explore,
            "Map the checkout",
            TaskClass::General,
            &[]
        )
        .is_empty());
    }

    #[test]
    fn import_hint_preserves_the_requested_file_as_json() {
        let prompt = "Using graph.project, inspect relationships for `lib/a-b.ts`. Which implementation does lib/a-b.ts import?";
        let guide = selected(
            AgentMode::Explore,
            prompt,
            TaskClass::General,
            &["graph.project"],
        );
        let (_, args) = guide.rsplit_once("request: ").unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(args).unwrap(),
            serde_json::json!({"view": "relationships", "path": "lib/a-b.ts"})
        );
        assert!(guide.contains("file:line"));
        assert_eq!(
            named_source("Trace the imports of 'entry.rs'."),
            Some("entry.rs")
        );
        assert_eq!(
            named_source("Inspect (./pkg/source.py)?"),
            Some("./pkg/source.py")
        );
    }

    #[test]
    fn ambiguous_or_untrusted_path_text_cannot_enter_the_hint() {
        for prompt in [
            "Show the imports",
            "Inspect two.py and one.py",
            "Inspect sample.rs and README.md",
            "Inspect /tmp/a.ts",
            "Inspect https://example.com/sample.ts",
            "Inspect ../outer/test.py",
            "Inspect pkg/../test.py",
            "Inspect C:\\tmp\\test.rs",
            "Inspect `pkg/a file.rs`",
            "Inspect $ROOT/test.py",
            "Inspect pkg//test.py",
            "Inspect data.csv",
            "Inspect --path=tests/test.ts",
            "Inspect `{{outside}}.ts`",
            "Inspect file.rs#fragment",
        ] {
            assert_eq!(named_source(prompt), None, "{prompt}");
        }
        assert_eq!(named_source(&format!("{}.py", "a".repeat(241))), None);
        assert_eq!(
            named_source(&format!("{} x.rs", "word ".repeat(1700))),
            None
        );
        for (objective, tools) in [
            (
                "Map checkout layout around lib/main.rs",
                &["graph.project"][..],
            ),
            ("Show imports for lib/main.rs", &[][..]),
        ] {
            let guide = selected(AgentMode::Explore, objective, TaskClass::General, tools);
            assert!(!guide.contains("Candidate arguments"), "{guide}");
        }
    }

    #[test]
    fn repair_and_verification_follow_mode_and_current_capabilities() {
        let tools = &["graph.project", "workspace.edit_file", "shell.run"];
        let class = TaskClass::SmallBugFix;
        let build = selected(AgentMode::Build, "Fix the test", class, tools);
        assert!(build.contains(REPAIR) && build.contains(VERIFY) && !build.contains(NAVIGATE));
        assert!(build.contains("fails on the old behaviour"));
        let generic = selected(
            AgentMode::Build,
            "Repair the scheduler and add regression tests",
            TaskClass::General,
            tools,
        );
        assert!(generic.contains("nearest counterexample") && generic.contains(VERIFY));
        let review = selected(AgentMode::Review, "Verify the patch", class, tools);
        assert_eq!(review.trim(), VERIFY);
        assert!(selected(AgentMode::Ask, "Fix the test", class, tools).is_empty());
        assert_eq!(
            selected(
                AgentMode::Build,
                "Fix the test",
                class,
                &["git.apply_patch"]
            )
            .trim(),
            REPAIR
        );
    }
}
