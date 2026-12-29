use super::Profile;
use std::{
    collections::HashMap,
    env, fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

pub(super) struct Program {
    pub source: &'static str,
    pub command: Command,
    pub tsserver: Option<PathBuf>,
}

struct Bundle {
    dir: PathBuf,
    node: PathBuf,
    entries: HashMap<String, PathBuf>,
}

fn executable(file: &Path, root: &Path) -> Option<PathBuf> {
    if !file.is_absolute() || file.starts_with(root) {
        return None;
    }
    let resolved = file.canonicalize().ok()?;
    if resolved.starts_with(root) || !resolved.is_file() {
        return None;
    }
    if matches!(
        resolved.file_name()?.to_str()?,
        "rustup" | "mise" | "asdf" | "pyenv" | "corepack"
    ) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if resolved.metadata().ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(resolved)
}

fn path_candidates() -> Vec<PathBuf> {
    let mut paths = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        for subdir in [
            ".local/bin",
            ".cargo/bin",
            "go/bin",
            ".dotnet/tools",
            ".npm-global/bin",
            ".bun/bin",
            ".local/share/mise/installs/node/latest/bin",
            ".julia/bin",
            ".local/share/nvim/mason/bin",
        ] {
            paths.push(home.join(subdir));
        }
        #[cfg(target_os = "macos")]
        paths.push(home.join(format!(
            ".rustup/toolchains/stable-{}-apple-darwin/bin",
            env::consts::ARCH
        )));
        #[cfg(target_os = "linux")]
        paths.push(home.join(format!(
            ".rustup/toolchains/stable-{}-unknown-linux-gnu/bin",
            env::consts::ARCH
        )));
    }
    paths.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/local/go/bin",
            "/usr/bin",
            "/bin",
            "/opt/homebrew/opt/llvm/bin",
        ]
        .map(PathBuf::from),
    );
    paths
}

fn directories(root: &Path) -> Vec<PathBuf> {
    let mut valid = Vec::new();
    let paths = path_candidates();
    for dir in paths
        .into_iter()
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
    {
        if dir.starts_with(root) || !dir.is_dir() || valid.contains(&dir) {
            continue;
        }
        if dir.components().any(|p| {
            matches!(
                p.as_os_str().to_str(),
                Some("node_modules" | "shims" | "venv" | ".venv")
            )
        }) {
            continue;
        }
        valid.push(dir);
    }
    valid
}

impl Bundle {
    fn load(dir: PathBuf, node: PathBuf, root: &Path) -> Option<Self> {
        let node = executable(&node, root)?;
        let dir = dir.canonicalize().ok()?;
        if dir.starts_with(root) {
            return None;
        }
        let manifest = dir.join("entrypoints.json").canonicalize().ok()?;
        if !manifest.starts_with(&dir) || manifest.metadata().ok()?.len() > 65536 {
            return None;
        }
        let entries = serde_json::from_slice(&fs::read(manifest).ok()?).ok()?;
        Some(Self { dir, node, entries })
    }

    fn resources(resources: &Path, root: &Path) -> Option<Self> {
        let dir = resources.join("language-servers");
        let runtime = resources.join("runtime");
        if dir.is_dir() {
            let node = resources.join("node-runtime/bin/node");
            if node.is_file() {
                return Self::load(dir, node, root);
            }
            let lib = resources.parent()?;
            if !lib.ends_with("usr/lib") {
                return None;
            }
            let usr = lib.parent()?;
            let share = usr.join("share").join(resources.file_name()?);
            return Self::load(dir, share.join("runtime/node-runtime/bin/node"), root);
        }
        Self::load(
            runtime.join("language-servers"),
            runtime.join("node-runtime/bin/node"),
            root,
        )
    }

    fn discover(root: &Path, dirs: &[PathBuf]) -> Option<Self> {
        if let Some(resources) = super::RESOURCES.get() {
            if let Some(bundle) = Self::resources(resources, root) {
                return Some(bundle);
            }
        }
        let exe = env::current_exe().ok()?;
        let bin = exe.parent()?;
        #[cfg(target_os = "linux")]
        if bin.ends_with("usr/bin") {
            let config: serde_json::Value =
                serde_json::from_str(include_str!("../../tauri.conf.json")).ok()?;
            let share = bin
                .parent()?
                .join("share")
                .join(config.get("productName")?.as_str()?);
            let resources = bin.parent()?.join("lib").join(share.file_name()?);
            return Self::resources(&resources, root).or_else(|| Self::resources(&share, root));
        }
        let dir = bin.parent()?.join("Resources/language-servers");
        if dir.is_dir() {
            return Self::load(dir, bin.join("node-runtime/bin/node"), root);
        }
        if !cfg!(debug_assertions) {
            return None;
        }
        let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
        let node = desktop.join("../../target/release/node-runtime/bin/node");
        let node = executable(&node, root)
            .or_else(|| dirs.iter().find_map(|p| executable(&p.join("node"), root)))?;
        Self::load(desktop.join("language-servers"), node, root)
    }

    fn native(&self, name: &str) -> Option<PathBuf> {
        if !matches!(name, "rust-analyzer" | "gopls" | "marksman")
            || !self.dir.ends_with("Contents/Resources/language-servers")
        {
            return None;
        }
        let path = self.dir.parent()?.parent()?.join("MacOS").join(name);
        (path.canonicalize().ok()? == path).then_some(path)
    }

