use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
    let root = "../../evals/tasks/core";
    println!("cargo:rerun-if-changed={root}");
    let mut paths: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "json"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    let json = paths
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("core.json"),
        format!("[{json}]"),
    )
    .unwrap();
}
