import importlib.util
import json
import pathlib
import tempfile
import unittest

SCRIPTS = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location(
    "validate_web_extension", SCRIPTS / "validate-web-extension.py")
assert spec and spec.loader
validator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(validator)


class WebExtensionManifestTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = pathlib.Path(self.temporary.name)
        (self.root / "ui").mkdir()
        (self.root / "ui" / "entry.js").write_text("export function register() {}", encoding="utf-8")

    def manifest(self, **changes):
        data = {
            "name": "demo",
            "version": "0.1.0",
            "title": "Demo",
            "ui": "/extensions/demo/ui/entry.js",
            "assetsPrefix": "/extensions/demo",
            "apiPrefix": "/api/v1/extensions/demo",
            "capabilities": ["demo"],
        }
        data.update(changes)
        return data

    def test_valid_manifest(self):
        self.assertEqual(validator.validate_manifest(self.manifest(), root=self.root, name="demo"), [])

    def test_normalized_directory_name(self):
        (self.root / "ui.js").write_text("export function register() {}", encoding="utf-8")
        self.assertEqual(
            validator.validate_manifest(
                self.manifest(name="web-voice", ui="/extensions/web-voice/ui.js"),
                root=self.root, name="web_voice"), [])

    def test_default_ui_path(self):
        (self.root / "ui.js").write_text("export function register() {}", encoding="utf-8")
        self.assertEqual(
            validator.validate_manifest(self.manifest(ui=""), root=self.root, name="demo"), [])

    def test_rejects_name_mismatch(self):
        errors = validator.validate_manifest(self.manifest(name="other"), root=self.root, name="demo")
        self.assertTrue(any("does not match" in error for error in errors), errors)

    def test_rejects_unsafe_ui(self):
        for ui in (
            "https://example.org/ui.js",
            "/extensions/other/ui.js",
            "/extensions/demo/../outside.js",
            "/extensions/demo/%2e%2e/outside.js",
            "/extensions/demo/missing.js",
        ):
            errors = validator.validate_manifest(self.manifest(ui=ui), root=self.root, name="demo")
            self.assertTrue(errors, ui)

    def test_rejects_symlink(self):
        outside = self.root.parent / "outside.js"
        outside.write_text("export {}", encoding="utf-8")
        link = self.root / "alias.js"
        link.symlink_to(outside)
        errors = validator.validate_manifest(
            self.manifest(ui="/extensions/demo/alias.js"), root=self.root, name="demo")
        self.assertTrue(any("symlink" in error for error in errors), errors)

    def test_rejects_invalid_prefixes_and_capabilities(self):
        errors = validator.validate_manifest(
            self.manifest(apiPrefix="extensions/demo", capabilities="demo"),
            root=self.root, name="demo")
        self.assertTrue(any("apiPrefix" in error for error in errors), errors)
        self.assertTrue(any("capabilities" in error for error in errors), errors)


if __name__ == "__main__":
    unittest.main()
