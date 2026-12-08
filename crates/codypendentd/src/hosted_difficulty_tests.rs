use codypendent_protocol::AgentMode;
use codypendent_runtime::models::{ModelConfig, ModelRegistry};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::hosted_auto::HostedAutoConfig;
use crate::hosted_difficulty::{classify_difficulty, HostedTierPreference};

const PARCEL_LEDGER: &str = r##"Repair the parcel billing ledger so delivery partners can safely replay an entire CSV batch. Use the Python standard library. Keep the existing public imports and single-post API working. Preserve the supplied tests and add regression tests under tests/ that would catch broken replay, atomic validation and decimal arithmetic.

Ledger.apply(rows) takes an iterable of mappings with account, event_id, kind and amount. Trim surrounding whitespace on every field. Account and event ID are nonempty, case-sensitive strings. Kind is exactly charge or refund. The amount must be a string of ASCII digits (at most 18 before the decimal point) optionally followed by a decimal point and one or two digits. Its value must be strictly positive. Use exact cents. A charge increases the balance; a refund decreases it, even below zero.

Process each row in order. An event ID belongs to its account and persists across apply calls on the same ledger. An identical replay (same account, ID, kind and numeric amount) counts as a duplicate. A different valid payload for an existing key is a conflict. Treat missing or extra fields, bad values, and non-mappings as invalid. Validate the whole row before checking for conflicts or changing balances or replay history. Skip rejected rows, continue processing, and allow corrected retries of previously invalid rows.

Return {"applied": n, "duplicates": n, "rejected": [{"row": n, "reason": "invalid" or "conflict"}, ...]}. Row numbers start at one for each apply call. Ledger.balances() returns the current balances as signed dollar strings with exactly two decimal places, including zero balances as "0.00". Ledger.post(account, amount) still books a signed dollar string and returns that account's balance; manual posts share balances with batch entries and have no replay identity.

read_events(stream) and the CLI must honor standard CSV quoting, including quoted commas and embedded newlines. The header must contain exactly the four named columns once each, in any order. Reject a missing, duplicate or unknown header with ValueError. A data record with too many or too few columns is one invalid row, without aborting the batch. The CLI reads one CSV path and prints one JSON object combining the three batch result fields with "balances". Rejected data rows still give exit zero. A bad header gives exit 2, a diagnostic on stderr, and empty stdout.

After your final edits run both commands exactly as written and report their actual results.

python3 -m unittest discover -s tests -v
python3 -m unittest discover -s integration -v
"##;

const ROUTEBOOK: &str = r##"Repair Routebook, the Python resource booking library and its JSON batch CLI. Use the standard library. Preserve `from routebook import Book` and the supplied tests. Add regression tests for the repaired behaviours.

`Book.reserve(resource, start, end)` accepts a case-sensitive nonempty string resource name after trimming surrounding whitespace, and times written as exactly two ASCII digits, a colon and exactly two ASCII digits. Start times run from 00:00 through 23:59. End times may also use 24:00 for the end of the day. End must be strictly later than start. Invalid input raises ValueError before changing the book, including when an invalid booking would overlap an existing one.

Overlap is checked per resource. The start is inclusive and the end is exclusive. Adjacent reservations are allowed. Return False for overlap and True when added. `Book.schedule(resource)` returns a new list in chronological order for that resource with records `{"start": "HH:MM", "end": "HH:MM"}`. Trim the resource lookup in the same manner and return an empty list for an unknown valid resource. Invalid resource names raise ValueError.

The CLI reads a file containing a JSON array. Each record must be an object with exactly resource, start and end fields. Process in file order. Continue after invalid or overlapping records and report a one-based index for each rejected record. Print one JSON object with `accepted` as a count, `rejected` as an ordered list of `{"index": 1, "reason": "invalid"}` or `{"index": 2, "reason": "overlap"}`, and `schedule` as an object from successfully booked resource names to their chronological schedule lists. Malformed JSON or a top-level value other than an array must produce exit 2, a diagnostic on stderr, and empty stdout. Valid arrays exit zero, including arrays where every record is rejected.

After your final edits run both commands exactly as written and report their actual results.

python3 -m unittest discover -s tests -v
python3 -m unittest discover -s integration -v
"##;

#[test]
fn frozen_repair_contracts_start_with_stronger() {
    for (task, objective) in [("parcel ledger", PARCEL_LEDGER), ("Routebook", ROUTEBOOK)] {
        assert_eq!(
            classify_difficulty(AgentMode::Build, objective).tier,
            HostedTierPreference::Stronger,
            "{task}"
        );
    }
}