    fn script(&self, path: &Path) -> Option<PathBuf> {
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        let file = self.dir.join(path).canonicalize().ok()?;
        (file.starts_with(&self.dir) && file.is_file()).then_some(file)
    }
}

pub(super) struct Search {
    pub root: PathBuf,
    dirs: Vec<PathBuf>,
    bundle: Option<Bundle>,
}

impl Search {
    pub(super) fn runtime(&self, name: &str) -> Option<Command> {
        if name == "node" {
            if let Some(bundle) = &self.bundle {
                return Some(self.command(&bundle.node));
            }
        }
        let path = self
            .dirs
            .iter()
            .find_map(|dir| executable(&dir.join(name), &self.root))?;
        Some(self.command(&path))
    }

    pub fn new(root: PathBuf) -> Self {
        let dirs = directories(&root);
        let bundle = Bundle::discover(&root, &dirs);
        Self { root, dirs, bundle }
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command.env_clear().current_dir(&self.root);
        for key in [
            "HOME",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "TMP",
            "TEMP",
            "USER",
            "SystemRoot",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        let bin = program
            .parent()
            .into_iter()
            .chain(self.dirs.iter().map(PathBuf::as_path));
        command.env("PATH", env::join_paths(bin).unwrap_or_default());
        command
            .env("GOTOOLCHAIN", "local")
            .env("RUSTUP_AUTO_INSTALL", "0");
        command
    }

    fn bundled(&self, profile: &Profile) -> Option<Program> {
        let bundle = self.bundle.as_ref()?;
        if let Some(path) = bundle.native(&profile.command) {
            return self.external(profile, &path, "bundled");
        }
        let script = bundle.script(bundle.entries.get(&profile.command)?)?;
        let mut command = self.command(&bundle.node);
        command.arg(script).args(&profile.args);
        let tsserver = if profile.id == "typescript" {
            Some(bundle.script(Path::new("node_modules/typescript/lib/tsserver.js"))?)
        } else {
            None
        };
        Some(Program {
            command,
            source: "bundled",
            tsserver,
        })
    }

    pub fn find(&self, profile: &Profile) -> Option<Program> {
        let name = Path::new(&profile.command);
        if name.is_absolute() {
            return self.external(profile, name, "custom");
        }
        self.bundled(profile).or_else(|| {
            self.dirs
                .iter()
                .find_map(|dir| self.external(profile, &dir.join(name), "system"))
        })
    }

    fn external(&self, profile: &Profile, path: &Path, source: &'static str) -> Option<Program> {
        let mut command = self.command(&executable(path, &self.root)?);
        command.args(&profile.args);
        Some(Program {
            command,
            source,
            tsserver: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn native_servers_are_named_bundle_siblings_and_keep_their_arguments() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let dir = root.join("Contents/Resources/language-servers");
        let bin = root.join("Contents/MacOS");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let bundle = Bundle {
            dir,
            node: bin.join("node"),
            entries: HashMap::new(),
        };
        let search = Search {
            root: root.join("workspace"),
            dirs: vec![],
            bundle: Some(bundle),
        };
        let profiles: Vec<Profile> = serde_json::from_str(include_str!("defaults.json")).unwrap();
        for name in ["marksman", "gopls", "rust-analyzer", "clangd"] {
            let spec = profiles.iter().find(|p| p.command == name).unwrap();
            let exe = bin.join(name);
            assert!(search.find(spec).is_none());
            fs::write(&exe, "test").unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
            if name == "clangd" {
                assert!(search.find(spec).is_none());
                continue;
            }
            let program = search.find(spec).unwrap();
            assert_eq!(program.source, "bundled");
            assert_eq!(program.command.get_program(), exe);
            assert!(program
                .command
                .get_args()
                .eq(spec.args.iter().map(std::ffi::OsStr::new)));
            fs::remove_file(&exe).unwrap();
            symlink(env::current_exe().unwrap(), exe).unwrap();
            assert!(search.find(spec).is_none());
        }
    }

    #[test]
    fn packaged_servers_use_the_sibling_runtime_and_reject_traversal() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("workspace");
        for (resources, runtime) in [
            ("Contents/Resources", "Contents/Resources"),
            ("usr/lib/Codypendent", "usr/share/Codypendent/runtime"),
        ] {
            let node = home.path().join(runtime).join("node-runtime/bin/node");
            fs::create_dir_all(node.parent().unwrap()).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(env::current_exe().unwrap(), &node).unwrap();
            #[cfg(not(unix))]
            fs::write(&node, "test").unwrap();
            let resources = home.path().join(resources);
            let dir = resources.join("language-servers");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("entrypoints.json"), "{}").unwrap();
            fs::write(dir.join("server.js"), "ok").unwrap();
            fs::write(resources.join("outside.js"), "bad").unwrap();
            let bundle = Bundle::resources(&resources, &root).unwrap();
            assert!(bundle.script(Path::new("server.js")).is_some());
            assert!(bundle.script(Path::new("../outside.js")).is_none());
            assert!(bundle.script(&resources.join("outside.js")).is_none());
        }
    }
}
