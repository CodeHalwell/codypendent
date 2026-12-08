use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use anyhow::Context;
use fs4::FileExt;

pub use codypendent_daemon::policy::{ApprovalMode, ApprovalSettings};

pub fn approval_settings(
    config_dir: &Path,
    repository: Option<&Path>,
) -> anyhow::Result<ApprovalSettings> {
    let global = config_dir.join("policy.toml");
    let local = repository.map(|root| root.join(".codypendent/policy.toml"));
    Ok(
        codypendent_daemon::policy::PolicyEngine::load(local.as_deref(), Some(&global))?
            .approval_settings(),
    )
}

pub fn set_approval_mode(config_dir: &Path, mode: ApprovalMode) -> anyhow::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(config_dir.join(".policy.toml.lock"))?;
    lock.lock_exclusive()?;
    let path = config_dir.join("policy.toml");
    approval_settings(config_dir, None)?;
    let mut document = match std::fs::read_to_string(&path) {
        Ok(raw) => raw.parse::<toml_edit::DocumentMut>()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => toml_edit::DocumentMut::new(),
        Err(error) => return Err(error.into()),
    };
    document["approvals"]["mode"] = toml_edit::value(match mode {
        ApprovalMode::Auto => "auto",
        ApprovalMode::Ask => "ask",
    });
    let temporary = config_dir.join(format!(".policy-{}.tmp", uuid::Uuid::now_v7()));
    let result = write_settings(&temporary, &path, document.to_string().as_bytes());
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result?;
    FileExt::unlock(&lock)?;
    Ok(())
}

fn write_settings(temporary: &Path, path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(temporary)?;
    output.write_all(bytes)?;
    output.sync_all()?;
    std::fs::rename(temporary, path).context("saving approval mode")?;
    #[cfg(unix)]
    File::open(path.parent().context("missing configuration directory")?)?.sync_all()?;
    Ok(())
}

#[cfg(feature = "provider-openai")]
#[path = "auto_review/model.rs"]
mod model;
#[cfg(feature = "provider-openai")]
pub use model::LlmAutoReviewer;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_update_preserves_policy_and_invalid_configuration() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("policy.toml");
        std::fs::write(&path, "# retained\n[shell]\nallowed_programs = [\"python3\"]\n[approvals]\nreviewer_model = \"local-review\"\n").unwrap();
        set_approval_mode(root.path(), ApprovalMode::Ask).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# retained"));
        assert!(raw.contains("allowed_programs = [\"python3\"]"));
        assert_eq!(
            approval_settings(root.path(), None).unwrap(),
            ApprovalSettings {
                mode: ApprovalMode::Ask,
                reviewer_model: Some("local-review".into()),
            }
        );
        std::fs::write(&path, "[approvals]\nmode = \"typo\"\n").unwrap();
        assert!(set_approval_mode(root.path(), ApprovalMode::Auto).is_err());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "[approvals]\nmode = \"typo\"\n"
        );
    }

    #[test]
    fn repository_can_only_require_manual_review() {
        let root = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        std::fs::create_dir(repo.path().join(".codypendent")).unwrap();
        std::fs::write(
            repo.path().join(".codypendent/policy.toml"),
            "[approvals]\nmode = \"auto\"\nreviewer_model = \"untrusted\"\n",
        )
        .unwrap();
        assert_eq!(
            approval_settings(root.path(), Some(repo.path()))
                .unwrap()
                .reviewer_model,
            None
        );
        set_approval_mode(root.path(), ApprovalMode::Ask).unwrap();
        assert_eq!(
            approval_settings(root.path(), Some(repo.path()))
                .unwrap()
                .mode,
            ApprovalMode::Ask
        );
    }
}
