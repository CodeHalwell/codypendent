use super::{
    catalog::{self, Runner},
    Request,
};
use crate::language_servers::project_runtime;
use anyhow::{ensure, Context, Result};
use std::{path::Path, process::Command};

fn escape(title: &str) -> String {
    let mut filter = String::from("^");
    for c in title.chars() {
        if ".+*?^$()[]{}|\\".contains(c) {
            filter.push('\\');
        }
        filter.push(c);
    }
    filter.push('$');
    filter
}

fn run_js(root: &Path, path: &str, name: &str, coverage: bool, runner: Runner) -> Result<Command> {
    let mut node = project_runtime(root, "node")?;
    if runner == Runner::Node {
        node.args(["--test", "--test-reporter=tap"]);
        if !name.is_empty() {
            node.arg(format!("--test-name-pattern={}", escape(name)));
        }
        if coverage {
            node.arg("--experimental-test-coverage");
        }
        node.arg(format!("./{path}"));
    } else {
        // Run in the owning package so Vitest loads its config. The runner
        // itself may be installed there or hoisted to a workspace ancestor.
        let file = root.join(path);
        let ancestors = file
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(root));
        let package = ancestors
            .clone()
            .find(|dir| dir.join("package.json").is_file())
            .unwrap_or(root);
        let script = ancestors
            .map(|dir| dir.join("node_modules/vitest/vitest.mjs"))
            .find(|file| file.is_file())
            .context("This project needs a local Vitest installation")?
            .canonicalize()?;
        ensure!(
            script.starts_with(root) && script.is_file(),
            "Invalid local Vitest installation"
        );
        node.current_dir(package)
            .arg(script)
            .args(["run", "--maxWorkers=1", "--reporter=tap"])
            .arg(Path::new(".").join(file.strip_prefix(package)?));
        if !name.is_empty() {
            node.arg("-t").arg(format!("(?:^| ){}", &escape(name)[1..]));
        }
        if coverage {
            node.arg("--coverage");
        }
    }
    Ok(node)
}

fn run_cargo(root: &Path, path: &str, name: &str, coverage: bool) -> Result<Command> {
    ensure!(
        path.ends_with(".rs") && !name.is_empty(),
        "Choose a single Rust test"
    );
    let manifest = Path::new(path)
        .ancestors()
        .skip(1)
        .map(|folder| folder.join("Cargo.toml"))
        .find(|file| {
            file.to_str()
                .is_some_and(|name| crate::workspace_files::regular_file(root, name).is_ok())
        })
        .context("Could not locate the Cargo manifest")?;
    let cargo = project_runtime(root, "cargo")?;
    let mut node = project_runtime(root, "node")?;
    node.args(["-e", include_str!("run_cargo.cjs")])
        .arg(cargo.get_program())
        .arg(manifest)
        .arg(name)
        .arg(if coverage { "yes" } else { "no" });
    if let Some((_, Some(path))) = cargo.get_envs().find(|(key, _)| *key == "PATH") {
        node.env("PATH", path);
    }
    Ok(node)
}

fn test(
    root: &Path,
    path: &str,
    text: &str,
    runner: Runner,
    name: &str,
    coverage: bool,
) -> Result<Command> {
    ensure!(
        name.is_empty()
            || catalog::cases(path, text)
                .iter()
                .filter(|event| event.name == name)
                .count()
                == 1,
        "Refresh the test list or run the whole file for duplicate test names"
    );
    ensure!(
        catalog::python(path) == matches!(runner, Runner::Pytest | Runner::Unittest),
        "Choose a compatible test runner"
    );
    if runner == Runner::Cargo {
        return run_cargo(root, path, name, coverage);
    }
    ensure!(!path.ends_with(".rs"), "Choose Cargo for Rust tests");
    if catalog::python(path) {
        let runner = if runner == Runner::Unittest {
            "unittest"
        } else {
            "pytest"
        };
        let mut python = project_runtime(root, "python3")?;
        python.args([
            "-I",
            "-B",
            "-u",
            "-c",
            include_str!("run_python.py"),
            &format!("./{path}"),
            name,
            if coverage { "yes" } else { "no" },
            runner,
        ]);
        return Ok(python);
    }
    run_js(root, path, name, coverage, runner)
}

fn valid_line_key(key: &str, lines: &[usize]) -> bool {
    key.len() <= 6
        && key
            .parse::<usize>()
            .is_ok_and(|line| key == line.to_string() && lines.contains(&line))
}

fn valid_lines(lines: &[usize], length: usize) -> bool {
    let mut seen = std::collections::HashSet::new();
    lines.len() <= 100
        && lines
            .iter()
            .all(|&n| n > 0 && n <= length && seen.insert(n))
}

