use serde_json::Value;

pub(crate) struct DiscardReview {
    pending: bool,
}

impl DiscardReview {
    pub(crate) fn new(enabled: bool) -> Self {
        Self { pending: enabled }
    }

    pub(crate) fn candidate(&self, tool: &str, args: &Value) -> Option<usize> {
        if !self.pending {
            return None;
        }
        match tool {
            "workspace.write_file" => find(args["content"].as_str()?, false),
            "workspace.edit_file" => args["edits"]
                .as_array()?
                .iter()
                .find_map(|edit| find(edit["replace"].as_str()?, false)),
            "git.apply_patch" => find(args["patch"].as_str()?, true),
            _ => None,
        }
    }

    pub(crate) fn after_write(&mut self, line: usize, action: &Value) -> Option<String> {
        if !self.pending || !super::is_edit(action) {
            return None;
        }
        self.pending = false;
        Some(format!(
            "Input-accounting review: near line {line} of the submitted source, replacement or patch, a conditional can advance to the next item without recording an outcome. Trace an input taking that branch from the public producer to the consumer. What clause authorises the omission? Check the contract independently of comments, seed behaviour and newly written tests. Where every logical input must receive an outcome, write a property test that constructs the intended items first, feeds them through the standard encoder or producer, and reconciles observed outcomes with the original item count. Vary each item's shape inside a valid container. Use the contract to decide whether the branch is correct and honour the user's limits on tests."
        ))
    }
}

fn find(source: &str, patch: bool) -> Option<usize> {
    let mut guard = None;
    for (index, raw) in source.lines().take(32_768).enumerate() {
        let (text, added) = match (patch, raw.as_bytes().first()) {
            (false, _) => (raw, true),
            (true, Some(b'+')) => (&raw[1..], true),
            (true, Some(b' ')) => (&raw[1..], false),
            _ => {
                guard = None;
                continue;
            }
        };
        let line = text.split('#').next()?.split("//").next()?.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((location, changed)) = guard {
            if (added || changed) && matches!(line, "continue" | "continue;") {
                return Some(location);
            }
        }
        let conditional = line.starts_with("if ") || line.starts_with("if(");
        if added && conditional && (line.ends_with(": continue") || line.ends_with("{ continue; }"))
        {
            return Some(index + 1);
        }
        guard = (conditional && line.ends_with([':', '{', ')'])).then_some((index + 1, added));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requires_a_bare_branch_in_the_proposed_content() {
        assert_eq!(
            find(
                "for job in jobs:\n    if expired(job): # stale\n        continue",
                false
            ),
            Some(2)
        );
        assert_eq!(find(" if (!ready) {\n+  continue;\n }", true), Some(1));
        assert_eq!(find(" if (!ready) {\n   continue;\n }", true), None);
        assert_eq!(find("-if stale:\n-  continue\n+send(job)", true), None);
        assert_eq!(
            find("if expired(job):\n  skipped += 1\n  continue", false),
            None
        );
    }

    #[test]
    fn activates_only_after_a_successful_edit_and_only_once() {
        let write = json!({"content":"if old: continue"});
        let mut review = DiscardReview::new(true);
        assert!(DiscardReview::new(false)
            .candidate("workspace.write_file", &write)
            .is_none());
        let location = review.candidate("workspace.write_file", &write).unwrap();
        let action = json!({"tool":"workspace.write_file", "outcome":"succeeded"});
        assert!(review
            .after_write(location, &json!({"outcome":"failed"}))
            .is_none());
        assert!(review.after_write(location, &action).is_some());
        assert!(review.candidate("workspace.write_file", &write).is_none());
    }
}
