use super::*;
use crate::models::load_models;
use crate::models_file::{update_model_entries, write_model_entries};

fn local() -> ModelConfig {
    ModelConfig {
        id: ModelId("local-test".into()),
        provider: "openai-compatible".into(),
        base_url: "http://127.0.0.1:11434/v1".into(),
        model: "custom-test:latest".into(),
        api_key_env: "".into(),
        provider_id: Some("ollama".into()),
        context_tokens: Some(8192),
    }
}

#[test]
fn eligibility_matches_native_ollama_routes() {
    for endpoint in [
        "http://127.0.0.1:11434/v1",
        "http://localhost:11434",
        "https://[::1]:11434/v1",
        "http://127.0.0.2:11434",
    ] {
        let mut model = local();
        model.base_url = endpoint.into();
        assert!(local_context_editable(&model), "{endpoint}");
    }
    for endpoint in [
        "https://ollama.com/v1",
        "http://192.168.1.3:11434/v1",
        "http://localhost.example.com:11434",
        "http://user:secret@localhost:11434",
        "http://localhost:11434/v1?proxy=hosted",
        "http://localhost:11434/v1#hosted",
        "file:///localhost",
    ] {
        let mut model = local();
        model.base_url = endpoint.into();
        assert!(!local_context_editable(&model), "{endpoint}");
    }
    let mut model = local();
    model.model = "custom-test:cloud".into();
    assert!(!local_context_editable(&model));
    model = local();
    model.provider_id = None;
    assert!(!local_context_editable(&model));
    model = local();
    model.provider_id = Some("lmstudio".into());
    assert!(!local_context_editable(&model));
    model = local();
    model.provider = "acp".into();
    assert!(!local_context_editable(&model));
}

#[test]
fn saves_exact_context_preserving_every_other_byte_and_sidecar() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    let raw = r#"# shared model configuration
[[model]] # keep local profile comment
id = "local-test"
provider = "openai-compatible"
base_url = "http://127.0.0.1:11434/v1"
model = "custom-test:latest"
provider_id = "ollama"
# user context choice
context_tokens = 8192 # preserve inline comment
future_flag = "keep me"

[[model]]
id = "hosted"
provider = "openai-compatible"
base_url = "https://example.com/v1"
model = "hosted-model"
api_key_env = "EXAMPLE_API_KEY"
context_tokens = 4096

[retrieval]
enabled = true # preserve retrieval
[future]
value = "untouched"
"#;
    std::fs::write(&path, raw).unwrap();
    let auth = directory.path().join("auth.json");
    let preferences = directory.path().join("preferences.json");
    std::fs::write(&auth, "opaque auth sentinel").unwrap();
    std::fs::write(&preferences, r#"{"pinned_model":"hosted"}"#).unwrap();
    let result = set_local_context_tokens(&path, &local().id, 32768).unwrap();
    assert_eq!(result, 32768);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        raw.replace("context_tokens = 8192", "context_tokens = 32768")
    );
    assert_eq!(load_models(&path).unwrap()[0].context_tokens, Some(32768));
    assert_eq!(
        std::fs::read_to_string(auth).unwrap(),
        "opaque auth sentinel"
    );
    assert_eq!(
        std::fs::read_to_string(preferences).unwrap(),
        r#"{"pinned_model":"hosted"}"#
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn adds_missing_context_and_accepts_exact_upper_bound() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    let mut model = local();
    model.context_tokens = None;
    write_model_entries(&path, &[model.clone()]).unwrap();
    assert_eq!(
        set_local_context_tokens(&path, &model.id, MAX_PLAUSIBLE_CONTEXT_TOKENS).unwrap(),
        MAX_PLAUSIBLE_CONTEXT_TOKENS
    );
    assert_eq!(
        load_models(&path).unwrap()[0].context_tokens,
        Some(MAX_PLAUSIBLE_CONTEXT_TOKENS)
    );
}

