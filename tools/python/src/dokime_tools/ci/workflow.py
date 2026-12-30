# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"Own Provider Operations and Release Ordering Behind Project Tasks."

# === Imports === #

# Standard Library Imports
import argparse
import os
import subprocess
import sys
from pathlib import Path

# Third Party Imports
# Local Imports
from .. import policy
from ..process import spawn_flags
from ..release import guard
from . import bindings, cache_prune, mirror, nightly_freshness, nightly_report, release_mode, required, review, transport
from .matrices import SDK_LANGUAGES, SDKS

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def main(arguments: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run Provider Workflow Operations")
    parser.add_argument(
        "operation",
        choices=(
            "nightly-freshness",
            "nightly-version",
            "nightly-report",
            "release-mode",
            "review",
            "required",
            "mirror",
            "release-prepare",
            "release-tag",
            "release-verify",
            "rehearse",
            "bindings",
            "send",
            "receive",
            "summary",
            "prune-caches",
            "sdk",
        ),
    )
    parser.add_argument("--profile", choices=("dev", "release"), default="release")
    parser.add_argument("--target")
    parser.add_argument("--language", choices=("csharp", "cpp"))
    parser.add_argument("--stage-only", action="store_true")
    parser.add_argument("--channel", choices=("stable", "nightly"), default="stable")
    options = parser.parse_args(arguments)
    operation = options.operation
    if operation == "send":
        transport.send(options.profile)
        return 0
    if operation == "receive":
        transport.receive()
        return 0
    if operation == "prune-caches":
        return cache_prune.run()
    if operation == "summary":
        destination = os.environ.get("GITHUB_STEP_SUMMARY")
        if destination:
            summary = Path(destination)
            text = f"Execution Host Equivalence on Linux and Windows: {', '.join(SDKS[language] for language in SDK_LANGUAGES)}\n"
            previous = summary.read_text(encoding="utf-8") if summary.exists() else ""
            summary.write_text(previous + text, encoding="utf-8", newline="\n")
        return 0
    if operation == "sdk":
        if options.language is None:
            parser.error("Select SDK: Add --language csharp or cpp")
        language = "C#" if options.language == "csharp" else "C++"
        tools = ["dotnet"] if options.language == "csharp" else ["cmake", "ninja"]
        print(f"Install {language} SDK Tools", flush=True)
        result = subprocess.run(
            ["mise", "-C", f"sdk/{options.language}", "install", *tools],
            check=False,
            creationflags=spawn_flags(),
            stdin=sys.stdin,
            stdout=sys.stdout,
            stderr=sys.stderr,
        )
        if result.returncode:
            print(
                f"Install {language} SDK Tools Failed (Exit {result.returncode}): Fix the Tool Installation Error Above and Rerun mise run ci -- {operation} --language {options.language} --profile {options.profile}",
                file=sys.stderr,
                flush=True,
            )
            return result.returncode
        # One Job Checks, Builds and Tests Each SDK, So Its Native Dependencies Restore Once and Tests Never Wait on Product Builds.
        commands = ["check", "build", "test"]
        if options.language == "csharp":
            # Check Verifies Frozen Generation, so the Build Skips Regenerating.
            commands = ["restore", *commands]
        for command in commands:
            skip = ["--skip-deps"] if options.language == "csharp" and command == "build" else []
            invocation = ["mise", "-C", f"sdk/{options.language}", "run", "--output", "interleave", *skip, command]
            if options.language == "cpp":
                preset = "release" if options.profile == "release" else "tests"
                invocation += ["--", "--preset", preset]
                # Tests Compile Against a Downloaded SDK Package When One Is Present, Otherwise Against the Sources.
                packages = sorted(Path("target/sdk-cpp").glob("dokime-cpp-*")) if command != "check" else []
                if len(packages) > 1:
                    raise RuntimeError("Test C++ SDK: Keep One SDK Package in target/sdk-cpp")
                if packages:
                    invocation += ["--sdk-package", str(packages[0].resolve())]
                if command == "test":
                    invocation.append("--verbose")
            print(f"{command.title()} {language} SDK", flush=True)
            result = subprocess.run(
                invocation,
                check=False,
                creationflags=spawn_flags(),
                stdin=sys.stdin,
                stdout=sys.stdout,
                stderr=sys.stderr,
            )
            if result.returncode:
                print(
                    f"{command.title()} {language} SDK Failed (Exit {result.returncode}): Fix the Reported Error Above and Rerun {subprocess.list2cmdline(invocation)}",
                    file=sys.stderr,
                    flush=True,
                )
                return result.returncode
        return 0
    transport.receive()
    if operation == "nightly-version":
        from ..release import nightly

        nightly.version(Path.cwd())
        return 0
    if operation == "nightly-freshness":
        nightly_freshness.run()
    elif operation == "nightly-report":
        nightly_report.run()
    elif operation == "release-mode":
        release_mode.run()
    elif operation == "review":
        review.main()
    elif operation == "required":
        required.run()
    elif operation == "mirror":
        mirror.run()
    elif operation == "bindings":
        return bindings.run(options)
    else:
        from ..release import run

        if operation == "release-prepare":
            from ..release.prepare import NOTHING_TO_RELEASE

            status = run.main(["prepare"])
            if status == NOTHING_TO_RELEASE:
                print("Nothing warrants a release since the last tag; the release review is left as it is", flush=True)
                return 0
            if status:
                return 1
            from ..test import runners

            token = os.environ.get("GH_TOKEN", "")
            os.environ["GH_TOKEN"] = os.environ["RUNNER_GROUP_READ_TOKEN"]
            try:
                runners.main()
            finally:
                os.environ["GH_TOKEN"] = token
            return run.main(["review"])
        if operation == "release-tag":
            guard.check()
            return run.main(["tag"])
        if operation == "release-verify":
            if options.channel == "nightly":
                from ..release import nightly

                nightly.verify(policy.root())
                return 0
            return run.main(["verify"])
        args = ["rehearse", "--profile", options.profile, "--channel", options.channel]
        if options.target:
            args += ["--target", options.target]
        if options.stage_only:
            args += ["--stage-only"]
        return run.main(args)
    transport.send(options.profile)
    return 0


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    raise SystemExit(main())
