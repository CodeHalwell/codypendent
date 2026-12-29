"""Local install policy tests. No real keychain, install or signing calls."""

import argparse
import importlib.util
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import call, patch

spec = importlib.util.spec_from_file_location("installer", Path(__file__).with_name("install-local-macos.py"))
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)
KEY = "AB" * 20
REQUIREMENT = f'identifier "com.codypendent.desktop" and certificate leaf = H"{KEY.lower()}"'


class LocalInstallTests(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.app = self.root / "Codypendent.app"
        self.pin = self.root / "fingerprint"
        self.pin.write_text(KEY + "\n")
        self.args = argparse.Namespace(check=False, adopt=None, desktop=None, cli=None, bundle=None, build=False)
        settings = patch.multiple(installer, PIN=self.pin, APP=self.app, BACKUPS=self.root)
        settings.start()
        self.addCleanup(settings.stop)
        self.plist = self.app / "Contents/Info.plist"
        self.plist.parent.mkdir(parents=True)
        self.plist.write_bytes(
            plistlib.dumps({"CFBundleIdentifier": installer.BUNDLE_ID, "CFBundleExecutable": installer.EXECUTABLE})
        )

    def test_exact_key_required_even_if_another_has_same_name(self):
        other = f'  1) {"C" * 40} "Codypendent Local Development"'
        with (
            patch.object(installer, "output", return_value=other),
            self.assertRaisesRegex(ValueError, "unavailable"),
        ):
            installer.identity(None)
        with patch.object(installer, "output", return_value=f'  1) {KEY} "Local" (CSSMERR_TP_NOT_TRUSTED)'):
            self.assertEqual(installer.identity(None), KEY)

    def test_missing_pin_never_guesses_and_adopt_never_rotates(self):
        with self.assertRaisesRegex(ValueError, "Already configured"):
            installer.identity("0" * 40)
        self.pin.unlink()
        with self.assertRaisesRegex(ValueError, "No signing identity"):
            installer.identity(None)
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            installer.identity("-")

    def test_bundle_must_have_product_id_and_real_executable_path(self):
        (self.app / "Contents/MacOS").symlink_to(self.root, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "symlink"):
            installer.check_bundle(self.app)
        (self.app / "Contents/MacOS").unlink()
        self.plist.write_bytes(
            plistlib.dumps({"CFBundleIdentifier": "other.app", "CFBundleExecutable": installer.EXECUTABLE})
        )
        with self.assertRaisesRegex(ValueError, "Codypendent"):
            installer.check_bundle(self.app)

    def test_verification_requires_stable_rule_and_evaluates_it(self):
        with patch.object(installer.sp, "run") as run, patch.object(installer, "output") as output:
            output.return_value = f'# designated => cdhash H"{KEY}"'
            with self.assertRaisesRegex(ValueError, "designated"):
                installer.verify(self.app, KEY)
            output.return_value = "designated => " + REQUIREMENT
            installer.verify(self.app, KEY)
            run.assert_called_with(
                [installer.CODESIGN, "--verify", "--strict", "-R=" + REQUIREMENT, self.app], check=True
            )

    def test_adoption_refuses_to_replace_existing_certificate_signature(self):
        with (
            patch.object(installer.sp, "run"),
            patch.object(installer, "output", return_value="Authority=Other"),
            self.assertRaisesRegex(ValueError, "ad hoc"),
        ):
            installer.verify(self.app, KEY, migrating=True)

    def test_busy_desktop_does_not_start_rebuild(self):
        self.args.build = True
        with (
            patch.object(installer, "identity", return_value=KEY),
            patch.object(installer, "verify"),
            patch.object(installer.sp, "run", return_value=installer.sp.CompletedProcess([], 0)),
            patch.object(installer, "build_desktop") as build,
            self.assertRaisesRegex(ValueError, "Close"),
        ):
            installer.install(self.args)
        build.assert_not_called()

    def test_signing_failure_cannot_replace_installed_app(self):
        with (
            patch.object(installer, "identity", return_value=KEY),
            patch.object(installer, "verify"),
            patch.object(installer, "check_bundle"),
            patch.object(installer, "require_idle"),
            patch.object(installer.sp, "run", side_effect=[None, None, OSError("signing failed")]),
            patch.object(installer, "swap") as swap,
            self.assertRaisesRegex(OSError, "signing failed"),
        ):
            installer.install(self.args)
        swap.assert_not_called()
        self.assertTrue(self.plist.is_file())
        self.assertEqual(list(self.root.glob("local-*")), [])

    def test_failed_post_install_verification_rolls_back(self):
        with (
            patch.object(installer, "identity", return_value=KEY),
            patch.object(installer, "verify", side_effect=[None, None, ValueError("failed final check")]),
            patch.object(installer, "check_bundle"),
            patch.object(installer, "require_idle"),
            patch.object(installer.sp, "run") as run,
            patch.object(installer, "swap") as swap,
        ):
            with self.assertRaisesRegex(ValueError, "failed final check"):
                installer.install(self.args)
            stage = swap.call_args_list[0].args[0]
            self.assertEqual(swap.call_args_list, [call(stage, self.app), call(stage, self.app)])
            run.assert_any_call(
                [installer.CODESIGN, "--force", "--sign", KEY, "--timestamp=none", stage], check=True
            )


if __name__ == "__main__":
    unittest.main()
