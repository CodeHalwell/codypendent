//! Git exports omit ignored dependencies. Give each JS test its own install
//! before the runner looks up Vitest or an npm script resolves its local bins.
use super::{
    runner::{self, Named, Suite},
    Scratch,
};
use crate::{
    terminal::developer_tools::{Request, Runner},
    workspace_files::validate,
};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn js_folder(suite: &Suite) -> Result<Option<PathBuf>> {
    match suite {
        Suite::Named(Named::Node | Named::Npm) => Ok(Some(PathBuf::new())),
        Suite::Folder {
            suite: Named::Node | Named::Npm,
            path,
        } => {
            if !path.is_empty() {
                validate(path)?;
            }
            Ok(Some(PathBuf::from(path)))
        }
        Suite::Target {
            test:
                Request::Test {
                    path,
                    runner: Runner::Node | Runner::Vitest,
                    ..
                },
        } => {
            validate(path)?;
            Ok(Path::new(path).parent().map(Path::to_owned))
        }
        _ => Ok(None),
    }
}

// Check every ancestor on both sides before descending. In particular, a
// tracked link in the exported project must never redirect a dependency copy.
fn directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir(),
                "Expected a directory without links: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

// A single budget across the project and all nested installs in this export.
#[derive(Default)]
struct InstallCopy {
    entries: usize,
    bytes: u64,
    #[cfg(unix)]
    links: Vec<(PathBuf, PathBuf)>,
}

const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 500_000;

fn copy_install(source: &Path, destination: &Path, copy: &mut InstallCopy) -> Result<()> {
    // Do not merge installed files into tracked content. Always copy to a
    // newly created directory, never over an existing link or file.
    if directory(destination)? || !directory(source)? {
        return Ok(());
    }
    let source = source.canonicalize()?;
    fs::create_dir(destination)?;
    let entries = ignore::WalkBuilder::new(&source)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(|entry| {
            !matches!(
                entry.file_name().to_str(),
                Some(".vite" | ".vite-temp" | ".cache" | ".git")
            )
        })
        .build();
    for entry in entries {
        let entry = entry?;
        if entry.depth() == 0 {
            continue;
        }
        copy.entries += 1;
        ensure!(
            copy.entries <= MAX_ENTRIES,
            "Installed node_modules exceed the 500,000 entry limit for isolated verification."
        );
        let from = entry.path();
        let to = destination.join(from.strip_prefix(&source)?);
        let kind = entry.file_type().context("Unknown dependency file type")?;
        if kind.is_dir() {
            fs::create_dir(to)?;
        } else if kind.is_file() {
            copy.bytes = copy.bytes.saturating_add(entry.metadata()?.len());
            ensure!(
                copy.bytes <= MAX_BYTES,
                "Installed node_modules exceed the 8 GiB limit for isolated verification."
            );
            // fs::copy preserves executable bits and gives hard-linked package
            // stores independent files in the verification workspace.
            fs::copy(from, to)?;
        } else if kind.is_symlink() {
            // An npm bin, workspace package or pnpm store entry can point
            // to a dependency that has not been copied yet.
            #[cfg(unix)]
            if let Ok(target) = from.canonicalize() {
                copy.links.push((target, to));
            }
        }
    }
    Ok(())
}

fn populate(root: &Path, work: &Path, folder: &Path) -> Result<()> {
    // Nested packages may resolve dependencies from any parent up to the
    // repository root. Both the selected path and its ancestors are validated.
    let mut source = root.to_owned();
    let mut destination = work.to_owned();
    let mut copy = InstallCopy::default();
    for part in std::iter::once(std::ffi::OsStr::new("")).chain(folder.iter()) {
        source.push(part);
        destination.push(part);
        if !directory(&source)? || !directory(&destination)? {
            break;
        }
        copy_install(
            &source.join("node_modules"),
            &destination.join("node_modules"),
            &mut copy,
        )?;
    }
    // Resolve both ends independently. A tracked link in the export can
    // resolve differently from the local checkout, or the patch may have
    // removed the package. Never fall back to the original installation.
    #[cfg(unix)]
    {
        let root = root.canonicalize()?;
        let work = work.canonicalize()?;
        for (target, link) in copy.links {
            let Ok(relative) = target.strip_prefix(&root) else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            let Ok(private) = work.join(relative).canonicalize() else {
                continue;
            };
            if private != work && private.starts_with(&work) {
                std::os::unix::fs::symlink(private, link)?;
            }
        }
    }
    Ok(())
}

