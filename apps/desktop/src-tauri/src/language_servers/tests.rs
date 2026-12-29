use super::*;
use serde_json::json;
use std::fs;

fn defaults() -> Vec<Profile> {
    serde_json::from_slice(include_bytes!("defaults.json")).unwrap()
}

#[test]
fn aligns_with_knowledge_servers_and_uses_unique_ids() {
    let profiles = defaults();
    let mut ids = std::collections::HashSet::new();
    for spec in &profiles {
        assert!(ids.insert(&spec.id), "{}", spec.id);
        assert!(!spec.install.is_empty());
        assert_eq!(Path::new(&spec.command).components().count(), 1);
    }
    for spec in codypendent_knowledge::lsp::servers::ROSTER {
        let editor = profiles.iter().find(|entry| entry.id == spec.id).unwrap();
        assert_eq!(editor.command, spec.binary);
        if spec.id == "rust-analyzer" {
            assert_eq!(
                editor.initialization_options,
                codypendent_knowledge::lsp::servers::rust_initialization()
            );
        }
        assert_eq!(
            editor.args,
            codypendent_knowledge::lsp::servers::spawn_args(spec)
        );
        for ext in spec.extensions {
            assert!(editor.language(&format!("test{ext}")).is_some(), "{ext}");
        }
    }
}

#[test]
fn recognises_extensions_exact_names_and_react_dialects() {
    for (name, server, language) in [
        ("a.jl", "jetls", "julia"),
        ("a.R", "r-languageserver", "r"),
        ("a.tsx", "typescript", "typescriptreact"),
        ("a.mts", "typescript", "typescript"),
        ("a.jsx", "typescript", "javascriptreact"),
        ("foo.pyi", "pyright", "python"),
        ("Containerfile.dev", "docker", "dockerfile"),
        ("Dockerfile", "docker", "dockerfile"),
        ("CMakeLists.txt", "cmake", "cmake"),
        ("Gemfile", "ruby-lsp", "ruby"),
        ("main.c", "clangd", "c"),
        ("main.C", "clangd", "cpp"),
        ("tsconfig.json", "json", "jsonc"),
        ("go.mod", "gopls", "go.mod"),
        ("a.hcl", "terraform-ls", "hcl"),
        ("a.swift", "sourcekit-lsp", "swift"),
        ("a.css", "css", "css"),
        ("z.scala", "metals", "scala"),
    ] {
        let profile = defaults()
            .into_iter()
            .find(|entry| entry.language(name).is_some())
            .unwrap();
        assert_eq!(profile.id, server, "{name}");
        assert_eq!(profile.language(name).as_deref(), Some(language), "{name}");
    }
}

struct Fixture {
    home: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
    config: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap().join("workspace");
        fs::create_dir(&root).unwrap();
        let file = root.join("a.py");
        fs::write(&file, "pass").unwrap();
        let config = home.path().join("language-servers.json");
        Self {
            home,
            root,
            file,
            config,
        }
    }
    fn open(&self) -> Workspace {
        Workspace::load(self.root.clone(), self.config.clone()).unwrap()
    }
    fn configure(&self, program: &Path) {
        let settings = json!({"servers":[{"id":"pyright","name":"Python test", "command":program,
        "args":["--stdio","two words"],"languages":{"python":[".py"]},"initializationOptions":{"test":1}}]});
        fs::write(&self.config, serde_json::to_vec(&settings).unwrap()).unwrap();
    }
}

#[test]
fn custom_servers_are_user_scoped_and_explicit() {
    let fixture = Fixture::new();
    fixture.configure(&std::env::current_exe().unwrap());
    let catalog = fixture.open().catalog(&fixture.root).unwrap();
    assert_eq!(catalog.servers[0].source, Some("custom"));
    assert_eq!(
        catalog.servers.iter().filter(|e| e.id == "pyright").count(),
        1
    );
    assert!(!catalog.servers.iter().any(|s| s.matches));
    let server = fixture.open().launch(&fixture.file, "pyright").unwrap();
    assert_eq!(server.command.get_args().count(), 2);
    assert_eq!(
        server.command.get_current_dir(),
        Some(fixture.root.as_path())
    );
    assert_eq!(server.initialization_options, json!({"test":1}));
    assert!(fixture
        .open()
        .launch(&fixture.file, "rust-analyzer")
        .is_err());
    assert!(fixture
        .open()
        .launch(&fixture.file, "/tmp/arbitrary")
        .is_err());
    assert!(fixture.open().launch(&fixture.config, "pyright").is_err());
}

#[test]
fn configuration_cannot_be_relative_invalid_or_project_owned() {
    let f = Fixture::new();
    f.configure(Path::new("./my-server"));
    assert!(f.open().warning.is_some());
    fs::write(&f.config, "invalid").unwrap();
    let catalog = f.open().catalog(&f.file).unwrap();
    assert!(catalog.warning.is_some());
    assert!(catalog
        .servers
        .iter()
        .any(|p| p.id == "pyright" && p.matches));
    let config = f.root.join("language-servers.json");
    fs::write(&config, "{}").unwrap();
    assert!(Workspace::load(f.root, config)
        .unwrap()
        .warning
        .unwrap()
        .contains("workspace"));
}

#[cfg(unix)]
#[test]
fn executable_links_into_the_project_are_rejected() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let f = Fixture::new();
    let linked = f.home.path().join("external");
    fs::set_permissions(&f.file, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&f.file, &linked).unwrap();
    f.configure(&linked);
    let catalog = f.open().catalog(&f.file).unwrap();
    assert!(catalog.servers[0].matches);
    assert!(!catalog.servers[0].available);
    assert!(f.open().launch(&f.file, "pyright").is_err());
}

#[test]
fn installed_entries_report_counts_without_starting_servers() {
    let f = Fixture::new();
    let catalog = f.open().catalog(&f.file).unwrap();
    let enabled: Vec<_> = catalog
        .servers
        .iter()
        .filter_map(|s| s.source.map(|source| (s.id.as_str(), source)))
        .collect();
    println!(
        "Detected {}/{} server profiles: {enabled:?}",
        enabled.len(),
        catalog.servers.len()
    );
    assert!(catalog
        .servers
        .iter()
        .all(|s| s.matches == s.language_id.is_some() && s.available == s.source.is_some()));
}
