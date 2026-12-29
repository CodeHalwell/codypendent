pub(super) fn combined_suite(command: &str, suite: &str) -> bool {
    let python = suite
        .strip_prefix("python3 ")
        .or_else(|| suite.strip_prefix("python "));
    let Some(args) = python else { return false };
    if !matches!(
        args.strip_prefix("-B ").unwrap_or(args),
        "-m unittest" | "-m unittest -v"
    ) || command.contains(['\r', '\0'])
    {
        return false;
    }
    let command = command.strip_suffix('\n').unwrap_or(command);
    let direct = command.strip_suffix(" 2>&1 | tail -20");
    let candidate = direct.unwrap_or(command);
    if candidate == suite {
        return direct.is_some();
    }
    heredoc_suite(candidate) == Some(suite)
}

fn heredoc_suite(script: &str) -> Option<&str> {
    let mut lines = script.lines();
    let header = lines.next()?.strip_prefix("cat >")?.trim_start_matches(' ');
    let (path, quoted) = header.split_once(" <<")?;
    let marker = quoted.strip_prefix('\'')?.strip_suffix('\'')?;
    if marker.is_empty()
        || !marker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !path.ends_with(".py")
        || !path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    {
        return None;
    }
    lines.find(|line| *line == marker)?;
    let suite = lines.next()?;
    lines.next().is_none().then_some(suite)
}

fn positive(value: &str) -> Option<u64> {
    if value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn tests_run(line: &str) -> Option<u64> {
    let (number, rest) = line.strip_prefix("Ran ")?.split_once(' ')?;
    let total = positive(number)?;
    let prefix = if total == 1 { "test in " } else { "tests in " };
    let (seconds, fraction) = rest
        .strip_prefix(prefix)?
        .strip_suffix('s')?
        .split_once('.')?;
    (!seconds.is_empty()
        && fraction.len() == 3
        && seconds
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit()))
    .then_some(total)
}

fn failures(summary: &str) -> Option<u64> {
    let counts = summary.strip_prefix("FAILED (")?.strip_suffix(')')?;
    if let Some((first, second)) = counts.split_once(", ") {
        return positive(first.strip_prefix("failures=")?)?
            .checked_add(positive(second.strip_prefix("errors=")?)?);
    }
    positive(
        counts
            .strip_prefix("failures=")
            .or_else(|| counts.strip_prefix("errors="))?,
    )
}

pub(super) fn unittest_outcome(output: &str) -> Option<bool> {
    let mut lines = output.lines().rev();
    let summary = lines.next()?;
    if !lines.next()?.is_empty() {
        return None;
    }
    let total = tests_run(lines.next()?)?;
    if lines.any(|line| {
        line.starts_with("Ran ") || line.starts_with("FAILED") || line.starts_with("OK")
    }) {
        return None;
    }
    if summary == "OK" {
        Some(true)
    } else {
        (failures(summary)? <= total).then_some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUITE: &str = "python3 -B -m unittest -v";
    const PIPE: &str = "2>&1 | tail -20";
    const SCRIPT: &str = "cat > scheduler.py <<'EOF'\nprint('hello')\nEOF\n";

    #[test]
    fn combined_suite_only_recognises_the_command_after_the_first_quoted_terminator() {
        for suite in [SUITE, "python -m unittest", "python3 -m unittest -v"] {
            assert!(combined_suite(&format!("{SCRIPT}{suite}"), suite));
            assert!(combined_suite(&format!("{SCRIPT}{suite} {PIPE}\n"), suite));
            assert!(combined_suite(&format!("{suite} {PIPE}"), suite));
            assert!(!combined_suite(suite, suite));
        }
        for bad in [
            format!("cat > a.py <<'EOF'\n{SUITE}\nEOF"),
            format!("{SCRIPT}echo extra\nEOF\n{SUITE}"),
            format!("{SCRIPT}{SUITE} && echo ok"),
            format!("{SCRIPT}{SUITE} {PIPE}\necho ok"),
            format!("cat > a.py <<EOF\nfoo\nEOF\n{SUITE}"),
            format!("cat > ../a.py <<'EOF'\nfoo\nEOF\n{SUITE}"),
            format!("cat > a.py;evil <<'EOF'\nfoo\nEOF\n{SUITE}"),
            format!("echo {SUITE} {PIPE}"),
            format!("{SUITE} | true"),
            format!("{SUITE} {PIPE}; true"),
        ] {
            assert!(!combined_suite(&bad, SUITE));
        }
        for bad in ["cargo test", "python3 -m unittest; true", "python3 -c pass"] {
            assert!(!combined_suite(&format!("{SCRIPT}{bad}"), bad));
        }
    }

    #[test]
    fn unittest_outcome_requires_one_unambiguous_terminal_summary() {
        let ran = "Ran 7 tests in 0.005s\n\n";
        assert_eq!(
            unittest_outcome(&format!("test_a ... ok\n{ran}OK\n")),
            Some(true)
        );
        assert_eq!(
            unittest_outcome("Ran 1 test in 1.000s\r\n\r\nOK"),
            Some(true)
        );
        for failed in ["failures=2", "errors=1", "failures=1, errors=2"] {
            assert_eq!(
                unittest_outcome(&format!("{ran}FAILED ({failed})\n")),
                Some(false)
            );
        }
        for bad in [
            "OK (skipped=1)",
            "OK\nextra",
            "FAILED",
            "FAILED (failures=0)",
            "FAILED (failures=8)",
            "FAILED (failures=1, skipped=1)",
            "FAILED (failures=1, failures=1)",
        ] {
            assert_eq!(unittest_outcome(&format!("{ran}{bad}")), None);
        }
        for bad in [
            "Ran 0 tests in 0.001s\n\nOK",
            "Ran 2 tests in NaNs\n\nOK",
            "Ran 1 tests in 0.001s\n\nOK",
            "Ran 1 test in 0.001s\nOK",
            "OK",
        ] {
            assert_eq!(unittest_outcome(bad), None);
        }
        assert_eq!(
            unittest_outcome(&format!("{ran}FAILED (errors=1)\n{ran}OK")),
            None
        );
    }
}
