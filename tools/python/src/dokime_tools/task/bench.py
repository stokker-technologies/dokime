# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"Select Bench Tasks from the Public Arguments."

# === Imports === #

# Standard Library Imports
import argparse

# Third Party Imports

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def select(args: argparse.Namespace, parser: argparse.ArgumentParser) -> list[tuple[str, list[str]]]:
    if args.language not in (None, "rust"):
        parser.error("benchmarks are native Rust")
    options = ["--refresh-baseline"] if args.refresh_baseline else []
    if args.once:
        options += ["--once"]
    if args.binary:
        options += ["--binary", args.binary]
    if args.select:
        options += ["--select", args.select]
    return [(f"bench:rust:{tier}", options) for tier in ([args.tier] if args.tier else ["micro", "system"])]


# === Private Functions === #

# === Entry Point === #
