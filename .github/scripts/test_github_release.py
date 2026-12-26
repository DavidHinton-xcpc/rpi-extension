"""GitHub-only releases must be source-bound, opt-in and safe to retry."""
import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("github_release", Path(__file__).with_name("github-release.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class GitHubReleaseTests(unittest.TestCase):
    repository = "pi-rust/rpi-extension"
    source = "a" * 40
    tag = "demo-v1.2.3"

    def test_select_catalog_extensions_only_and_validate_repository(self):
        package = dict(id="demo", name="demo", version="1.2.3", repository=f"https://github.com/{self.repository}",
                       targets=[{"crate_types": ["cdylib"]}])
        metadata = dict(packages=[package], workspace_members=["demo"])
        catalog = [dict(name="demo", prebuilt_manifest="manifest")]
        self.assertEqual(release.select_tags(metadata, catalog, "all", self.repository), [self.tag])
        self.assertEqual(release.select_tags(metadata, catalog, "demo, demo", self.repository), [self.tag])
        for selection in ["", "not-in-catalog"]:
            with self.assertRaises(ValueError):
                release.select_tags(metadata, catalog, selection, self.repository)
        package["repository"] = "https://github.com/pi-rust/rpi-package"
        with self.assertRaises(ValueError):
            release.select_tags(metadata, catalog, "all", self.repository)

    def test_web_preview_is_skipped_in_all_and_rejected_when_requested(self):
        fields = dict(repository=f"https://github.com/{self.repository}", targets=[{"crate_types": ["cdylib"]}])
        web = dict(id="web", name="rpi-web", version="0.1.112-preview", **fields)
        demo = dict(id="demo", name="demo", version="1.2.3", **fields)
        metadata = dict(packages=[web, demo], workspace_members=["web", "demo"])
        catalog = [dict(name=p["name"], prebuilt_manifest="manifest") for p in metadata["packages"]]
        self.assertEqual(release.select_tags(metadata, catalog, "all", self.repository), [self.tag])
        with self.assertRaisesRegex(ValueError, "Web preview workflow"):
            release.select_tags(metadata, catalog, "demo,rpi-web", self.repository)
        demo["version"] = "1.2.3-invalid"
        with self.assertRaisesRegex(ValueError, "Expected a stable package version"):
            release.select_tags(metadata, catalog, "all", self.repository)

    def test_extension_preview_versions_are_skipped_in_all_and_rejected_when_requested(self):
        fields = dict(repository=f"https://github.com/{self.repository}", targets=[{"crate_types": ["cdylib"]}])
        voice = dict(id="vi", name="rpi-voice-input", version="0.1.0-voice.2", **fields)
        demo = dict(id="demo", name="demo", version="1.2.3", **fields)
        metadata = dict(packages=[voice, demo], workspace_members=["vi", "demo"])
        catalog = [dict(name=p["name"], prebuilt_manifest="manifest") for p in metadata["packages"]]
        self.assertEqual(release.select_tags(metadata, catalog, "all", self.repository), [self.tag])
        with self.assertRaisesRegex(ValueError, "Preview package rpi-voice-input"):
            release.select_tags(metadata, catalog, "rpi-voice-input", self.repository)

    def test_empty_prepare_fails_without_touching_github(self):
        with mock.patch.object(release, "api") as api:
            with self.assertRaisesRegex(ValueError, "No stable extension releases selected"):
                release.prepare(self.repository, [], self.source)
            api.assert_not_called()

    def test_reject_tag_collision_before_any_mutation(self):
        with mock.patch.object(release, "api", return_value={"object": {"type": "commit", "sha": "b" * 40}}), \
                mock.patch.object(release.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "Immutable tag"):
                release.prepare(self.repository, [self.tag], self.source)
            run.assert_not_called()

    def test_new_release_is_draft_and_tag_is_exact_source(self):
        with mock.patch.object(release, "api", return_value=None), \
                mock.patch.object(release, "release", return_value=None), \
                mock.patch.object(release.subprocess, "run") as run:
            release.prepare(self.repository, [self.tag], self.source)
            commands = [call.args[0] for call in run.call_args_list]
            self.assertIn(f"sha={self.source}", commands[0])
            self.assertIn("--draft", commands[1])
            self.assertIn("--verify-tag", commands[1])

    def test_retry_existing_release_never_moves_tag(self):
        with mock.patch.object(release, "check_tags", return_value={self.tag}), \
                mock.patch.object(release, "release", return_value={"draft": True}), \
                mock.patch.object(release.subprocess, "run") as run:
            release.prepare(self.repository, [self.tag], self.source)
            run.assert_not_called()

    def test_annotated_tag_is_peeled(self):
        with mock.patch.object(release, "api", side_effect=[
                {"object": {"type": "tag", "sha": "c" * 40}},
                {"object": {"type": "commit", "sha": self.source}}]):
            self.assertEqual(release.check_tags(self.repository, [self.tag], self.source), {self.tag})

    def test_finalize_requires_all_manifests_before_any_publication(self):
        with mock.patch.object(release, "check_tags", return_value={self.tag, "other-v1.0.0"}), \
                mock.patch.object(release, "release", side_effect=[
                    {"draft": True, "assets": [{"name": "rpi-extension.json"}]},
                    {"draft": True, "assets": []}]), \
                mock.patch.object(release.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "manifest missing"):
                release.finalize(self.repository, [self.tag, "other-v1.0.0"], self.source)
            run.assert_not_called()

    def test_finalize_publishes_validated_draft_without_setting_latest(self):
        with mock.patch.object(release, "check_tags", return_value={self.tag}), \
                mock.patch.object(release, "release", return_value={"draft": True, "assets": [{"name": "rpi-extension.json"}]}), \
                mock.patch.object(release.subprocess, "run") as run:
            release.finalize(self.repository, [self.tag], self.source)
            self.assertIn("--draft=false", run.call_args.args[0])
            self.assertIn("--latest=false", run.call_args.args[0])

    def test_finalize_rejects_missing_tag(self):
        with mock.patch.object(release, "check_tags", return_value=set()), \
                mock.patch.object(release.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "tags are missing"):
                release.finalize(self.repository, [self.tag], self.source)
            run.assert_not_called()

    def test_release_lookup_finds_drafts_and_distinguishes_network_failure(self):
        for draft in [True, False]:
            result = subprocess.CompletedProcess([], 0, '{"isDraft": ' + str(draft).lower() + ', "assets": []}', "")
            with mock.patch.object(release.subprocess, "run", return_value=result) as run:
                self.assertEqual(release.release(self.repository, self.tag)["draft"], draft)
                self.assertIn("view", run.call_args.args[0])
        with mock.patch.object(release.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, "", "release not found\n")):
            self.assertIsNone(release.release(self.repository, self.tag))
        with mock.patch.object(release.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, "", "timeout")):
            with self.assertRaises(RuntimeError):
                release.release(self.repository, self.tag)

    def test_finalize_pipeline_propagates_python_failures(self):
        workflow = Path(__file__).parents[1] / "workflows/release-github.yml"
        self.assertIn("        shell: bash\n", workflow.read_text())
        result = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", "false | cat"], capture_output=True)
        self.assertNotEqual(result.returncode, 0)

    def test_network_errors_are_not_treated_as_missing_tags(self):
        for stderr, expected in [("gh: Not Found (HTTP 404)", None), ("timeout", RuntimeError)]:
            with mock.patch.object(release.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, "", stderr)):
                if expected is None:
                    self.assertIsNone(release.api("example", missing_ok=True))
                else:
                    with self.assertRaises(expected):
                        release.api("example", missing_ok=True)


if __name__ == "__main__":
    unittest.main()
