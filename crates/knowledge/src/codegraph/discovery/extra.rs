use super::{declaration, finish, Call, Declaration, File, Imports};
use tree_sitter::{Language, Node, Parser};

pub(super) fn grammar(extension: &str) -> Option<Language> {
    Some(match extension {
        "go" => tree_sitter_go::LANGUAGE.into(),
        "java" => tree_sitter_java::LANGUAGE.into(),
        "cs" => tree_sitter_c_sharp::LANGUAGE.into(),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => tree_sitter_cpp::LANGUAGE.into(),
        "c" | "h" => tree_sitter_c::LANGUAGE.into(),
        "rb" => tree_sitter_ruby::LANGUAGE.into(),
        "php" => tree_sitter_php::LANGUAGE_PHP.into(),
        _ => return None,
    })
}

fn category(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "function_definition" | "function_declaration" | "local_function_statement" => "function",
        "method_declaration" | "method" | "singleton_method" | "constructor_declaration" => {
            "method"
        }
        "class_declaration" | "class_specifier" | "class" | "record_declaration" => "class",
        "interface_declaration"
        | "struct_declaration"
        | "struct_specifier"
        | "enum_declaration"
        | "type_spec"
        | "module" => "type",
        _ => return None,
    })
}

fn identifier<'a>(node: Node<'_>, source: &'a str) -> Option<&'a str> {
    let mut name = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("declarator"))?;
    while let Some(inner) = name.child_by_field_name("declarator") {
        name = inner;
    }
    let text = name.utf8_text(source.as_bytes()).ok()?;
    (!text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)).then_some(text)
}

#[derive(Default)]
struct Outline {
    declarations: Vec<Declaration>,
    calls: Vec<Call>,
}

impl Outline {
    fn call(&mut self, node: Node<'_>, source: &str, caller: &str) {
        let field = match node.kind() {
            "call_expression" | "function_call_expression" => "function",
            "method_invocation" | "invocation_expression"
                if node.child_by_field_name("object").is_none() =>
            {
                "name"
            }
            "call" if node.child_by_field_name("receiver").is_none() => "method",
            _ => return,
        };
        let Some(target) = node
            .child_by_field_name(field)
            .or_else(|| node.child_by_field_name("function"))
        else {
            return;
        };
        if !matches!(target.kind(), "identifier" | "name") {
            return;
        }
        if let Ok(name) = target.utf8_text(source.as_bytes()) {
            self.calls.push(Call {
                from: caller.to_owned(),
                to: name.to_owned(),
                line: Some(target.start_position().row + 1),
                internal: true,
            });
        }
    }
}

pub(super) fn parse(path: &str, source: &str, language: Language) -> Option<File> {
    let mut parser = Parser::new();
    parser.set_language(&language).ok()?;
    let tree = parser.parse(source, None)?;
    let mut outline = Outline::default();
    let mut stack = vec![(tree.root_node(), None)];
    while let Some((node, mut caller)) = stack.pop() {
        if let Some((kind, name)) = category(node.kind()).zip(identifier(node, source)) {
            outline.declarations.push(declaration(
                path,
                name,
                kind,
                node.start_position().row + 1,
                "",
            ));
            caller = matches!(kind, "method" | "function").then_some(name);
        } else if let Some(from) = caller {
            outline.call(node, source, from);
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            stack.push((child, caller));
        }
    }
    outline.calls.sort_by_key(|call| call.line);
    Some(File {
        imports: Imports::default(),
        declarations: finish(path, source, outline.declarations)?,
        calls: outline.calls,
        partial: tree.root_node().has_error(),
        error_line: super::error_line(&tree),
    })
}
