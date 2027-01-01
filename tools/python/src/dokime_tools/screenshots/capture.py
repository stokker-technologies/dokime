# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Take Every Screenshot From the Built Product on Virtual Displays, With Demo Data Only."""

# === Imports === #

# Standard Library Imports
import asyncio
import json
import os
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Awaitable, Callable
from datetime import UTC, datetime
from pathlib import Path

# Third Party Imports
from dokime_sdk import Execution, PromptAnswer, PromptQuestion, connect

# Local Imports
from .. import policy
from ..build.paths import output
from ..dev.desktop import Owner, isolated
from ..process import spawn_flags
from . import demo
from .run import FOLDER, THEMES, check, dimensions

# Type Checking Imports

# === Public Exports === #

# === Constants === #

SCALE = 2
# The Virtual Display, Large Enough for Every Window.
SCREEN = "3200x5280x24"
SETTLE_S = 2.0
READY_S = 60.0
# How Many Pixels a Ticked Box and an Opened Section Change at Least.
CLICKED = 200
OPENED = 200_000
# A Headless Page Never Scrolls, so Everything Counts as Seen, and the Plot Sections Open Once They Exist.
SHOWN = """<script>
window.IntersectionObserver = class {
  constructor(seen) { this.seen = seen }
  observe() { setTimeout(() => this.seen([{ isIntersecting: true }])) }
  disconnect() {}
}
const opening = setInterval(() => {
  const sections = document.querySelectorAll("details.group")
  sections.forEach(section => section.open = true)
  if (sections.length) clearInterval(opening)
}, 50)
</script>"""

# === Types === #

# === Classes === #


