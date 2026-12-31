# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Prove Impact Selection, Complete Comparisons and Required Results Deterministically."""

# === Imports === #

# Standard Library Imports
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest.mock import patch

# Third Party Imports
# Local Imports
from dokime_tools.ci import impact, required, review
from dokime_tools.test import policy

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ImpactTests(unittest.TestCase):
    def test_path_order_and_duplicates_preserve_the_plan(self) -> None:
        cases = (
            ["README.md"],
            ["sdk/rust/README.md"],
            ["docs/assets/navigation.svg"],
            ["openspec/changes/example/tasks.md", "openspec/config.yaml"],
            ["sites/docs/pnpm-lock.yaml"],
            ["sdk/python/src/dokime_sdk/client.py"],
            ["sdk/python/uv.lock"],
            ["sdk/csharp/src/Dokime/Client.cs"],
            ["sdk/csharp/src/Dokime/packages.lock.json"],
            ["sdk/cpp/include/dokime/client.hpp"],
            ["sdk/cpp/vcpkg.json"],
            ["crates/dokime-desktop/src/lib.rs"],
            ["crates/dokime-report/src/lib.rs"],
            ["crates/dokime-runtime/src/lib.rs"],
            ["sdk/rust/src/lib.rs"],
            ["sdk/rust/tests/consumer/Cargo.lock"],
            ["sdk/rust/tests/fixtures/secrets.rs"],
            ["crates/dokime-runtime/tests/system/fixtures.rs"],
            ["sdk/tests/fixtures/csharp/SystemPlugin/Plugin.cs"],
            ["sdk/tests/fixtures/cpp/main.cpp"],
            ["proto/dokime/client.proto"],
            ["protocol/desktop.toml"],
            ["target-descriptors.bin"],
            ["Cargo.lock"],
            ["uv.lock", "mise.lock"],
            ["rust-toolchain.toml"],
            ["mise.toml"],
            ["tools/python/src/dokime_tools/ci/tasks.py"],
            [".github/workflows/validate-test.yml"],
            [".github/actions/setup/action.yml"],
            ["new-component/input.dat"],
            ["docs/index.md", "sdk/cpp/src/client.cpp"],
            ["sdk/csharp/src/Dokime/Client.cs", "sdk/python/src/dokime_sdk/client.py"],
        )
        for paths in cases:
            with self.subTest(paths=paths):
                classes = impact.classify(paths)
                result = impact.plan(classes, "review")
                reversed_result = impact.plan(impact.classify([*reversed(paths), *paths]), "review")
                self.assertEqual(result, reversed_result)

    def test_event_eligibility_and_complete_validation(self) -> None:
        for classes in (impact.classify(["README.md"]), impact.classify(["unknown"])):
            for event in ("full",) if classes == frozenset({"docs"}) else ("release", "nightly", "full"):
                with self.subTest(event=event, classes=classes):
                    # Only a Merged Release Review Rehearses Publication.
                    expected = set(impact.JOBS) if event == "release" else set(impact.JOBS) - {"rehearsal"}
                    self.assertEqual(set(impact.plan(classes, event)["selected"]), expected)
            for event in ("closed", "draft"):
                self.assertEqual(impact.plan(classes, event)["selected"], [])
        self.assertEqual(impact.plan(impact.classify(["README.md"]), "push")["selected"], ["build_docs"])
        for paths in (None, [], ["../outside"], ["/absolute"], ["crates\\runtime\\lib.rs"]):
            self.assertEqual(impact.classify(paths), frozenset({"all"}))

    def test_documentation_only_selects_no_product_jobs_for_each_event(self) -> None:
        documentation = (
            "package.json",
            "pnpm-lock.yaml",
            "pnpm-workspace.yaml",
            "biome.json",
            "README.md",
            "sdk/rust/README.md",
            "sdk/python/README.md",
            "sdk/csharp/README.md",
            "sdk/cpp/README.md",
            "openspec/config.yaml",
            "sites/docs/package.json",
            "sites/docs/pnpm-lock.yaml",
            "sites/other/index.html",
            "docs/screenshots/hero-light.png",
            "tools/python/src/dokime_tools/docs/image.py",
            "tools/python/src/dokime_tools/ci/impact.py",
        )
        cases = [[path] for path in documentation] + [list(documentation)]
        for event in ("review", "push", "release", "nightly"):
            for paths in cases:
                with self.subTest(event=event, paths=paths):
                    result = impact.plan(impact.classify(paths), event)
                    self.assertEqual(result["selected"], ["build_docs"])
                    mixed = impact.plan(impact.classify([*paths, "crates/dokime-runtime/src/lib.rs"]), event)
                    self.assertTrue(mixed["build_product"])
                    self.assertTrue(mixed["check"])
                    self.assertTrue(mixed["test"])

    def test_event_metadata_selects_full_release_and_safe_fallback(self) -> None:
        cases = (
            ("workflow_dispatch", {}, "full"),
            ("pull_request", {}, "review"),
            ("pull_request", {"pull_request": None}, "review"),
            ("pull_request", {"pull_request": {"head": None}}, "review"),
            ("pull_request", {"pull_request": {"draft": True}}, "draft"),
            # A Release Review Holds Only the Version and Changelog; Its Merge Is Validated in Full.
            ("pull_request", {"pull_request": {"head": {"ref": "release/v1.2.3"}}}, "draft"),
            ("pull_request", {"action": "closed", "pull_request": {"draft": True}}, "closed"),
        )
        for name, event, expected in cases:
            with self.subTest(name=name, event=event):
                self.assertEqual(impact._event(name, event), expected)

    def test_the_merged_branch_and_not_the_title_makes_a_release(self) -> None:
        sha = "a" * 40
        for branch, repository, expected in (
            ("release/v1.2.3", "example/dokime", "release"),
            ("release/v1.2.3", "fork/dokime", "push"),
            ("fix/release/v1.2.3", "example/dokime", "push"),
        ):
            head = {"ref": branch, "repo": {"full_name": repository}}
            merged = {"merged_at": "now", "merge_commit_sha": sha, "base": {"ref": "dev"}, "head": head}
            event = {"after": sha, "head_commit": {"message": "chore(release): prepare v1.2.3 (#7)" if expected == "push" else "edited"}}
            with (
                self.subTest(branch=branch, repository=repository),
                patch.dict(os.environ, {"GITHUB_REPOSITORY": "example/dokime"}),
                patch.object(review, "pages", side_effect=[[], [merged]]),
                patch.object(review.time, "sleep"),
            ):
                self.assertEqual(impact._event("push", event), expected)
                self.assertEqual(impact.plan(frozenset({"all"}), expected)["release"], expected == "release")
        with patch.object(review, "pages", return_value=[]), patch.object(review.time, "sleep"), self.assertRaisesRegex(ValueError, sha):
            impact._event("push", {"after": sha})

    def test_matrices_keep_platforms_and_each_artifact_producer(self) -> None:
        for path in ("sdk/python/uv.lock", "sdk/csharp/mise.toml", "sdk/cpp/vcpkg.json", "crates/dokime-desktop/Cargo.toml", "Cargo.lock"):
            result = impact.plan(impact.classify([path]), "review")
            rows = result["test_matrix"]["include"]
            for language in {row["language"] for row in rows}:
                platforms = {row["platform"] for row in rows if row["language"] == language}
                self.assertEqual(platforms, {"unix", "windows"})
            for row in rows:
                for archive in json.loads(row["archives"]):
                    if "build-product-python-" in archive:
                        self.assertTrue(result["build_python"])
                    if "build-cli-" in archive:
                        self.assertTrue(result["build_product"])
                    if "build-tests-" in archive:
                        self.assertTrue(result["build_tests"])

    def test_native_sdk_changes_select_their_matrix_rows(self) -> None:
        for language, path in (("csharp", "sdk/csharp/src/Dokime/Client.cs"), ("cpp", "sdk/cpp/vcpkg.json")):
            for event in ("review", "nightly", "full"):
                with self.subTest(language=language, event=event):
                    result = impact.plan(impact.classify([path]), event)
                    rows = result["check_matrix"]["include"] + result["test_matrix"]["include"]
                    self.assertLessEqual({row["language"] for row in rows}, impact.LANGUAGES)
                    # The SDK's Own Tests Run in Its Check Row, So a Review Selects No Product Tests.
                    self.assertEqual(result["test"], event != "review")

    def test_host_changes_leave_the_native_sdks_to_their_own_reviews(self) -> None:
        for path in ("crates/dokime-runtime/src/lib.rs", "plugins/sidecars/obc/src/main.rs", "sdk/rust/src/lib.rs"):
            for event, expected in (("review", []), ("push", ["cpp", "csharp"]), ("full", ["cpp", "csharp"])):
                with self.subTest(path=path, event=event):
                    result = impact.plan(impact.classify([path]), event)
                    self.assertEqual(result["sdks"], expected)
                    checked = {row["language"] for row in result["check_matrix"]["include"]}
                    self.assertEqual(checked & impact.NATIVE_SDKS, set(expected))
        for path in ("Cargo.lock", "proto/dokime/host/v1/files.proto", "sdk/cpp/vcpkg.json"):
            with self.subTest(path=path):
                self.assertIn("cpp", impact.plan(impact.classify([path]), "review")["sdks"])

    def test_diff_decoder_keeps_deletions_and_both_rename_sides(self) -> None:
        paths = impact.diff_paths(b"R100\0sdk/python/old.py\0sdk/cpp/new.cpp\0D\0README.md\0A\0file with space.py\0")
        self.assertEqual(paths, ["sdk/python/old.py", "sdk/cpp/new.cpp", "README.md", "file with space.py"])
        for data in (b"", b"M\0README.md", b"R100\0old\0", b"X-unknown\0file\0", b"D\0\0", b"M\0\xff\0"):
            with self.subTest(data=data), self.assertRaises((ValueError, UnicodeError)):
                impact.diff_paths(data)

    def test_comparison_adapter_uses_merge_base_or_exact_push_pair(self) -> None:
        base, head, ancestor = "a" * 40, "b" * 40, "c" * 40
        for name, event, expected_base in (
            ("pull_request", {"pull_request": {"base": {"sha": base}, "head": {"sha": head}}}, ancestor),
            ("push", {"before": base, "after": head}, base),
        ):

            def git(directory: Path, *arguments: str) -> bytes:
                if arguments[0] == "merge-base":
                    return ancestor.encode() + b"\n"
                if arguments[0] == "diff":
                    return b"D\0README.md\0R050\0sdk/python/old.py\0sdk/cpp/new.cpp\0"
                return b""

            with self.subTest(name=name), patch.object(impact, "_git", side_effect=git) as command:
                paths = impact.changed_paths(event, name, Path("checkout"))
            self.assertEqual(paths, ["README.md", "sdk/python/old.py", "sdk/cpp/new.cpp"])
            self.assertEqual(command.call_args.args[-3:], (expected_base, head, "--"))
            commands = [call.args[1] for call in command.call_args_list]
            self.assertEqual(commands.count("merge-base"), int(name == "pull_request"))

    def test_dev_push_covers_every_commit_since_the_last_validated_one(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        try:
            directory = Path(temporary.name)

            def git(*arguments: str) -> str:
                identity = ("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false")
                command = ["git", *identity, *arguments]
                return subprocess.run(command, cwd=directory, check=True, capture_output=True, text=True).stdout.strip()

            def commit(path: str) -> str:
                file = directory / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(path)
                git("add", "--all")
                git("commit", "--quiet", "--message", path)
                return git("rev-parse", "HEAD")

            def run(sha: str, conclusion: str = "success", event: str = "push") -> dict[str, str]:
                return {"head_sha": sha, "conclusion": conclusion, "event": event}

            git("init", "--quiet")
            start = commit("README.md")
            code = commit("crates/dokime-runtime/src/lib.rs")
            docs = commit("docs/guide.md")
            head = commit("docs/other.md")
            code_jobs = impact.plan(impact.classify(["crates/dokime-runtime/src/lib.rs", "docs/guide.md"]), "push")["selected"]
            everything = impact.plan(impact.classify(None), "push")["selected"]
            cases: tuple[tuple[str, str, list[dict[str, str]], list[str]], ...] = (
                ("cancelled code run", docs, [run(code, "cancelled"), run(start)], code_jobs),
                ("failed code run", docs, [run(code, "failure"), run(start)], code_jobs),
                ("cancelled code and docs runs", head, [run(docs, "cancelled"), run(code, "cancelled"), run(start)], code_jobs),
                ("validated code run", docs, [run(code), run(start)], ["build_docs"]),
                ("nearest commit in any run order", docs, [run(start), run(code)], ["build_docs"]),
                ("scheduled run", docs, [run(code, event="schedule")], ["build_docs"]),
                ("docs run that covered the code", head, [run(docs), run(code, "cancelled")], ["build_docs"]),
                ("review from a branch named dev", docs, [run(code, event="pull_request"), run(start)], code_jobs),
                ("rerun of a validated commit", docs, [run(docs), run(start)], code_jobs),
                ("rewritten history", docs, [run("f" * 40)], everything),
                ("no validated run", docs, [], everything),
            )
            payload, output = directory / "event.json", directory / "output"
            environment = {"GITHUB_EVENT_NAME": "push", "GITHUB_EVENT_PATH": str(payload), "GITHUB_OUTPUT": str(output)}
            for name, after, runs, expected in cases:
                with (
                    self.subTest(name=name),
                    patch.dict(os.environ, environment),
                    patch.object(Path, "cwd", return_value=directory),
                    patch.object(review, "request", return_value={"workflow_runs": runs}),
                    patch.object(review, "release_merge", return_value=False),
                ):
                    payload.write_text(json.dumps({"before": git("rev-parse", after + "^"), "after": after}))
                    output.unlink(missing_ok=True)
                    self.assertEqual(impact.main([]), 0)
                    outputs = dict(line.split("=", 1) for line in output.read_text().splitlines())
                    self.assertEqual(json.loads(outputs["selected"]), expected)
        finally:
            temporary.cleanup()

    def test_unreadable_run_list_leaves_no_validated_base(self) -> None:
        for failure in (
            OSError("offline"),
            subprocess.CalledProcessError(1, ["gh"]),
            subprocess.TimeoutExpired(["gh"], 1),
            KeyError("runs"),
        ):
            with self.subTest(failure=failure), patch.object(review, "request", side_effect=failure):
                self.assertIsNone(impact.validated_base({"after": "a" * 40}, Path("checkout")))

    def test_comparison_failures_select_every_eligible_job(self) -> None:
        event = {"before": "a" * 40, "after": "b" * 40}
        for failure in (OSError("unavailable"), subprocess.CalledProcessError(1, ["git"]), ValueError("truncated")):
            with patch.object(impact, "_git", side_effect=failure):
                self.assertIsNone(impact.changed_paths(event, "push", Path("checkout")))
        for event in ({}, {"before": "0" * 40, "after": "b" * 40}, {"before": "missing", "after": "b" * 40}):
            with patch.object(impact, "_git") as command:
                self.assertIsNone(impact.changed_paths(event, "push", Path("checkout")))
                command.assert_not_called()

    def test_cli_outputs_are_json_and_missing_event_data_falls_back(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        try:
            output = Path(temporary.name) / "output"
            environment = {"GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_OUTPUT": str(output)}
            with patch.dict(os.environ, environment, clear=True):
                self.assertEqual(impact.main([]), 0)
            outputs = {key: json.loads(value) for key, value in (line.split("=", 1) for line in output.read_text().splitlines())}
            self.assertEqual(outputs, impact.plan(impact.classify(None), "full"))
        finally:
            temporary.cleanup()

    def test_merged_release_review_selects_every_job_whatever_it_changed(self) -> None:
        with (
            patch.dict(os.environ, {"GITHUB_EVENT_NAME": "push"}, clear=True),
            patch.object(impact, "_event", return_value="release"),
            patch.object(impact, "changed_paths") as compare,
            patch.object(impact, "plan", wraps=impact.plan) as plan,
        ):
            self.assertEqual(impact.main([]), 0)
            compare.assert_not_called()
            plan.assert_called_once_with(frozenset({"all"}), "release")

    def test_nightly_uses_the_product_tag_base_for_docs_and_subsequent_product_changes(self) -> None:
        base, head = "a" * 40, "b" * 40
        environment = {"GITHUB_SHA": head}
        for paths, product in ((["docs/guide.md"], False), (["docs/guide.md", "sdk/rust/src/lib.rs"], True)):
            with (
                self.subTest(paths=paths),
                patch.dict(os.environ, environment, clear=True),
                patch.object(impact, "changed_paths", return_value=paths) as compare,
                patch.object(impact, "plan", wraps=impact.plan) as plan,
            ):
                self.assertEqual(impact.main(["--event", "nightly", "--base", base]), 0)
                compare.assert_called_once_with({"before": base, "after": head}, "push", Path.cwd())
                plan.assert_called_once_with(impact.classify(paths), "nightly")
            selected = impact.plan(impact.classify(paths), "nightly")
            self.assertEqual(selected["product"], product)
            self.assertTrue(selected["build_docs"])

    def test_required_result_table_rejects_unplanned_or_missing_proof(self) -> None:
        plan = impact.plan(impact.classify(["sdk/cpp/src/plugin.cpp"]), "review")
        baseline: dict[str, Any] = {name: {"result": "success" if plan[name] else "skipped"} for name in impact.JOBS}
        baseline["impact"] = {"result": "success", "outputs": {key: json.dumps(plan[key]) for key in ("selected", "skipped")}}
        self.assertEqual(required.failures(baseline), [])
        for name, selected in (("check", True), ("package", False)):
            for result in ("success", "skipped", "failure", "cancelled", "", None):
                results = {**baseline, name: {"result": result}}
                expected = [] if result == "success" or result == "skipped" and not selected else [name]
                with self.subTest(name=name, result=result):
                    self.assertEqual(required.failures(results), expected)
            results = dict(baseline)
            del results[name]
            self.assertEqual(required.failures(results), [name])
        for planner in ({}, {"result": "failure"}, {"result": "cancelled"}, {"result": "skipped"}, {"result": "success", "outputs": {}}):
            self.assertEqual(required.failures({**baseline, "impact": planner}), ["impact"])
        for selected, skipped in (([], []), (["check"], list(impact.JOBS)), (["unknown"], []), (None, [])):
            planner = {"result": "success", "outputs": {"selected": json.dumps(selected), "skipped": json.dumps(skipped)}}
            self.assertEqual(required.failures({**baseline, "impact": planner}), ["impact"])

    def test_expected_lanes_are_independent_of_task_names(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        try:
            directory = Path(temporary.name)
            (directory / "tools").mkdir()
            path = directory / "tools/project.toml"
            path.write_text('[conventions.testing]\nexpected_lanes = ["rust:unit", "python:system"]\n')
            self.assertEqual(policy.lanes(directory), [("unit", "rust"), ("system", "python")])
            for declaration in ('["rust:unit", "rust:unit"]', '["unknown:unit"]', '"rust:unit"'):
                path.write_text("[conventions.testing]\nexpected_lanes = " + declaration)
                with self.assertRaises(policy.TestError):
                    policy.lanes(directory)
        finally:
            temporary.cleanup()


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    unittest.main()