#[test]
fn rejects_invalid_values_missing_duplicate_and_hosted_without_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    write_model_entries(&path, &[local()]).unwrap();
    let original = std::fs::read(&path).unwrap();
    for tokens in [0, MAX_PLAUSIBLE_CONTEXT_TOKENS + 1, u64::MAX] {
        assert!(set_local_context_tokens(&path, &local().id, tokens).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
    assert!(set_local_context_tokens(&path, &ModelId("missing".into()), 32768).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let mut unsupported = [local(), local(), local(), local()];
    unsupported[0].base_url = "https://ollama.com/v1".into();
    unsupported[1].model = "custom-test:cloud".into();
    unsupported[2].provider = "acp".into();
    unsupported[3].provider_id = None;
    for model in unsupported {
        write_model_entries(&path, std::slice::from_ref(&model)).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(set_local_context_tokens(&path, &model.id, 32768).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    write_model_entries(&path, &[local(), local()]).unwrap();
    let before = std::fs::read(&path).unwrap();
    let error = set_local_context_tokens(&path, &local().id, 32768).unwrap_err();
    assert!(error.to_string().contains("duplicate"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let absent = directory.path().join("other/models.toml");
    assert!(set_local_context_tokens(&absent, &local().id, 32768).is_err());
    assert!(!absent.exists());
}

#[test]
fn known_catalog_limit_errors_instead_of_silently_clamping() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    write_model_entries(&path, &[local()]).unwrap();
    std::fs::write(
        directory.path().join("providers.toml"),
        r#"
[[model]]
id = "custom-test:latest"
provider_id = "ollama"
context_tokens = 16384
"#,
    )
    .unwrap();
    let original = std::fs::read(&path).unwrap();
    let error = set_local_context_tokens(&path, &local().id, 32768).unwrap_err();
    assert!(error.to_string().contains("16384"));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(
        set_local_context_tokens(&path, &local().id, 16384).unwrap(),
        16384
    );
}

#[test]
fn unsupported_provider_override_and_malformed_catalog_do_not_change_models() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    write_model_entries(&path, &[local()]).unwrap();
    let original = std::fs::read(&path).unwrap();
    for catalog in [
        r#"
[[provider]]
id = "ollama"
name = "Custom"
protocol = "anthropic"
auth = []
"#,
        "this is not valid TOML",
    ] {
        std::fs::write(directory.path().join("providers.toml"), catalog).unwrap();
        assert!(set_local_context_tokens(&path, &local().id, 32768).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}

#[test]
fn concurrent_discovery_and_user_save_preserve_the_latest_context_and_models() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("models.toml");
    write_model_entries(&path, &[local()]).unwrap();
    let (locked_send, locked_receive) = std::sync::mpsc::channel();
    let (release_send, release_receive) = std::sync::mpsc::channel();
    let discovery_path = path.clone();
    let discovery = std::thread::spawn(move || {
        update_model_entries(&discovery_path, |current| {
            locked_send.send(()).unwrap();
            release_receive.recv().unwrap();
            let mut added = local();
            added.id = ModelId("discovered".into());
            added.model = "discovered:latest".into();
            current.push(added);
            Ok(())
        })
        .unwrap();
    });
    locked_receive.recv().unwrap();
    let save_path = path.clone();
    let save = std::thread::spawn(move || set_local_context_tokens(&save_path, &local().id, 65536));
    release_send.send(()).unwrap();
    discovery.join().unwrap();
    assert_eq!(save.join().unwrap().unwrap(), 65536);
    // Discovery may have collected this candidate before the user saved. Its
    // locked merge reuses the current row, as native persist_candidates does.
    let stale_candidate = local();
    update_model_entries(&path, |current| {
        if !current.iter().any(|row| {
            row.provider == stale_candidate.provider
                && row.base_url.trim_end_matches('/')
                    == stale_candidate.base_url.trim_end_matches('/')
                && row.model == stale_candidate.model
        }) {
            current.push(stale_candidate);
        }
        Ok(())
    })
    .unwrap();
    let models = load_models(&path).unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].context_tokens, Some(65536));
    assert_eq!(models[1].id.0, "discovered");
}