class Desktop:
    """One Desktop of One Theme on a Virtual Display of Its Own, Driven by Its Keyboard Shortcuts."""

    def __init__(self, owner: Owner, theme: str, application: Path, endpoint: str, root: Path, staged: Path) -> None:
        self.theme = theme
        self.staged = staged
        self.home = root / theme
        self.home.mkdir()
        # Both Desktops Serve Assistants, Each on a Port of Its Own.
        settings = f'theme = "{theme}"\nusage_statistics = false\n[updates]\nautomatic = false\n[assistants]\nport = {7338 + THEMES.index(theme)}\n'
        (self.home / "settings.toml").write_text(settings, encoding="utf-8")
        reader, writer = os.pipe()
        owner.start(
            ["Xvfb", "-displayfd", str(writer), "-screen", "0", SCREEN, "-nolisten", "tcp"],
            pass_fds=[writer],
            stdin=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        os.close(writer)
        with os.fdopen(reader, encoding="utf-8") as display:
            self.environment = isolated(os.environ, self.home) | {
                "DISPLAY": f":{display.readline().strip()}",
                "GPUI_X11_SCALE_FACTOR": str(SCALE),
            }
        self.environment.pop("WAYLAND_DISPLAY", None)
        self.process = owner.start(
            [application / "dokime-gui", "--endpoint", endpoint],
            cwd=self.home,
            env=self.environment,
            stdin=subprocess.DEVNULL,
        )
        self.window = ""

    async def tool(self, *arguments: str) -> str:
        """Run One xdotool Command on This Display."""
        return await asyncio.to_thread(run, ["xdotool", *arguments], self.environment)

    async def ready(self) -> None:
        self.window = (await self.tool("search", "--sync", "--onlyvisible", "--name", "Dokime")).split()[0]
        await self.tool("windowmove", self.window, "0", "0")
        await self.tool("windowfocus", "--sync", self.window)
        await asyncio.sleep(SETTLE_S)

    async def resize(self, width: int, height: int) -> None:
        """Give the Window a Size in Logical Pixels."""
        await self.tool("windowsize", self.window, str(width * SCALE), str(height * SCALE))
        await asyncio.sleep(SETTLE_S)

    async def press(self, *keys: str) -> None:
        await self.tool("key", "--clearmodifiers", *keys)

    async def type(self, text: str) -> None:
        await self.tool("type", "--delay", "30", text)
        await asyncio.sleep(SETTLE_S)

    async def show(self, *keys: str) -> None:
        """Press Keys and Wait for What They Open."""
        await self.press(*keys)
        await asyncio.sleep(SETTLE_S)

    async def open(self, title: str) -> None:
        """Open a Cycle or Execution Through Search."""
        await self.show("ctrl+k")
        await self.type(title)
        await self.show("Return")

    async def click(self, x: int, y: int, least: int = CLICKED) -> None:
        """Click a Logical Position, and Fail When Fewer Pixels Change Than What Belongs There Would."""
        with tempfile.TemporaryDirectory(dir=self.home) as folder:
            before, after = Path(folder) / "before.png", Path(folder) / "after.png"
            await self.capture(before)
            await self.tool("mousemove", str(x * SCALE), str(y * SCALE), "click", "1", "mousemove", "2", "2")
            await asyncio.sleep(SETTLE_S)
            await self.capture(after)
            if await asyncio.to_thread(changed, before, after) < least:
                raise policy.ToolError(f"Capture Screenshots: Nothing Opened at {x}, {y}; Its Place Moved")

    async def scene(self, name: str, crop: tuple[int, int, int, int] | None = None) -> None:
        await self.capture(self.staged / f"{name}-{self.theme}.png", crop)

    async def capture(self, target: Path, crop: tuple[int, int, int, int] | None = None) -> None:
        """Save the Window, or the Logical Left, Top, Width and Height of It, Without an Alpha Channel."""
        area = []
        if crop is not None:
            left, top, width, height = (value * SCALE for value in crop)
            area = ["-crop", f"{width}x{height}+{left}+{top}", "+repage"]
        command = ["import", "-window", self.window, *area, "-depth", "8", "-strip", f"PNG24:{target}"]
        await asyncio.to_thread(run, command, self.environment)


# === Public Functions === #


def capture(directory: Path, profile: str) -> None:
    """Replace the Published Set Only Once Every Picture Is Taken."""
    if sys.platform != "linux":
        raise policy.ToolError("Capture Screenshots: Run It on Linux, Where the Virtual Display Is")
    binaries = output(directory, "build", profile) / "bin"
    browser = next(filter(None, map(shutil.which, ("google-chrome", "chromium", "chromium-browser"))), None)
    missing = [name for name in ("Xvfb", "xdotool", "import") if shutil.which(name) is None] + ([] if browser else ["google-chrome"])
    if missing:
        raise policy.ToolError(f"Capture Screenshots: Install {', '.join(missing)}; see mise run ci:prerequisites -- --gui-capture")
    if not (binaries / "dokime-gui").is_file():
        raise policy.ToolError(f"Capture Screenshots: Build the Product First; Nothing in {binaries}")
    assert browser is not None
    owner = Owner()
    root = Path(tempfile.mkdtemp(prefix="screenshots-", dir=directory / "target"))
    try:
        # The Executables Beside the Organization Pack, as an Installation Has Them, Show Its Logo.
        application = root / "application"
        shutil.copytree(binaries, application, copy_function=os.link)
        shutil.copytree(directory / "assets/organization", application / "organization")
        staged = root / "assets"
        staged.mkdir()
        asyncio.run(asyncio.wait_for(take(directory, application, browser, owner, root, staged), 600))
        manifest(directory, staged)
        check(staged)
        shutil.rmtree(directory / FOLDER, ignore_errors=True)
        shutil.copytree(staged, directory / FOLDER)
    finally:
        owner.stop()
        shutil.rmtree(root, ignore_errors=True)


async def take(directory: Path, application: Path, browser: str, owner: Owner, root: Path, staged: Path) -> None:
    # Runs Record the Git Identity, Which Must Never Be the One of Whoever Takes the Pictures.
    environment = isolated(os.environ, root / "host") | {
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CEILING_DIRECTORIES": str(root.parent),
    }
    server = owner.start(
        [application / "dokime", "server", "--stop-on-input-end", "--endpoint", "127.0.0.1:0", "--storage", root / "data"],
        cwd=root,
        env=environment,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    assert server.stdout is not None
    endpoint = (await asyncio.to_thread(server.stdout.readline)).strip()
    if not endpoint:
        raise policy.ToolError(f"Capture Screenshots: the Host Exited With {server.wait()}")
    client = await connect(endpoint)
    thermal = demo.thermal(directory)
    await client.plugins.register(thermal.Bench())
    await client.plugins.register(demo.ChargerBench())
    desktops = [Desktop(owner, theme, application, endpoint, root, staged) for theme in THEMES]

    async def every(action: Callable[[Desktop], Awaitable[None]]) -> None:
        await asyncio.gather(*(action(desktop) for desktop in desktops))

    async def intact(question: PromptQuestion) -> PromptAnswer:
        return PromptAnswer(choice="Yes")

    await asyncio.wait_for(every(Desktop.ready), READY_S)
    client.on_prompt(intact)

    # A Swept Test: Its Evidence, and Everything Around It That Needs No Longer Run.
    charger = await client.cycle(label="Charger Rev B")
    for case in await client.cases.create(demo.LoadRegulation):
        await finish(await charger.execution(case))
    await every(tour)

    # The Charger's Run Is Photographed Once Finished, so It Runs Beside the Soaks.
    (drive,) = await client.cases.create(demo.DriveUnit)
    driving = asyncio.create_task(finish(await charger.execution(drive)))

    # The Thermal Soak: Photographed While Its Third Case Crosses the Limit.
    soaks = await client.cycle(label="Enclosure Rev C")
    await every(lambda desktop: desktop.resize(1600, 900))
    await every(lambda desktop: desktop.open("Enclosure Rev C"))
    *earlier, last = [await soaks.execution(case) for case in await client.cases.create(thermal.ThermalSoak)]
    for execution in earlier:
        await finish(execution)
    await every(lambda desktop: desktop.click(1000, 480, OPENED))
    running = asyncio.create_task(finish(last))
    await asyncio.sleep(15)
    await every(lambda desktop: desktop.scene("hero"))
    await running
    await soaks.seal()

    # The Finished Cycle's Report, as a Browser Shows It.
    report, _ = await soaks.save(root / "results")
    await asyncio.gather(*(asyncio.to_thread(photograph, browser, report, theme, staged / f"report-{theme}.png") for theme in THEMES))

    # Four Plot Kinds From One Run.
    await driving
    await every(lambda desktop: desktop.open("Drive Unit"))
    await every(lambda desktop: desktop.press("ctrl+b"))
    await every(lambda desktop: desktop.resize(1600, 2640))
    await every(lambda desktop: desktop.click(800, 692, OPENED))
    await every(lambda desktop: desktop.scene("plots", (56, 710, 1508, 1872)))

    # A Run Waiting for Its Operator; Nobody Answers, so the Owner Stops It With the Host.
    client.on_prompt(None)
    (inspection,) = await client.cases.create(demo.SinglePhase)
    waiting = await charger.execution(inspection)
    await waiting.start()
    await every(lambda desktop: desktop.resize(1360, 850))
    await every(lambda desktop: desktop.open("Single Phase"))
    await every(lambda desktop: desktop.scene("prompt", (56, 50, 1276, 412)))
    await every(lambda desktop: desktop.press("ctrl+b"))
    await every(lambda desktop: desktop.show("ctrl+1"))
    await every(lambda desktop: desktop.scene("cycles"))
    await client.close()

    # Flat Interface Colors Fit a Palette, Which Halves What Every Release Adds to the Repository.
    pictures = sorted(staged.glob("*.png"))
    palette = ["mogrify", "-colors", "256", "-define", "png:compression-level=9", "-strip"]
    await asyncio.gather(*(asyncio.to_thread(run, [*palette, str(path)], dict(os.environ)) for path in pictures))


async def tour(desktop: Desktop) -> None:
    """Walk Through a Finished Sweep's Evidence, the Library and the Dialogs."""
    await desktop.resize(1360, 850)
    await desktop.open("Charger Rev B")
    # The Third Run, Which Failed.
    await desktop.click(120, 337)
    await desktop.scene("execution")
    await desktop.resize(1360, 2200)
    await desktop.click(387, 917)
    await desktop.scene("artifacts", (256, 660, 1088, 536))
    await desktop.scene("records", (256, 1350, 1088, 570))
    await desktop.resize(1360, 850)
    await desktop.show("ctrl+1")
    for row in (322, 378, 434):
        await desktop.click(315, row)
    await desktop.click(1160, 152)
    await desktop.scene("comparison", (257, 50, 1103, 560))
    # No Picture Names a Real Machine, so Its Row Goes.
    comparison = desktop.staged / f"comparison-{desktop.theme}.png"
    await asyncio.to_thread(run, ["mogrify", "-chop", f"0x{28 * SCALE}+0+{257 * SCALE}", str(comparison)], desktop.environment)
    await desktop.show("ctrl+2")
    await desktop.scene("library")
    # Taken Over the Library, Which Looks the Same in Every Run, These Stay Unchanged Until the App Changes.
    await desktop.show("ctrl+k")
    await desktop.type("load")
    await desktop.scene("search", (257, 50, 846, 320))
    await desktop.show("Escape")
    await desktop.show("ctrl+shift+p")
    await desktop.scene("commands", (257, 50, 846, 510))
    await desktop.show("Escape")
    await desktop.show("ctrl+comma")
    for name, row in (("plugins", 584), ("assistants", 293)):
        await desktop.click(305, row)
        await desktop.scene(name, (251, 86, 858, 622))
    await desktop.show("Escape")
    await desktop.click(330, 465)
    await desktop.click(860, 430)
    await desktop.type("10, 20, 40")
    await desktop.scene("configure", (257, 278, 846, 294))
    await desktop.show("Return")
    await desktop.scene("sweep", (257, 201, 846, 446))
    await desktop.show("Escape")


async def finish(execution: Execution) -> None:
    async for _ in execution.run():
        pass
    await execution.seal()


def photograph(browser: str, page: Path, theme: str, target: Path) -> None:
    """Render the Report Headless in One Color Scheme."""
    with tempfile.TemporaryDirectory(prefix="dokime-browser-") as folder:
        shown = Path(folder) / "report.html"
        shown.write_text(page.read_text(encoding="utf-8").replace("<head>", "<head>" + SHOWN, 1), encoding="utf-8")
        command = [
            browser,
            "--headless",
            "--no-sandbox",
            "--hide-scrollbars",
            f"--user-data-dir={folder}/profile",
            f"--blink-settings=preferredColorScheme={0 if theme == 'dark' else 1}",
            f"--force-device-scale-factor={SCALE}",
            "--window-size=1600,1190",
            "--virtual-time-budget=600000",
            f"--screenshot={target}",
            shown.as_uri(),
        ]
        run(command, dict(os.environ))


def manifest(directory: Path, folder: Path) -> None:
    """State Which Commit and Moment Each Picture Shows."""
    revision = policy.execute(directory, ["git", "rev-parse", "HEAD"], capture=True).strip()
    captured = datetime.now(UTC).isoformat(timespec="seconds")
    entries = []
    for path in sorted(folder.glob("*.png")):
        scene, theme = path.stem.rsplit("-", 1)
        width, height = dimensions(path.read_bytes())
        entries.append(
            {
                "image": path.name,
                "scene": scene,
                "theme": theme,
                "size": {"width": width, "height": height},
                "revision": revision,
                "captured_at": captured,
            }
        )
    (folder / "manifest.json").write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8")


def changed(before: Path, after: Path) -> int:
    """How Many Pixels Differ Between Two Pictures of One Size."""
    command = ["compare", "-metric", "AE", str(before), str(after), "null:"]
    completed = subprocess.run(command, check=False, capture_output=True, text=True, stdin=subprocess.DEVNULL, creationflags=spawn_flags())
    # ImageMagick States the Count on Its Error Stream and Exits With 1 When Pictures Differ.
    return int(float(completed.stderr.split()[0]))


def run(command: list[str], environment: dict[str, str]) -> str:
    completed = subprocess.run(
        command,
        env=environment,
        check=False,
        capture_output=True,
        text=True,
        timeout=READY_S,
        stdin=subprocess.DEVNULL,
        creationflags=spawn_flags(),
    )
    if completed.returncode:
        raise policy.ToolError(f"Capture Screenshots: {command[0]} Exited With {completed.returncode}: {completed.stderr.strip()}")
    return completed.stdout


# === Private Functions === #

# === Entry Point === #