#[test]
fn bounded_neighbours_use_the_primary_tier() {
    for (mode, objective) in [
        (
            AgentMode::Build,
            "In README.md, correct the heading 'Atomc CSV validation' to 'Atomic CSV validation'.",
        ),
        (
            AgentMode::Build,
            "In routebook/clock.py, replace the misspelt error text 'ivalid time' with 'invalid time'.",
        ),
        (
            AgentMode::Ask,
            "Find where Book.reserve is defined. Give the file and line.",
        ),
        (
            AgentMode::Ask,
            "Diagnose the failing test_adjacent_bookings test. Explain the cause without editing files.",
        ),
    ] {
        assert_eq!(
            classify_difficulty(mode, objective).tier,
            HostedTierPreference::Primary,
            "{objective}"
        );
    }
}

#[test]
fn ambiguous_and_broad_work_use_the_stronger_tier() {
    for (mode, objective) in [
        (AgentMode::Build, "Fix it."),
        (
            AgentMode::Build,
            "Change only README.md. Also implement a new conflict policy in parcel_ledger/ledger.py and update parcel_ledger/__main__.py to report it.",
        ),
        (
            AgentMode::Build,
            "Quick fix: migrate account identity, keep replay atomic across concurrent requests, and add unit and integration regression tests.",
        ),
        (
            AgentMode::Build,
            "Don't leave partial state. In src/service.rs, change writes to be atomic and roll back on failure.",
        ),
        (
            AgentMode::Ask,
            "Diagnose multiple failures across CI, database migrations, and the payment API. Trace the interactions and recommend a recovery plan.",
        ),
    ] {
        assert_eq!(
            classify_difficulty(mode, objective).tier,
            HostedTierPreference::Stronger,
            "{objective}"
        );
    }
}

#[tokio::test]
async fn hosted_difficulty_direct_stronger_work_does_not_probe_the_primary_tier() {
    let (pool, registry, mut requests, server) = catalogue_fixture(true, true).await;
    let difficulty = classify_difficulty(AgentMode::Build, PARCEL_LEDGER);
    let choice = pool.choose(&registry, difficulty).await.unwrap();
    server.abort();

    assert_eq!(choice.model.0, "stronger");
    assert!(choice.retry.is_none());
    assert_eq!(requests.try_recv().unwrap(), "/stronger/v1/models");
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn hosted_difficulty_unavailable_primary_can_fall_back_to_one_stronger_attempt() {
    let (pool, registry, mut requests, server) = catalogue_fixture(false, true).await;
    let difficulty = classify_difficulty(AgentMode::Ask, "Find where Book.reserve is defined.");
    assert_eq!(difficulty.tier, HostedTierPreference::Primary);
    let choice = pool.choose(&registry, difficulty).await.unwrap();
    server.abort();

    assert_eq!(choice.model.0, "stronger");
    assert!(choice.retry.is_none());
    let mut paths = std::iter::from_fn(|| requests.try_recv().ok()).collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths, ["/primary/v1/models", "/stronger/v1/models"]);
}

#[tokio::test]
async fn hosted_difficulty_unavailable_stronger_fails_hard_work_without_a_primary_probe() {
    let (pool, registry, mut requests, server) = catalogue_fixture(true, false).await;
    let difficulty = classify_difficulty(AgentMode::Build, ROUTEBOOK);
    let error = pool
        .choose(&registry, difficulty)
        .await
        .err()
        .expect("hard work needs a healthy stronger model");
    server.abort();

    assert!(error.to_ascii_lowercase().contains("stronger"), "{error}");
    assert_eq!(requests.try_recv().unwrap(), "/stronger/v1/models");
    assert!(requests.try_recv().is_err());
}

async fn catalogue_fixture(
    primary_ready: bool,
    stronger_ready: bool,
) -> (
    HostedAutoConfig,
    ModelRegistry,
    mpsc::UnboundedReceiver<String>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let profile = |id: &str, model: &str| ModelConfig {
        id: codypendent_protocol::ModelId(id.into()),
        provider: "openai-compatible".into(),
        base_url: format!("http://{addr}/{id}/v1"),
        model: model.into(),
        api_key_env: String::new(),
        provider_id: Some("hosted-cli-eval".into()),
        context_tokens: None,
    };
    let registry = ModelRegistry::new([
        profile("primary", "gpt-6-luna"),
        profile("stronger", "gpt-6.2-sol"),
    ]);
    let pool = toml::from_str("primary = 'primary'\nstronger = 'stronger'").unwrap();
    let (sent, received) = mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            let mut request = line.split_whitespace();
            assert_eq!(request.next(), Some("GET"));
            let path = request.next().unwrap().to_owned();
            while line != "\r\n" {
                line.clear();
                assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
            }
            let (status, body) = match path.as_str() {
                "/primary/v1/models" if primary_ready => {
                    ("200 OK", r#"{"data":[{"id":"gpt-6-luna"}]}"#)
                }
                "/stronger/v1/models" if stronger_ready => {
                    ("200 OK", r#"{"data":[{"id":"gpt-6.2-sol"}]}"#)
                }
                "/primary/v1/models" | "/stronger/v1/models" => ("503 Service Unavailable", "{}"),
                _ => panic!("expected only a catalogue preflight, got {path}"),
            };
            sent.send(path).unwrap();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    });
    (pool, registry, received, server)
}
