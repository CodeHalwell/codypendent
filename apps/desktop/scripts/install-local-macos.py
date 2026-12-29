#!/usr/bin/env python3
"""Sign and replace a local Codypendent install without changing its macOS identity."""

from __future__ import annotations

import argparse
import ctypes
import fcntl
import json
import os
import plistlib
import re
import shutil
import subprocess as sp
import sys
import tempfile
from pathlib import Path

DESKTOP = Path(__file__).resolve().parents[1]
APP = Path("/Applications/Codypendent.app")
BUNDLE_ID = "com.codypendent.desktop"
EXECUTABLE = "codypendent-desktop"
SUPPORT = Path.home() / "Library/Application Support"
PIN = SUPPORT / "Codypendent Signing/identity.sha1"
BACKUPS = SUPPORT / "Codypendent Backups"
CODESIGN = "/usr/bin/codesign"


def output(*args: str | Path) -> str:
    return sp.check_output(args, text=True, stderr=sp.STDOUT)


def identity(adopt: str | None) -> str:
    if adopt is not None:
        if PIN.exists():
            raise ValueError("Already configured. Refusing to replace the pinned identity.")
        fingerprint = adopt
    elif PIN.is_file():
        fingerprint = PIN.read_text().strip()
    else:
        raise ValueError("No signing identity configured. See the desktop README for --adopt.")
    if not re.fullmatch(r"[0-9a-fA-F]{40}", fingerprint):
        raise ValueError("Expected one full certificate fingerprint.")
    # Local self-signed certificates can appear under Matching, not Valid.
    # Match the exact certificate, never a display name or the first available key.
    fingerprint = fingerprint.upper()
    matches = output("/usr/bin/security", "find-identity", "-p", "codesigning")
    if not re.search(rf'^\s*\d+\)\s+{fingerprint}\s+"', matches, re.MULTILINE | re.IGNORECASE):
        raise ValueError("The pinned signing key is unavailable. Restore it before installing.")
    return fingerprint


def check_bundle(app: Path) -> None:
    for name in (
        "",
        "Contents",
        "Contents/Info.plist",
        "Contents/MacOS",
        "Contents/_CodeSignature",
        f"Contents/MacOS/{EXECUTABLE}",
        "Contents/MacOS/codypendent",
    ):
        if (app / name).is_symlink():
            raise ValueError(f"Unexpected symlink at {app / name}")
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != BUNDLE_ID or info.get("CFBundleExecutable") != EXECUTABLE:
        raise ValueError("Expected the Codypendent desktop bundle.")


def verify(app: Path, fingerprint: str, *, migrating: bool = False) -> None:
    check_bundle(app)
    sp.run([CODESIGN, "--verify", "--strict", "--deep", app], check=True)
    if migrating:
        if "Signature=adhoc" not in output(CODESIGN, "-dvvv", app).splitlines():
            raise ValueError("--adopt is only for migrating an ad hoc local build.")
        return
    requirement = f'identifier "{BUNDLE_ID}" and certificate leaf = H"{fingerprint.lower()}"'
    if f"designated => {requirement}" not in output(CODESIGN, "-dr", "-", app).splitlines():
        raise ValueError("The app's designated requirement differs from the pinned identity.")
    # Also evaluate it independently of the requirement declared by the app.
    sp.run([CODESIGN, "--verify", "--strict", f"-R={requirement}", app], check=True)


def build_desktop() -> Path:
    root = DESKTOP / "src-tauri"
    meta = sp.check_output(["cargo", "metadata", "--no-deps", "--format-version=1", "--locked"], cwd=root)
    target = Path(json.loads(meta)["target_directory"])
    sp.run(["npm", "run", "tauri:build", "--", "--no-bundle"], cwd=DESKTOP, check=True)
    return target / "release" / EXECUTABLE


def replace_binary(source: Path, dest: Path) -> None:
    if not source.is_file() or not os.access(source, os.X_OK):
        raise ValueError(f"Missing executable at {source}")
    arch = output("/usr/bin/lipo", "-archs", dest).strip()
    if not set(arch.split()).issubset(output("/usr/bin/lipo", "-archs", source).split()):
        raise ValueError(f"Expected {arch} in {source}")
    shutil.copy2(source, dest)


def require_idle() -> None:
    for name in (EXECUTABLE, "codypendent", "codypendentd"):
        if sp.run(["/usr/bin/pgrep", "-x", name], check=False, stdout=sp.DEVNULL).returncode != 1:
            raise ValueError(f"Close {name} before installing. Check runs before stopping the daemon.")


def swap(left: Path, right: Path) -> None:
    rename = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True).renamex_np
    rename.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
    if rename(os.fsencode(left), os.fsencode(right), 2):  # RENAME_SWAP
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def install(args: argparse.Namespace) -> None:
    fingerprint = identity(args.adopt)
    verify(APP, fingerprint, migrating=args.adopt is not None)
    if args.check:
        print(f"Verified {APP} and signing identity {fingerprint}")
        return
    require_idle()
    desktop = build_desktop() if args.build else args.desktop
    source = args.bundle or APP
    check_bundle(source)
    backup = Path(tempfile.mkdtemp(prefix="local-", dir=BACKUPS)) / "Codypendent.app.previous"
    staged = backup.with_name(APP.name)
    print(f"Staging in {staged.parent}", flush=True)
    # Only clean up our uninstalled copy. Once swapped, staged holds the
    # previous working app and must survive even an interrupted rollback.
    try:
        sp.run(["/bin/cp", "-cR", source, staged], check=True)
        check_bundle(staged)
        if desktop:
            replace_binary(desktop, staged / "Contents/MacOS" / EXECUTABLE)
        if args.cli:
            replace_binary(args.cli, staged / "Contents/MacOS/codypendent")
        sp.run([sys.executable, DESKTOP / "scripts/apple-release.py", "verify", staged], check=True)
        sp.run([CODESIGN, "--force", "--sign", fingerprint, "--timestamp=none", staged], check=True)
        verify(staged, fingerprint)
        require_idle()
    except BaseException:
        shutil.rmtree(staged.parent, ignore_errors=True)
        raise
    swap(staged, APP)
    try:
        verify(APP, fingerprint)
        if args.adopt:
            PIN.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            with PIN.open("x") as file:
                file.write(fingerprint + "\n")
    except BaseException:
        swap(staged, APP)
        raise
    staged.rename(backup)
    os.utime(APP)
    print(f"Installed {APP} using {fingerprint}\nPrevious app saved at {backup}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="verify the install without changing it")
    mode.add_argument("--build", action="store_true", help="build the desktop and reuse the installed runtime")
    mode.add_argument("--desktop", type=Path, help="prebuilt desktop executable")
    mode.add_argument("--bundle", type=Path, help="complete staged local app including all helpers")
    parser.add_argument("--cli", type=Path, help="also replace the CLI and daemon executable")
    parser.add_argument("--adopt", metavar="SHA1", help="migrate an existing ad hoc app once")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("The local installer requires macOS.")
    if args.check and (args.cli or args.adopt is not None):
        parser.error("--check cannot install or adopt an identity.")
    if not any(vars(args).values()):
        parser.error("Choose --check, --build, --desktop, --cli, --bundle or --adopt.")
    try:
        BACKUPS.mkdir(mode=0o700, parents=True, exist_ok=True)
        with (BACKUPS / ".install.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            install(args)
    except (OSError, ValueError, sp.CalledProcessError) as error:
        if isinstance(error, sp.CalledProcessError) and error.output:
            print(error.output, file=sys.stderr)
        parser.exit(1, f"Local install failed. {error}\n")


if __name__ == "__main__":
    main()