pub(super) async fn run(root: &Path, scratch: &Scratch, suite: Suite) -> Result<runner::Report> {
    let files = scratch.export().await?;
    let Some(folder) = js_folder(&suite)? else {
        return runner::run(files.path(), suite).await;
    };
    let root = root.to_owned();
    let (files, work) = tokio::task::spawn_blocking(move || {
        let work = files.path().canonicalize()?;
        populate(&root, &work, &folder).context("Could not isolate installed Node dependencies")?;
        anyhow::Ok((files, work))
    })
    .await??;
    let result = runner::run(&work, suite).await;
    tokio::task::spawn_blocking(move || drop(files)).await?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vitest(path: &str) -> Suite {
        Suite::Target {
            test: Request::Test {
                path: path.to_owned(),
                runner: Runner::Vitest,
                name: "adds".into(),
                coverage: false,
            },
        }
    }

    #[test]
    fn node_modules_vitest_uses_fresh_isolated_installs_for_both_exports() -> Result<()> {
        let checkout = tempfile::tempdir()?;
        let root = checkout.path();
        let modules = root.join("node_modules");
        fs::create_dir_all(modules.join("vitest"))?;
        fs::create_dir_all(modules.join(".vite"))?;
        fs::write(modules.join(".vite/stale"), "old")?;
        let runner = "node_modules/vitest/vitest.mjs";
        fs::write(root.join(runner), "installed")?;
        let folder = js_folder(&vitest("sum.test.ts"))?.unwrap();
        for _ in 0..2 {
            let export = tempfile::tempdir()?;
            let work = export.path().canonicalize()?;
            populate(root, &work, &folder)?;
            let script = work.join(runner).canonicalize()?;
            assert!(script.starts_with(&work));
            assert_eq!(fs::read_to_string(&script)?, "installed");
            assert!(!work.join("node_modules/.vite/stale").exists());
            fs::write(script, "modified during test")?;
            assert_eq!(fs::read_to_string(root.join(runner))?, "installed");
        }
        Ok(())
    }

    #[test]
    fn node_modules_nested_suites_use_local_and_hoisted_packages() -> Result<()> {
        let checkout = tempfile::tempdir()?;
        let export = tempfile::tempdir()?;
        let work = export.path().canonicalize()?;
        let root = checkout.path();
        let folder = "packages/app";
        fs::create_dir_all(work.join(folder))?;
        for dir in [
            "node_modules",
            "packages/node_modules",
            "packages/app/node_modules",
        ] {
            fs::create_dir_all(root.join(dir))?;
            fs::write(root.join(dir).join("pkg.js"), dir)?;
        }
        let npm = Suite::Folder {
            suite: Named::Npm,
            path: folder.into(),
        };
        let target = vitest("packages/app/example.test.js");
        assert_eq!(js_folder(&npm)?, js_folder(&target)?);
        assert_eq!(js_folder(&Suite::Named(Named::Node))?, Some(PathBuf::new()));
        let project = Suite::Folder {
            suite: Named::Npm,
            path: String::new(),
        };
        assert_eq!(js_folder(&project)?, Some(PathBuf::new()));
        assert_eq!(js_folder(&Suite::Named(Named::Python))?, None);
        assert!(js_folder(&vitest("../example.test.ts")).is_err());
        populate(root, &work, &js_folder(&npm)?.unwrap())?;
        for dir in [
            "node_modules",
            "packages/node_modules",
            "packages/app/node_modules",
        ] {
            assert_eq!(fs::read_to_string(work.join(dir).join("pkg.js"))?, dir);
        }
        Ok(())
    }

    #[test]
    fn node_modules_size_limit_is_shared_across_installs() -> Result<()> {
        let checkout = tempfile::tempdir()?;
        let export = tempfile::tempdir()?;
        let mut copy = InstallCopy {
            bytes: MAX_BYTES - 1,
            ..InstallCopy::default()
        };
        fs::write(checkout.path().join("a"), "1")?;
        copy_install(checkout.path(), &export.path().join("first"), &mut copy)?;
        let second = export.path().join("second");
        let error = copy_install(checkout.path(), &second, &mut copy).unwrap_err();
        assert!(error.to_string().contains("8 GiB"));
        assert!(!second.join("a").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn node_modules_workspace_links_resolve_only_to_exported_packages() -> Result<()> {
        use std::os::unix::fs::symlink;
        let checkout = tempfile::tempdir()?;
        let export = tempfile::tempdir()?;
        let root = checkout.path();
        let work = export.path().canonicalize()?;
        let scope = root.join("node_modules/@scope");
        let nested = root.join("packages/app/node_modules");
        let store = "node_modules/.pnpm/dep@1/node_modules/dep";
        fs::create_dir_all(&scope)?;
        fs::create_dir_all(&nested)?;
        fs::create_dir_all(root.join(store))?;
        fs::write(root.join(store).join("index.js"), "installed")?;
        symlink(format!("../../../{store}"), nested.join("dep"))?;
        for name in ["lib", "removed", "escape", "parent"] {
            fs::create_dir_all(root.join("packages").join(name))?;
            symlink(format!("../../packages/{name}"), scope.join(name))?;
        }
        fs::write(root.join("packages/lib/index.js"), "local")?;
        fs::create_dir_all(work.join("packages/lib"))?;
        fs::create_dir_all(work.join("packages/app"))?;
        fs::write(work.join("packages/lib/index.js"), "candidate")?;
        symlink(root.join("packages/escape"), work.join("packages/escape"))?;
        symlink("..", work.join("packages/parent"))?;

        populate(root, &work, Path::new("packages/app"))?;
        let installed = work.join("node_modules/@scope");
        let package = installed.join("lib/index.js");
        assert_eq!(fs::read_to_string(&package)?, "candidate");
        fs::write(package, "modified by suite")?;
        assert_eq!(
            fs::read_to_string(root.join("packages/lib/index.js"))?,
            "local"
        );
        assert_eq!(
            work.join("packages/app/node_modules/dep").canonicalize()?,
            work.join(store)
        );
        for name in ["removed", "escape", "parent"] {
            assert!(installed.join(name).symlink_metadata().is_err());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn node_modules_rebases_internal_links_and_never_writes_through_checkout_links() -> Result<()> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let checkout = tempfile::tempdir()?;
        let export = tempfile::tempdir()?;
        let work = export.path().canonicalize()?;
        let root = checkout.path();
        let modules = root.join("node_modules");
        fs::create_dir_all(modules.join(".bin"))?;
        fs::create_dir_all(modules.join("vitest"))?;
        let script = modules.join("vitest/vitest.mjs");
        fs::write(&script, "original")?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
        symlink("../vitest/vitest.mjs", modules.join(".bin/vitest"))?;
        symlink(root, modules.join("outside"))?;
        let installed = work.join("node_modules");
        symlink(&modules, &installed)?;
        assert!(populate(root, &work, Path::new("")).is_err());
        fs::remove_file(&installed)?;
        populate(root, &work, Path::new(""))?;
        assert!(installed.join("outside").symlink_metadata().is_err());
        let private_bin = installed.join(".bin/vitest");
        assert_eq!(
            private_bin.canonicalize()?,
            installed.join("vitest/vitest.mjs")
        );
        assert_ne!(private_bin.metadata()?.permissions().mode() & 0o111, 0);
        fs::write(private_bin, "modified")?;
        assert_eq!(fs::read_to_string(script)?, "original");
        Ok(())
    }
}
