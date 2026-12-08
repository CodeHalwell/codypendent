use std::collections::BTreeSet;
use std::fmt::Write;

const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
];

fn number(token: &str) -> Option<u64> {
    let token = token.trim_end_matches([',', '.', ':', ';']);
    if !token.is_empty() && token.bytes().all(|c| c.is_ascii_digit()) {
        return token.parse::<u32>().ok().map(u64::from);
    }
    NUMBER_WORDS
        .iter()
        .position(|&word| word == token)
        .map(|i| i as u64)
}

fn sizes(n: u64) -> Vec<u64> {
    if n <= 8 {
        return (0..=n + 1).collect();
    }
    vec![0, 1, n - 1, n, n + 1]
}

pub(super) fn append(guide: &mut String, objective: &str) {
    let words: Vec<_> = objective
        .split_whitespace()
        .take(4096)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut seen = BTreeSet::new();
    for (i, word) in words.iter().enumerate() {
        let (relation, mut j) = match (word.as_str(), words.get(i + 1).map(String::as_str)) {
            ("exactly", _) => ("exactly", i + 1),
            ("at", Some("most")) => ("at most", i + 2),
            ("at", Some("least")) => ("at least", i + 2),
            _ => continue,
        };
        if words.get(j).is_some_and(|w| w == "the") {
            j += 1;
        }
        let Some(n) = words.get(j).and_then(|w| number(w)) else {
            continue;
        };
        if !seen.insert((relation, n)) {
            continue;
        }
        if seen.len() == 1 {
            guide.push_str(
                "\n\nContract boundary matrix (candidate input sizes derived from the request):",
            );
        }
        let _ = write!(guide, "\n- {relation} {n}: {:?}", sizes(n));
        if seen.len() == 6 {
            break;
        }
    }
    if !seen.is_empty() {
        guide.push_str("\nApply these sizes to each matching product rule at the public entry point where input is transformed. When regression tests are requested, use a small table-driven test: vary just that dimension and assert the observable result for every size, with expectations derived from the contract. Where every input has a specified outcome, reconcile the total. Treat limits on your own actions as instructions and honour them.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_distinct_small_and_large_partitions_from_the_request() {
        let mut guide = String::new();
        append(
            &mut guide,
            "Use exactly the three replicas and AT MOST 18 retries. Enforce exactly 3 replicas.",
        );
        assert_eq!(guide.matches("exactly 3: [0, 1, 2, 3, 4]").count(), 1);
        assert!(guide.contains("at most 18: [0, 1, 17, 18, 19]"));
        assert!(!guide.contains("replicas"));
        assert!(sizes(0) == [0, 1]);
    }

    #[test]
    fn skips_fractional_negative_and_non_numeric_bounds() {
        let mut guide = String::new();
        append(
            &mut guide,
            "Use exactly -2, at most 1.5, at least 3..4 and exactly someone else's wording.",
        );
        assert!(guide.is_empty());
    }
}
