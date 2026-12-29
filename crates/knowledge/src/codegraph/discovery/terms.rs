use std::collections::BTreeSet;

const INTENTS: &[&str] = &[
    "auth authentication authenticate login signin credential credentials authorize",
    "refresh renewal renew rotate rotation",
    "credential credentials token tokens",
    "logout signout revoke invalidate",
    "password passphrase secret",
    "cache caching memoize memoization cached",
    "retry retries backoff reconnect retrying",
    "failure failing fail failed error errors exception exceptions",
    "config configuration settings preferences options",
    "persist storage store save saved write writes persistence",
    "delete remove discard unlink deletion",
    "restore restored restores recover recovered recovering recovery undo revert rollback",
    "unsaved dirty draft drafts buffer buffers",
    "merge conflict conflicts conflicting overlap overlaps resolution",
    "commit git staged unstaged diff branch checkout",
    "switch switching handoff transfer resume attach",
    "queries query sql sqlite database",
    "execute executing execution executed run running ran",
    "hide hides hidden visibility visible",
    "terminal tui shell pty console",
    "load read fetch retrieve",
    "route routing router endpoint handler dispatch",
    "parse parsing decode deserialize deserialization",
    "serialize encode serialization",
    "search find lookup retrieval query matching",
    "session sessions chats conversation conversations",
    "completion autocomplete suggestion suggestions prediction",
    "graph relationships dependencies edges nodes",
    "semantic embeddings embedding vectors vector similarity",
    "payments payment charge billing invoice",
    "validation validate verify check",
    "build compile compilation compiler",
    "test tests testing spec specs",
    "database sql sqlite db",
    "editor edit editing",
    "timeout deadline expiry expiration expired",
    "encrypt encryption decrypt decryption",
    "network http request requests response",
    "async background worker queue tasks job",
    "render drawing display paint draw",
    "permission permissions policy approval approvals approve approved",
    "format formatting formatter rangeformatting",
    "select selected selection selections range",
];
fn ignore(s: &str) -> bool {
    matches!(
        s,
        "the"
            | "and"
            | "that"
            | "how"
            | "where"
            | "when"
            | "does"
            | "are"
            | "for"
            | "from"
            | "our"
            | "this"
            | "with"
            | "which"
            | "what"
            | "can"
            | "into"
            | "who"
            | "through"
            | "why"
            | "code"
            | "file"
            | "files"
            | "function"
            | "functions"
            | "symbol"
            | "symbols"
            | "pub"
            | "const"
            | "let"
            | "self"
            | "def"
            | "return"
            | "asyncfn"
            | "class"
            | "src"
            | "impl"
            | "string"
            | "use"
            | "should"
            | "have"
            | "there"
            | "get"
            | "set"
            | "was"
            | "has"
            | "using"
            | "work"
            | "would"
            | "could"
            | "about"
            | "its"
    )
}

pub(super) fn words(text: &str) -> BTreeSet<String> {
    let mut word = String::new();
    let mut out = BTreeSet::new();
    let mut chars = text.chars().chain([' ']).peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        let camel = c.is_uppercase()
            && (previous.is_lowercase()
                || previous.is_uppercase() && chars.peek().is_some_and(|n| n.is_lowercase()));
        if !c.is_alphanumeric() || camel {
            if (2..=64).contains(&word.len()) && !ignore(&word) {
                out.insert(std::mem::take(&mut word));
            }
            word.clear();
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
        previous = c;
        if out.len() == 96 {
            break;
        }
    }
    out
}

pub(super) fn query_terms(text: &str) -> BTreeSet<String> {
    let mut words = words(text);
    let generic = [
        "app",
        "application",
        "project",
        "codebase",
        "do",
        "is",
        "it",
        "we",
        "my",
        "to",
        "in",
        "of",
        "on",
        "or",
        "an",
        "be",
        "as",
        "by",
        "at",
    ];
    let specific = words
        .iter()
        .filter(|word| !generic.contains(&word.as_str()))
        .count();
    if specific >= 2 {
        words.retain(|word| !generic.contains(&word.as_str()));
    }
    words
}

pub(super) fn concepts(words: &BTreeSet<String>) -> Vec<BTreeSet<String>> {
    words
        .iter()
        .map(|word| {
            let mut group = BTreeSet::from([word.clone()]);
            group.extend(expand(&group));
            group
        })
        .collect()
}
pub(super) fn expand(terms: &BTreeSet<String>) -> BTreeSet<String> {
    let mut more = BTreeSet::new();
    for group in INTENTS {
        if group.split_whitespace().any(|t| terms.contains(t)) {
            more.extend(
                group
                    .split_whitespace()
                    .filter(|t| !terms.contains(*t))
                    .map(String::from),
            );
        }
    }
    more
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokenises_acronyms_snake_and_camel_names() {
        assert_eq!(
            words("readHTTPResponse_from_API"),
            words("api read http response")
        );
        assert_eq!(words("überStraße"), words("über straße"));
    }
}
