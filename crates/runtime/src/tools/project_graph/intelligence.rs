//! The framework gets an immutable scan. Its queries have no direct filesystem access.
use super::{walk, ProjectGraphQuery, ProjectGraphView, ToolError, MAX_PAGE_BYTES};
use codypendent_knowledge::codegraph::discovery::{
    framework::{
        self, Answer, CodeIntelligence, DependencyQuery, DiagnosticQuery, ReferenceQuery, Revision,
        SemanticQuery, SymbolQuery,
    },
    Coverage, Index,
};
use serde_json::json;

pub(super) async fn query(
    index: &Index,
    request: &ProjectGraphQuery,
    scan: &Coverage,
    inventory: &walk::Coverage,
) -> Result<String, ToolError> {
    let at = request.at.as_ref().map(Revision::new);
    let limit = Some(request.limit);
    let query = request.query.clone().unwrap_or_default();
    let page = Page {
        request,
        scan,
        inventory,
    };
    match request.view {
        ProjectGraphView::Symbols => page.render(
            CodeIntelligence::symbols(index, &SymbolQuery {
                query, limit, at, ..Default::default()
            }).await,
            "Declarations in the indexed syntax trees. Copy qualified_name into a references query and pin revision.",
        ),
        ProjectGraphView::References => page.render(
            index.references(&ReferenceQuery {symbol: query, limit, at}).await,
            "Resolved syntax call candidates only. Other references may exist.",
        ),
        ProjectGraphView::Dependencies => page.render(
            index.dependencies(&DependencyQuery {
                root: request.query.clone(), depth: Some(1), reverse: false, at
            }).await,
            "Cross-file calls inferred from syntax. One example call per file pair.",
        ),
        ProjectGraphView::Diagnostics => page.render(
            index.diagnostics(&DiagnosticQuery {
                limit, at, ..Default::default()
            }).await,
            "First Tree-sitter syntax issue per file. Compiler and language server diagnostics are separate.",
        ),
        ProjectGraphView::Search => page.render(
            index.semantic_search(&SemanticQuery {text: query,limit,at}).await,
            "Reciprocal discovery rank by symbols and related terms. Snippets contain names only.",
        ),
        _ => Err(anyhow::anyhow!("Expected a code intelligence view").into()),
    }
}

struct Page<'a> {
    request: &'a ProjectGraphQuery,
    scan: &'a Coverage,
    inventory: &'a walk::Coverage,
}

impl Page<'_> {
    fn render<T: serde::Serialize>(
        &self,
        result: framework::Result<Answer<T>>,
        evidence: &str,
    ) -> Result<String, ToolError> {
        let mut answer = result.map_err(anyhow::Error::from)?;
        let mut limit = self.request.limit;
        loop {
            if answer.items.len() > limit {
                answer.items.truncate(limit);
                answer.complete = false;
            }
            let text = json!({
                "view": self.request.view, "scan":self.scan, "inventory":self.inventory,
                "evidence":evidence, "revision":answer.revision,
                "complete":answer.complete, "items":answer.items
            })
            .to_string();
            if text.len() <= MAX_PAGE_BYTES {
                return Ok(text);
            }
            if answer.items.len() <= 1 {
                return Err(anyhow::anyhow!(
                    "Code intelligence result exceeds output limit. Narrow the path."
                )
                .into());
            }
            limit = answer.items.len() / 2;
        }
    }
}
