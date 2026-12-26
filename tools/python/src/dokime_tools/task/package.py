# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"Select Package Tasks from the Public Arguments."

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


def select(args: argparse.Namespace, languages: list[str], profile: list[str]) -> list[tuple[str, list[str]]]:
    options = profile + (["--target", args.target] if args.target else [])
    tasks = [(f"package:{language}", options) for language in languages]
    return tasks


# === Private Functions === #

# === Entry Point === #