fn check_module(root: &Path, entry: &str, module: &super::BreakpointFile) -> Result<()> {
    let path = &module.path;
    ensure!(
        catalog::can_debug(path)
            && catalog::python(path) == catalog::python(entry)
            && path.len() <= 640
            && !path.chars().any(char::is_control),
        "Choose a project file for the same language runtime"
    );
    let text = catalog::source(root, path)?;
    let length = text.lines().count();
    ensure!(
        !module.lines.is_empty() && valid_lines(&module.lines, length),
        "Invalid breakpoint line in {path}"
    );
    ensure!(
        module
            .conditions
            .iter()
            .all(|(key, value)| valid_line_key(key, &module.lines)
                && value.len() <= 256
                && !value.chars().any(char::is_control)),
        "Invalid breakpoint condition in {path}"
    );
    Ok(())
}

fn check_modules(
    root: &Path,
    entry: &str,
    lines: &[usize],
    modules: &[super::BreakpointFile],
) -> Result<()> {
    ensure!(
        modules.len() <= 15
            && lines.len() + modules.iter().map(|m| m.lines.len()).sum::<usize>() <= 100,
        "Limit breakpoints to 100 across 16 files"
    );
    let mut paths = std::collections::HashSet::from([Path::new(entry)]);
    for module in modules {
        ensure!(
            paths.insert(Path::new(&module.path)),
            "Duplicate breakpoint path"
        );
        check_module(root, entry, module)?;
    }
    Ok(())
}

fn debug(root: &Path, path: &str, text: &str, lines: &[usize]) -> Result<Command> {
    ensure!(
        catalog::can_debug(path),
        "Select a Python or Node entry file"
    );
    let length = text.lines().count();
    ensure!(valid_lines(lines, length), "Invalid breakpoint line");
    let mut command = if catalog::python(path) {
        let mut c = project_runtime(root, "python3")?;
        c.args(["-I", "-B", "-u", "-c", include_str!("debug.py")]);
        c
    } else {
        let mut c = project_runtime(root, "node")?;
        c.args(["-e", include_str!("debug.cjs")]);
        c
    };
    command
        .arg(format!("./{path}"))
        .arg(serde_json::to_string(lines)?);
    Ok(command)
}

fn validate_args(args: &[String]) -> Result<()> {
    ensure!(
        args.len() <= 64
            && args
                .iter()
                .all(|s| s.len() <= 2048 && !s.chars().any(char::is_control))
            && args.iter().map(String::len).sum::<usize>() <= 8192,
        "Provide up to 64 plain arguments, at most 2 KiB each and 8 KiB total"
    );
    Ok(())
}

fn profile(root: &Path, path: &str, args: &[String]) -> Result<Command> {
    ensure!(
        catalog::can_debug(path),
        "Select a Python or Node entry file"
    );
    validate_args(args)?;
    catalog::source(root, path)?;
    let mut command = if catalog::python(path) {
        let mut c = project_runtime(root, "python3")?;
        c.args(["-I", "-B", "-u", "-c", include_str!("cpu_profile.py")]);
        c
    } else {
        let mut c = project_runtime(root, "node")?;
        c.args(["-e", include_str!("profile.cjs")]);
        c
    };
    command
        .arg(format!("./{path}"))
        .arg(serde_json::to_string(args)?);
    Ok(command)
}

pub(super) fn prepare(root: &Path, request: Request) -> Result<Command> {
    let mut command = match request {
        Request::Task {
            path,
            program,
            args,
        } => super::project::task(root, &path, &program, args)?,
        Request::Profile { path, args } => profile(root, &path, &args)?,
        Request::Debug {
            path,
            lines,
            conditions,
            watches,
            args,
            skip_entry,
            modules,
        } => {
            check_modules(root, &path, &lines, &modules)?;
            validate_args(&args)?;
            ensure!(
                watches.len() <= 20
                    && conditions.keys().all(|s| valid_line_key(s, &lines))
                    && conditions
                        .values()
                        .chain(&watches)
                        .all(|s| s.len() <= 256 && !s.chars().any(char::is_control)),
                "Invalid watch or breakpoint condition"
            );
            let mut command = debug(root, &path, &catalog::source(root, &path)?, &lines)?;
            command.arg(serde_json::json!({"watches":watches,"conditions":conditions,"skipEntry":skip_entry,"args":args,"modules":modules}).to_string());
            command
        }
        Request::Test {
            path,
            runner,
            name,
            coverage,
        } => test(
            root,
            &path,
            &catalog::source(root, &path)?,
            runner,
            &name,
            coverage,
        )?,
    };
    command.env("CI", "true").env("NO_COLOR", "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    Ok(command)
}
