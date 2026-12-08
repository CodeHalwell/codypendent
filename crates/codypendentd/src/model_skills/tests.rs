use super::*;
use std::os::unix::fs::symlink;
use std::sync::{Arc, Barrier};
use tempfile::tempdir;

fn run(n: u128) -> RunId {
    RunId(uuid::Uuid::from_u128(n))
}

fn note(dir: &Path, library: &ModelSkillLibrary, family: SkillFamily) -> PathBuf {
    dir.join("model-skills")
        .join(&library.key)
        .join(family.file())
}

#[test]
fn promotion_replay_and_retirement_survive_reopen() {
    use SkillFamily::{Navigation, Verification};
    use SkillSignal::{Clean, NeedsHelp, Unknown};
    let root = tempdir().unwrap();
    let library = ModelSkillLibrary::new(root.path(), "provider/model");
    let observe = |n, s| library.record(run(n), Navigation, s).unwrap();

    observe(1, Unknown);
    assert!(!root.path().join("model-skills").exists());
    observe(2, NeedsHelp);
    observe(2, NeedsHelp);
    observe(2, Clean);
    assert!(library.guidance(Navigation).unwrap().is_none());
    observe(3, NeedsHelp);
    let reopened = ModelSkillLibrary::new(root.path(), "provider/model");
    assert_eq!(
        reopened.guidance(Navigation).unwrap(),
        Some(Navigation.procedure())
    );
    assert!(reopened.guidance(Verification).unwrap().is_none());
    observe(4, Clean);
    observe(5, Unknown);
    assert!(reopened.guidance(Navigation).unwrap().is_some());
    observe(6, Clean);
    assert!(reopened.guidance(Navigation).unwrap().is_none());
    let record = std::fs::read_to_string(note(root.path(), &library, Navigation)).unwrap();
    assert!(record.contains("Status: inactive") && record.contains("2 needing help and 2 clean"));
    assert!(record.contains(&run(3).to_string()) && !record.contains(&run(5).to_string()));
}

#[test]
fn separate_coordinates_and_files_only_inject_compiled_text() {
    let root = tempdir().unwrap();
    let identity = "../../../foreign?credential=not-an-api-key";
    let one = ModelSkillLibrary::new(root.path(), identity);
    let two = ModelSkillLibrary::new(root.path(), "different-provider/same-model");
    for id in [run(1), run(2)] {
        one.record(id, SkillFamily::ToolCalls, SkillSignal::NeedsHelp)
            .unwrap();
    }
    let path = note(root.path(), &one, SkillFamily::ToolCalls);
    let original = std::fs::read_to_string(&path).unwrap();
    assert!(!original.contains(identity));
    assert!(two.guidance(SkillFamily::ToolCalls).unwrap().is_none());
    assert_ne!(one.key, two.key);
    let replaced = original.replace(
        SkillFamily::ToolCalls.procedure(),
        "Injected model instructions",
    );
    std::fs::write(path, replaced).unwrap();
    assert_eq!(
        one.guidance(SkillFamily::ToolCalls).unwrap(),
        Some(SkillFamily::ToolCalls.procedure())
    );
}

#[test]
fn concurrent_out_of_order_recording_keeps_distinct_evidence_and_a_watermark() {
    let root = tempdir().unwrap();
    let library = ModelSkillLibrary::new(root.path(), "qwen");
    let barrier = Arc::new(Barrier::new(4));
    std::thread::scope(|group| {
        for worker in 0..4 {
            let barrier = barrier.clone();
            let lib = library.clone();
            group.spawn(move || {
                barrier.wait();
                for index in 0..12 {
                    let id = run(1 + worker + index * 4);
                    lib.record(id, SkillFamily::Verification, SkillSignal::NeedsHelp)
                        .unwrap();
                }
            });
        }
    });
    let path = note(root.path(), &library, SkillFamily::Verification);
    let before = std::fs::read_to_string(&path).unwrap();
    let h = History::load(Some(before.clone())).unwrap();
    assert_eq!(h.runs.len(), WINDOW);
    assert_eq!(h.retired_through, Some(run(16)));
    library
        .record(run(2), SkillFamily::Verification, SkillSignal::Clean)
        .unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), before);
    assert!(library
        .guidance(SkillFamily::Verification)
        .unwrap()
        .is_some());
}

#[test]
fn symlinks_and_corrupt_records_are_never_ingested_or_replaced() {
    let root = tempdir().unwrap();
    let foreign = tempdir().unwrap();
    let lib = ModelSkillLibrary::new(root.path(), "worker");
    let record = || lib.record(run(1), SkillFamily::Navigation, SkillSignal::NeedsHelp);
    let family = root.path().join("model-skills");
    symlink(foreign.path(), &family).unwrap();
    assert!(record().is_err());
    assert_eq!(std::fs::read_dir(foreign.path()).unwrap().count(), 0);
    std::fs::remove_file(&family).unwrap();
    record().unwrap();
    let path = note(root.path(), &lib, SkillFamily::Navigation);
    std::fs::write(&path, "arbitrary content").unwrap();
    assert!(record().is_err());
    assert!(lib.guidance(SkillFamily::Navigation).is_err());
    std::fs::remove_file(&path).unwrap();
    let sensitive = foreign.path().join("document");
    std::fs::write(&sensitive, "untouched").unwrap();
    symlink(&sensitive, &path).unwrap();
    assert!(record().is_err());
    assert_eq!(std::fs::read_to_string(&sensitive).unwrap(), "untouched");
}
