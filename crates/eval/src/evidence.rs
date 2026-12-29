//! Promotion always compares with the suite compiled into the running daemon.
use crate::{EvalCase, SuiteReport};
use anyhow::{ensure, Context};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub const GRADER: &str = "codypendent/independent-v2";
pub fn core() -> Vec<EvalCase> {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/core.json")))
        .expect("compiled core fixtures")
}
pub fn digest(cases: &[EvalCase]) -> String {
    let mut sorted = cases.to_vec();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(GRADER, sorted)).expect("serializable cases"));
    if cases
        .iter()
        .any(|case| case.repository_revision.len() == 64)
    {
        hash.update(include_bytes!("../../../evals/quality/grader.py"));
    }
    hex::encode(hash.finalize())
}

pub fn complete_cost(
    cost: Option<u64>,
    coverage: Option<codypendent_protocol::UsageCoverage>,
) -> bool {
    cost.is_some()
        && coverage.is_some_and(|c| {
            c.requests > 0 && c.requests == c.cost_requests && c.unmeasured_retries == 0
        })
}

pub fn validate_report(report: &SuiteReport, candidate: &str) -> anyhow::Result<()> {
    let cases = core();
    let expected = digest(&cases);
    ensure!(
        report.results.len() == cases.len(),
        "expected all {} core results",
        cases.len()
    );
    let mut ids = HashSet::new();
    let mut runs = HashSet::new();
    for result in &report.results {
        let case = cases
            .iter()
            .find(|c| c.id == result.case_id)
            .context("unexpected case")?;
        ensure!(ids.insert(&case.id), "duplicate case");
        let receipt = result.evidence.as_ref().context("no execution receipt")?;
        ensure!(
            receipt.candidate.as_deref() == Some(candidate)
                && receipt.suite_digest == expected
                && receipt.fixture_revision == case.repository_revision
                && receipt.grader_version == GRADER,
            "wrong candidate or fixture"
        );
        ensure!(
            runs.insert(receipt.run_id.parse::<uuid::Uuid>()?),
            "run reused"
        );
        ensure!(
            receipt
                .selected_model
                .as_ref()
                .is_some_and(|s| !s.is_empty()),
            "model missing"
        );
        ensure!(
            result
                .assertion_results
                .iter()
                .map(|a| a.label.clone())
                .eq(case.expected.iter().map(|a| a.label())),
            "assertions differ"
        );
        if let Some(limit) = case.maximum_cost_usd {
            ensure!(
                result.within_cost
                    == (receipt.cost_complete
                        && receipt.cost_micros.is_some_and(|v| v as f64 <= limit * 1e6)),
                "invalid spend verdict"
            );
        }
        if let Some(limit) = case.maximum_duration_ms {
            ensure!(
                result.within_duration == (receipt.duration_ms <= limit),
                "invalid duration verdict"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_world_case_and_run_identity() {
        let cases = core();
        let mut results = Vec::new();
        for case in &cases {
            let mut result = case.score(&Default::default());
            let receipt = result.evidence.as_mut().unwrap();
            receipt.run_id = uuid::Uuid::now_v7().to_string();
            receipt.selected_model = Some("model".into());
            receipt.candidate = Some("candidate".into());
            receipt.grader_version = GRADER.into();
            receipt.suite_digest = digest(&cases);
            results.push(result);
        }
        let mut report = SuiteReport::new(results);
        validate_report(&report, "candidate").unwrap();
        assert!(validate_report(&report, "other").is_err());
        assert!(
            validate_report(&SuiteReport::new(report.results[..1].to_vec()), "candidate").is_err()
        );
        report.results[0] = report.results[1].clone();
        assert!(validate_report(&report, "candidate").is_err());
    }
}
