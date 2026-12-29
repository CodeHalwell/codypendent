#!/usr/bin/env python3
"""Install the locked, portable language servers for Tauri."""
from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

DESKTOP = Path(__file__).resolve().parents[1]
SOURCE = DESKTOP / "language-servers"
RESOURCE = DESKTOP / "src-tauri/resources/language-servers"
SKIP = {".map", ".node", ".tsbuildinfo", ".flow", ".mts", ".cts"}
NESTED_TS = "vscode-langservers-extracted/node_modules/typescript/lib/"


def omit(path: Path) -> bool:
    if path.suffix in SKIP:
        return True
    if path.suffix == ".ts":
        return "typescript" not in path.parts or not path.name.startswith("lib.")
    # The extracted HTML server only requires the TypeScript library.
    if path.as_posix().startswith(NESTED_TS):
        return path.suffix == ".js" and path.name != "typescript.js"
    return path.name in {".package-lock.json", "_tsc.js", "vscode-markdown-language-server"}


def prune(root: Path) -> None:
    for file in root.rglob("*"):
        if file.is_symlink():
            raise ValueError(f"Unexpected symlink in language servers: {file}")
        if file.is_dir():
            continue
        if omit(file.relative_to(root)):
            file.unlink()
        elif file.suffix.lower() in {".so", ".dll", ".dylib", ".exe"} or file.stat().st_nlink != 1:
            raise ValueError(f"Unexpected native executable or hard link: {file}")
        elif file.stat().st_mode & 0o111:
            file.chmod(0o644)


def check(root: Path) -> None:
    entries = json.loads((root / "entrypoints.json").read_text())
    if not entries or entries != json.loads((SOURCE / "entrypoints.json").read_text()):
        raise ValueError("Language server manifest does not match the pinned set")
    modules = root / "node_modules"
    if modules.is_symlink():
        raise ValueError("Expected local language server resources")
    for dependency, version in json.loads((SOURCE / "package.json").read_text())["dependencies"].items():
        installed = json.loads((modules / dependency / "package.json").read_text())
        if installed["version"] != version:
            raise ValueError(f"Wrong bundled language server version for {dependency}")
    for name in [*entries.values(), "node_modules/typescript/lib/tsserver.js",
                 "node_modules/typescript/lib/lib.es5.d.ts"]:
        path = (root / name).resolve()
        if not path.is_relative_to(modules.resolve()) or not path.is_file():
            raise ValueError(f"Missing language server entry: {name}")
    print(f"Verified {len(entries)} language server entry points in {root}")


def prepare(dev: bool) -> None:
    RESOURCE.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".language-servers-", dir=RESOURCE.parent) as tmp:
        staged = Path(tmp) / "language-servers"
        staged.mkdir()
        for name in ("package.json", "package-lock.json", "entrypoints.json"):
            shutil.copyfile(SOURCE / name, staged / name)
        subprocess.run([shutil.which("npm") or "npm", "ci", "--ignore-scripts", "--omit=optional",
                        "--omit=dev", "--no-bin-links", "--no-audit", "--no-fund", "--prefer-offline"],
                       cwd=staged, check=True)
        prune(staged / "node_modules")
        check(staged)
        if RESOURCE.exists():
            RESOURCE.rename(Path(tmp) / "previous")
        staged.rename(RESOURCE)
        if dev:
            modules = SOURCE / "node_modules"
            if modules.exists():
                modules.rename(Path(tmp) / "dev-previous")
            shutil.copytree(RESOURCE / "node_modules", modules)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dev", action="store_true")
    parser.add_argument("--verify", type=Path, metavar="DIR")
    args = parser.parse_args()
    if args.verify:
        check(args.verify)
    else:
        prepare(args.dev)
