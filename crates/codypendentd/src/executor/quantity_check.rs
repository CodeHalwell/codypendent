//! Check unambiguous whole-group counts without asking another model or
//! running a command. Other questions and unconstrained prose pass through.
use super::{acp_failure, AcpRunCompletion, AgentMode, RunDisposition, RunState};
use codypendent_integrations::acp_registry::agent_id_from_coordinate;

pub(super) struct Count {
    total: u128,
    capacity: u128,
}

pub(super) fn prepare(
    mode: AgentMode,
    coordinate: &str,
    task: &str,
    prompt: &mut String,
) -> Option<Count> {
    if mode != AgentMode::Ask
        || !matches!(
            agent_id_from_coordinate(coordinate).as_str(),
            "copilot" | "github-copilot-cli"
        )
    {
        return None;
    }
    prompt.push_str("\n\nCheck the answer against every constraint before replying. For numeric answers, independently check the units, rounding direction and boundary cases. Preserve the exact output format requested. Do not print your checks.");
    let check = Count::parse(task)?;
    prompt.push_str(&format!(
        "\nInteger check: {} divided by {} gives {} complete groups and {} remaining. The minimum count including the last partial group is {}.",
        check.total, check.capacity, check.total / check.capacity, check.total % check.capacity, check.expected()
    ));
    Some(check)
}

impl Count {
    fn expected(&self) -> u128 {
        self.total.div_ceil(self.capacity)
    }

    fn parse(task: &str) -> Option<Self> {
        if task.len() > 1024
            || !task.is_ascii()
            || task.contains(['\n', '\r', '\x60', '/', '=', '%'])
        {
            return None;
        }
        let text = task.to_ascii_lowercase();
        if ![
            "return only",
            "number only",
            "integer only",
            "only the number",
        ]
        .iter()
        .any(|marker| text.contains(marker))
        {
            return None;
        }
        // Only two unsigned whole numbers in the entire request. Never infer
        // counts from decimals, ranges, dates, or compound constraints.
        let words: Vec<_> = text
            .split_ascii_whitespace()
            .map(|w| w.trim_end_matches([',', '.', '?', '!']))
            .collect();
        let numbers: Vec<_> = words
            .iter()
            .enumerate()
            .filter(|(_, w)| w.bytes().any(|b| b.is_ascii_digit()))
            .collect();
        let [(i, total), (j, capacity)] = numbers.as_slice() else {
            return None;
        };
        let total = total.parse::<u128>().ok()?;
        let capacity = capacity.parse::<u128>().ok()?;
        if capacity == 0 || *j != i + 3 || !words[i + 1].bytes().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        let unit = words.get(j + 2)?;
        if words[j + 1] != "per"
            || unit.is_empty()
            || !unit.bytes().all(|c| c.is_ascii_alphabetic())
        {
            return None;
        }
        let group = format!("{unit}s");
        let explicit = words[i + 2] == "capacity"
            && words.get(j + 3..j + 7) == Some(&["count", "all", group.as_str(), "including"][..])
            && matches!(
                words.get(j + 7..j + 9),
                Some(["any" | "a" | "the", "partial"])
            );
        let question = words[i + 2] == "at"
            && *i >= 4
            && words[i - 4..*i] == ["how", "many", group.as_str(), "for"]
            && words
                .get(j + 3)
                .is_some_and(|w| matches!(*w, "give" | "return" | "reply" | "answer"));
        if !(explicit || question)
            || words.iter().any(|w| {
                matches!(
                    *w,
                    "not"
                        | "instead"
                        | "ignore"
                        | "exclude"
                        | "excluding"
                        | "except"
                        | "subtract"
                        | "additional"
                        | "extra"
                        | "already"
                        | "leftover"
                        | "full"
                        | "unused"
                        | "remaining"
                )
            })
        {
            return None;
        }
        Some(Self { total, capacity })
    }

    pub(super) fn verify(&self, completion: &mut AcpRunCompletion, text: &str) {
        if completion.state != RunState::Completed {
            return;
        }
        // A bare integer or a single labelled integer. A response with
        // multiple quantities is not a machine-verifiable count.
        let answer = text.trim();
        let digits = answer
            .trim_start_matches(|c: char| c.is_ascii_alphabetic() || matches!(c, '-' | '_' | ':'));
        if answer.starts_with('-')
            || digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return;
        }
        if digits.parse::<u128>().ok() != Some(self.expected()) {
            let reason = format!(
                "Answer failed the capacity check. The minimum count for {} at {} per group is {}.",
                self.total,
                self.capacity,
                self.expected()
            );
            completion.state = RunState::Failed;
            completion.summary = Some(reason.clone());
            completion.disposition = RunDisposition::Failed {
                error: Some(acp_failure("acp.incorrect-count", &reason, true, None)),
                reason,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_checks_partial_full_empty_and_large_groups() {
        for (n, k, expected) in [
            (68, 7, 10),
            (0, 7, 0),
            (9, 9, 1),
            (1, 31, 1),
            (u128::MAX, 2, 1_u128 << 127),
        ] {
            let task = format!("With {n} items, capacity {k} per bin, count all bins including any partial load. Return only the integer.");
            assert_eq!(Count::parse(&task).unwrap().expected(), expected);
        }
        let task = "How many vans for 17 parcels at 4 per van? Give the number only.";
        assert_eq!(Count::parse(task).unwrap().expected(), 5);
        let mut prompt = String::new();
        assert!(prepare(AgentMode::Build, "copilot#auto", task, &mut prompt).is_none());
        assert!(prepare(AgentMode::Ask, "codex-acp", task, &mut prompt).is_none());
        assert!(prompt.is_empty());
        let check = prepare(AgentMode::Ask, "copilot#auto", task, &mut prompt).unwrap();
        assert!(prompt.contains("4 complete groups and 1 remaining"));
        for (answer, state) in [
            ("4", RunState::Failed),
            ("COUNT-4", RunState::Failed),
            ("5", RunState::Completed),
            ("COUNT-5", RunState::Completed),
        ] {
            let mut completion = AcpRunCompletion {
                state: RunState::Completed,
                disposition: RunDisposition::Completed {
                    summary: Some(answer.into()),
                },
                summary: Some(answer.into()),
                changed_files: vec![],
            };
            check.verify(&mut completion, answer);
            assert_eq!(completion.state, state);
        }
    }

    #[test]
    fn does_not_guess_for_ambiguous_questions() {
        for task in [
            "How many vans for 10 items at 0 per van? Give the number only.",
            "How many vans for -5 items at 4 per van? Give the number only.",
            "How many vans for 6.5 items at 4 per van? Give the number only.",
            "How many vans for 12 items at 5 per van if 3 are broken? Give the number only.",
            "How many full vans for 12 items at 5 per van? Give the number only.",
            "How many vans for 12 items at 5 per van? Explain.",
            "How many vans for 12 items at 5 per van? Return only the remaining capacity.",
        ] {
            assert!(Count::parse(task).is_none(), "{task}");
        }
    }
}
