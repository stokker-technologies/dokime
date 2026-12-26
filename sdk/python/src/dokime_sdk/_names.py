# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Identifiers and Labels Derived From Declaration Names"""

# === Imports === #

# Standard Library Imports
import re

# Third Party Imports
# Local Imports
# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def build_identifier(
    name: str, explicit: str | None = None, *, prefix: str | None = None, root: str | None = None, class_name: bool = False
) -> str:
    if explicit is not None:
        local = explicit
    else:
        if class_name:
            name = re.sub(r"(?:TestTemplate|Plugin|Suite)$", "", name)
        name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
        name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
        local = name.lower()
    if not re.fullmatch(r"[a-z0-9_]+(?:\.[a-z0-9_]+)*", local):
        raise ValueError("Build Plugin: Supply Nonempty Lowercase Declaration Identifier Segments")
    if explicit is not None and (root or prefix) and local.startswith(f"{root or prefix}."):
        return local
    return f"{prefix}.{local}" if prefix else local


def build_label(name: str) -> str:
    name = re.sub(r"(?:TestTemplate|Plugin|Suite)$", "", name)
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1 \2", name)
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", name)
    words = name.replace("_", " ").split()
    minor = {"a", "an", "the", "and", "but", "or", "nor", "as", "at", "by", "for", "in", "of", "on", "per", "to", "via"}
    return " ".join(
        word if word.isupper() else word.lower() if 0 < index < len(words) - 1 and word.lower() in minor else word.capitalize()
        for index, word in enumerate(words)
    )


# === Private Functions === #

# === Entry Point === #
