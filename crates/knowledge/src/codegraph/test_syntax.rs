use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use tree_sitter::{Node, Parser};

use super::Language;

pub fn python_test_fingerprints(source: &str) -> Option<BTreeMap<String, Vec<[u8; 32]>>> {
    let mut parser = Parser::new();
    parser.set_language(&Language::Python.grammar()).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut tests = BTreeMap::new();
    collect_tests(root, source, "", &Sha256::new(), &mut tests);
    Some(tests)
}

fn collect_tests(
    scope: Node<'_>,
    source: &str,
    prefix: &str,
    context: &Sha256,
    tests: &mut BTreeMap<String, Vec<[u8; 32]>>,
) {
    for item in scope.named_children(&mut scope.walk()) {
        let definition = item.child_by_field_name("definition").unwrap_or(item);
        let Some(name) = definition.child_by_field_name("name") else {
            continue;
        };
        let name = &source[name.byte_range()];
        let mut digest = context.clone();
        match definition.kind() {
            "class_definition" => {
                if let Some(body) = definition.child_by_field_name("body") {
                    hash_syntax(item, source, &mut digest, Some(body));
                    collect_tests(body, source, &format!("{prefix}{name}."), &digest, tests);
                }
            }
            "function_definition" if protected_name(name) => {
                hash_syntax(item, source, &mut digest, None);
                tests
                    .entry(format!("{prefix}{name}"))
                    .or_default()
                    .push(digest.finalize().into());
            }
            _ => {}
        }
    }
}

fn protected_name(name: &str) -> bool {
    name.starts_with("test")
        || matches!(
            name,
            "setUp"
                | "tearDown"
                | "setUpClass"
                | "tearDownClass"
                | "setUpModule"
                | "tearDownModule"
        )
}

fn hash_syntax(node: Node<'_>, source: &str, digest: &mut Sha256, omit: Option<Node<'_>>) {
    if omit == Some(node) || matches!(node.kind(), "comment" | "line_continuation") {
        return;
    }
    digest.update(node.kind().as_bytes());
    digest.update([0]);
    if node.child_count() == 0 {
        digest.update(&source.as_bytes()[node.byte_range()]);
    } else {
        for child in node.children(&mut node.walk()) {
            hash_syntax(child, source, digest, omit);
        }
    }
    digest.update([0xff]);
}
