# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Own the Complete Check and Review Test Matrices."""

# === Imports === #

# Standard Library Imports
from typing import Any

# Third Party Imports

# Local Imports

# Type Checking Imports


# === Public Exports === #

# === Constants === #

SDKS = {"rust": "Rust", "python": "Python", "csharp": "C#", "cpp": "C++"}
# CI Validates and Releases Ship Only These SDKs; C# and C++ Stay Buildable by Hand Until Their CI Is Repaired.
SDK_LANGUAGES = ("rust", "python", "csharp", "cpp")

CHECKS: tuple[dict[str, Any], ...] = (
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Repository",
        "command": "check -- --repository",
        "bootstrap": "[]",
        "inputs": "",
        "language": "repository",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 30,
        "work": "Host / Supply Chain",
        "command": "check -- --supply",
        "bootstrap": '["mise run ci:prerequisites -- --gui-packages"]',
        "inputs": "",
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 30,
        "work": "Host / Supply Chain",
        "command": "check -- --supply",
        "bootstrap": "[]",
        "inputs": "",
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "SDK / Python",
        "command": "check -- --language python",
        "bootstrap": "[]",
        "inputs": "",
        "language": "python",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Host",
        "command": "check -- --language rust",
        "bootstrap": '["mise run ci:prerequisites -- --gui-packages"]',
        "inputs": "",
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host",
        "command": "check -- --language rust",
        "bootstrap": "[]",
        "inputs": "",
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / C#",
        "command": "ci -- sdk --language csharp",
        "bootstrap": "[]",
        "inputs": "",
        "language": "csharp",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / C#",
        "command": "ci -- sdk --language csharp",
        "bootstrap": "[]",
        "inputs": "",
        "language": "csharp",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / C++",
        "command": "ci -- sdk --language cpp",
        "bootstrap": "[]",
        "inputs": "",
        "language": "cpp",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / C++",
        "command": "ci -- sdk --language cpp",
        "bootstrap": "[]",
        "inputs": "",
        "language": "cpp",
    },
)

TESTS: tuple[dict[str, Any], ...] = (
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / Python / Wheel",
        "command": "test -- --language python --wheel",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / Python / Wheel",
        "command": "test -- --language python --wheel",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "Host / Acceptance",
        "command": "test -- --language rust --layer acceptance",
        "bootstrap": '["mise run ci:prerequisites -- --gui-runtime"]',
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host / Acceptance",
        "command": "test -- --language rust --layer acceptance",
        "bootstrap": "[]",
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / Python / Unit",
        "command": "test -- --language python --layer unit",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / Python / Unit",
        "command": "test -- --language python --layer unit",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / Python / Integration",
        "command": "test -- --language python --layer integration",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / Python / Integration",
        "command": "test -- --language python --layer integration",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Host / Integration",
        "command": "test -- --language rust --layer integration",
        "bootstrap": '["mise run ci:prerequisites -- --gui-runtime"]',
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host / Integration",
        "command": "test -- --language rust --layer integration",
        "bootstrap": "[]",
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Host / System",
        "command": 'test -- --language rust --layer system --select "not package(dokime-runtime)"',
        "bootstrap": '["mise run ci:prerequisites -- --gui-runtime"]',
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-cli-{profile}-{platform}.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host / System",
        "command": 'test -- --language rust --layer system --select "not package(dokime-runtime)"',
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-cli-{profile}-{platform}.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    # The Host Tests of the C# and C++ Plugins Need Plugins This Run Does Not Hold: the C# One Would Cost Every Test Build About a
    # Minute, and the C++ One Comes From the C++ SDK Check, Which Only Nightly Waits For.
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Host / System / Execution",
        "nightly": False,
        "command": "test -- --artifact tests --package dokime-runtime --target system "
        '--filterset "not (test(csharp_plugin) or test(cpp_plugin))"',
        "bootstrap": '["mise run ci:prerequisites -- --gui-runtime"]',
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst","target/ci/build-product-python-{profile}-any.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host / System / Execution",
        "nightly": False,
        "command": "test -- --artifact tests --package dokime-runtime --target system "
        '--filterset "not (test(csharp_plugin) or test(cpp_plugin))"',
        "bootstrap": "[]",
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst","target/ci/build-product-python-{profile}-any.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-26.04",
        "minutes": 120,
        "work": "Host / Unit",
        "command": "test -- --language rust --layer unit",
        "bootstrap": '["mise run ci:prerequisites -- --gui-runtime"]',
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "Host / Unit",
        "command": "test -- --language rust --layer unit",
        "bootstrap": "[]",
        "archives": '["target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "rust",
    },
    {
        "platform": "unix",
        "runner": "ubuntu-22.04",
        "minutes": 120,
        "work": "SDK / Python / System",
        "command": "test -- --language python --layer system",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-cli-{profile}-{platform}.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
    {
        "platform": "windows",
        "runner": "windows-2025-vs2026",
        "minutes": 120,
        "work": "SDK / Python / System",
        "command": "test -- --language python --layer system",
        "bootstrap": "[]",
        "archives": '["target/ci/build-product-python-{profile}-any.tar.zst","target/ci/build-cli-{profile}-{platform}.tar.zst","target/ci/build-tests-{profile}-{platform}.tar.zst"]',
        "language": "python",
    },
)

# === Types === #

# === Classes === #

# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
