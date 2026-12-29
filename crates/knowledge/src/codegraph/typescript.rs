use tree_sitter::{Node, Parser, Tree};

fn type_import(root: Node<'_>, source: &str, start: usize) -> Option<usize> {
    let query = root.named_descendant_for_byte_range(start, start + "typeof".len())?;
    let binary = query.parent()?;
    if query.kind() != "unary_expression"
        || binary.kind() != "binary_expression"
        || binary.child_by_field_name("operator")?.kind() != "<"
        || binary.child_by_field_name("right")? != query
    {
        return None;
    }
    let mut tail = source.get(query.end_byte()..)?;
    for token in ['>', '(', ')'] {
        tail = tail.trim_start().strip_prefix(token)?;
    }
    let call = query.child_by_field_name("argument")?;
    let function = call.child_by_field_name("function")?;
    let args = call.child_by_field_name("arguments")?;
    (function.kind() == "import"
        && !call.has_error()
        && args.named_child_count() == 1
        && args.named_child(0)?.kind() == "string")
        .then_some(function.start_byte())
}

// Disambiguate f<typeof import("m")>() from a comparison without shifting source offsets.
pub(super) fn retry(parser: &mut Parser, source: &str, tree: &Tree) -> Option<Tree> {
    let root = tree.root_node();
    let mut input = None;
    for (start, _) in source.match_indices("typeof") {
        if let Some(byte) = type_import(root, source, start) {
            input.get_or_insert_with(|| source.as_bytes().to_vec())[byte] = b'I';
        }
    }
    let parsed = parser.parse(input?, None)?;
    (!parsed.root_node().has_error()).then_some(parsed)
}
