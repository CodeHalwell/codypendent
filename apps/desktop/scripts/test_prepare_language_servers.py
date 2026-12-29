import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("servers", Path(__file__).with_name("prepare-language-servers.py"))
servers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(servers)


class LanguageServerPackaging(unittest.TestCase):
    def test_prunes_optional_native_code_and_maps_but_keeps_types_and_licences(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            keep = ["typescript/lib/tsserver.js", "typescript/lib/lib.es5.d.ts", "pyright/LICENSE.txt",
                    "pyright/typeshed/module.pyi", servers.NESTED_TS + "typescript.js"]
            skip = ["watcher.node", "cli.js.map", servers.NESTED_TS + "tsserver.js"]
            for rel in keep + skip:
                file = root / rel
                file.parent.mkdir(parents=True, exist_ok=True)
                file.touch()
            servers.prune(root)
            self.assertTrue(all((root / rel).is_file() for rel in keep))
            self.assertFalse(any((root / rel).exists() for rel in skip))

    def test_requires_pinned_typescript_and_each_entrypoint(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(servers, "SOURCE", Path(temp)):
            root = servers.SOURCE
            (root / "entrypoints.json").write_text(json.dumps({"server": "node_modules/demo.js"}))
            (root / "package.json").write_text(json.dumps({"dependencies": {"typescript": "1.0.0"}}))
            modules = root / "node_modules"
            lib = modules / "typescript/lib"
            lib.mkdir(parents=True)
            for name in ("tsserver.js", "lib.es5.d.ts"):
                (lib / name).touch()
            package = lib.parent / "package.json"
            package.write_text('{"version":"2.0.0"}')
            with self.assertRaisesRegex(ValueError, "version"):
                servers.check(root)
            package.write_text('{"version":"1.0.0"}')
            with self.assertRaisesRegex(ValueError, "demo.js"):
                servers.check(root)
            (modules / "demo.js").touch()
            servers.check(root)


if __name__ == "__main__":
    unittest.main()
