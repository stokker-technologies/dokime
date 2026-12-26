# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Inline Organization Styles for the Offline Report"""

# === Imports === #

# Standard Library Imports
import re
import tomllib

# Third Party Imports
# Local Imports
from . import configuration

# Type Checking Imports

# === Public Exports === #

# === Constants === #


BRAND = configuration.ROOT / "assets/organization"

# === Types === #

# === Classes === #

# === Public Functions === #


def stylesheet() -> str:
    manifest = tomllib.loads((BRAND / "organization.toml").read_text())
    parts = ["/* GENERATED from the authored `assets/organization/theme/` CSS.\n * Do not edit by hand. */\n"]
    for name in ("typography", "base", "light", "dark"):
        file = f"theme/{name}.css"
        source = (BRAND / file).read_text(encoding="utf-8")
        source = re.sub(r"/\*.*?\*/|url\(\s*([\"']?)(.*?)\1\s*\)", _inline_asset, source, flags=re.DOTALL)
        parts.extend((f"\n/* BEGIN authored {file} */\n", source.rstrip("\n"), f"\n/* END authored {file} */\n"))
        if name != "base":
            continue
        parts.append("\n/* BEGIN generated corner radii from assets/organization/organization.toml */\n:root {\n")
        radii = manifest.get("theme", {}).get("corner_radii", {})
        for key in ("base", "sm", "md", "lg", "xl", "2xl", "3xl", "4xl"):
            if key in radii:
                suffix = "" if key == "base" else f"-{key}"
                parts.append(f"  --brand-radius{suffix}: {radii[key]};\n")
        parts.append("}\n/* END generated corner radii */\n")
    return "".join(parts)


def _inline_asset(match: re.Match[str]) -> str:
    if match.group(0).startswith("/*"):
        return match.group(0)
    relative = match.group(2)
    if relative.startswith("data:"):
        return match.group(0)
    path = (BRAND / relative).resolve()
    if not path.is_relative_to(BRAND.resolve()):
        raise ValueError(f"Build Organization: organization asset escapes its pack: {relative}")
    mime = {".woff2": "font/woff2", ".svg": "image/svg+xml", ".png": "image/png"}.get(path.suffix)
    if mime is None:
        raise ValueError(f"Build Organization: unsupported organization asset: {relative}")
    # Percent Encoding Keeps Binary Assets Opaque To Text Searches.
    data = "".join(f"%{byte:02X}" for byte in path.read_bytes())
    return f'url("data:{mime},{data}")'
