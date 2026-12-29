# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

# /// script
# requires-python = ">=3.12"
# dependencies = ["pillow==12.3.0", "resvg-py==0.6.0"]
# ///
"""Make Every Logo File From branding/logo.svg

The source holds two layers: `base` is the simplified logo, and `detail` on top of it completes the detailed one. Ink is
drawn in #161616 and cuts in #EFECDF, as filled shapes rather than strokes. The output is every combination of drawing,
frame, color and edge in `branding/`, plus the copies and app icons the organization pack ships.
"""

# === Imports === #

# Standard Library Imports
import io
import shutil
from itertools import product
from pathlib import Path
from xml.etree import ElementTree

# Third Party Imports
import resvg_py
from PIL import Image

# === Constants === #

ROOT = Path(__file__).resolve().parent.parent
BRANDING = ROOT / "branding"
PACK = ROOT / "assets/organization"
INK, PAPER = "#161616", "#EFECDF"
# Ink and the Ground Behind It
COLORS = {"light": (INK, PAPER), "dark": ("#DDD9C8", "#1A1A1A")}
# How Much of the 512 Canvas the Mark Fills
FRAMES = {"free": 484, "tile": 288, "circle": 330}
EDGE = 7
# The Pack's Logos, for the Sidebar and Reports
PACK_LOGOS = ("simplified-free-light-plain.svg", "simplified-free-dark-plain.svg")
# The Pack Scales icon-small Down to 48 px and Less; Its Edge Is One Pixel Wide at 32 px
PACK_ICONS = {"icon.png": EDGE, "icon-small.png": 412 / 32}

# === Public Functions === #


def draw(drawing: str, frame: str, color: str, edge: float) -> str:
    """One Logo as SVG, With an Edge That Many Units Wide"""
    ink, ground = COLORS[color]
    source = ElementTree.parse(BRANDING / "logo.svg").getroot()
    wanted = ("base", "detail") if drawing == "detailed" else ("base",)
    layers = [layer for layer in source if layer.get("id") in wanted]
    left, top, width, height = map(float, source.attrib["viewBox"].split())
    scale = FRAMES[frame] / max(width, height)
    place = f"translate({256 - (left + width / 2) * scale:.2f} {256 - (top + height / 2) * scale:.2f}) scale({scale:.4f})"

    back = ""
    if frame == "tile":
        back = f'<rect x="50" y="50" width="412" height="412" rx="92" fill="{ink}"/>' if edge else ""
        back += (
            f'<rect x="{50 + edge}" y="{50 + edge}" width="{412 - 2 * edge}" height="{412 - 2 * edge}" rx="{92 - edge}" fill="{ground}"/>'
        )
    elif frame == "circle":
        back = f'<circle cx="256" cy="256" r="256" fill="{ink}"/>' if edge else ""
        back += f'<circle cx="256" cy="256" r="{256 - edge}" fill="{ground}"/>'
    elif edge:
        outline = "".join(markup(layer) for layer in layers if layer.get("fill") == INK).replace(INK, ground)
        back = f'<g transform="{place}" stroke="{ground}" stroke-width="{2 * edge / scale:.2f}" stroke-linejoin="round">{outline}</g>'

    # White Shows and Black Hides, So a Cut Is Transparent on Any Ground
    shapes = "".join(map(markup, layers)).replace(INK, "#FFF").replace(PAPER, "#000")
    mask = f'<mask id="ink"><g transform="{place}">{shapes}</g></mask>'
    paint = f'{mask}\n<rect width="512" height="512" fill="{ink}" mask="url(#ink)"/>'
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 512 512">\n{back}\n{paint}\n</svg>\n'


def markup(layer: ElementTree.Element) -> str:
    """A Layer's Shapes in the Layer's Color"""
    shapes = "".join(ElementTree.tostring(shape, encoding="unicode").strip() for shape in layer)
    return f'<g fill="{layer.get("fill")}">{shapes.replace(' xmlns="http://www.w3.org/2000/svg"', "")}</g>'


def raster(svg: str) -> Image.Image:
    return Image.open(io.BytesIO(bytes(resvg_py.svg_to_bytes(svg_string=svg, width=1024, height=1024))))


# === Entrypoint === #


def main() -> None:
    ElementTree.register_namespace("", "http://www.w3.org/2000/svg")
    for drawing, frame, color, edge in product(("detailed", "simplified"), FRAMES, COLORS, ("edge", "plain")):
        path = BRANDING / f"{drawing}-{frame}-{color}-{edge}"
        svg = draw(drawing, frame, color, EDGE if edge == "edge" else 0)
        path.with_suffix(".svg").write_text(svg, encoding="utf-8", newline="\n")
        raster(svg).save(path.with_suffix(".png"), optimize=True)

    for name in PACK_LOGOS:
        shutil.copyfile(BRANDING / name, PACK / "logos" / name)
    for name, edge in PACK_ICONS.items():
        # The Dark Tile Without Its Margins
        svg = draw("simplified", "tile", "dark", edge).replace('viewBox="0 0 512 512"', 'viewBox="50 50 412 412"')
        raster(svg).save(PACK / "icons" / name, optimize=True)


if __name__ == "__main__":
    main()
