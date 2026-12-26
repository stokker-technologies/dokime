# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""An Owned Product Host for SDK and Starter Journeys."""

# === Imports === #
# Standard Library Imports
import asyncio
import os
from asyncio.subprocess import Process
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import IsolatedAsyncioTestCase

# isort: split

# Third Party Imports
from dokime_sdk import Client, connect

# isort: split

# Local Imports
from dokime_tools.build import paths

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Host:
    def __init__(self) -> None:
        self.root = TemporaryDirectory(prefix="dokime-sdk-host-")
        self.credentials = f"file:{Path(self.root.name) / 'credentials'}"
        self._client: Client | None = None
        self.process: Process | None = None
        self.endpoint = ""
        self.environment = dict(os.environ)
        self.flags = 0x08000000 if os.name == "nt" else 0

    @classmethod
    async def start(cls, story: IsolatedAsyncioTestCase, *, manual_clock: bool = False) -> "Host":
        host = cls()
        story.addAsyncCleanup(host.close)
        # Launch Prepared Bytes and Await the Host's Ready Event.
        binary = str(cls.fixture("dokime-host"))
        host.process = await asyncio.create_subprocess_exec(
            binary,
            "--credential-namespace",
            host.credentials,
            "--endpoint",
            "127.0.0.1:0",
            "--storage",
            str(Path(host.root.name) / "evidence"),
            "--manual-clock" if manual_clock else "--controlled-clock",
            env=host.environment,
            stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE,
            creationflags=host.flags,
        )
        if host.process.stdout is None:
            raise RuntimeError("Start SDK Host: The Host Started Without an Output Pipe")
        url = (await host.process.stdout.readline()).decode().strip()
        if not url.startswith("http://127.0.0.1:"):
            raise RuntimeError("Start SDK Host: The Host Exited Before Announcing Its Listener")
        host.endpoint = url
        host._client = await connect(url)
        return host

    @staticmethod
    def fixture(name: str, *, home: str | None = None) -> Path:
        variable = {"dokime-host": "DOKIME_TEST_HOST", "dokime": "DOKIME_TEST_CLI"}.get(
            name, f"DOKIME_TEST_{name.upper().replace('-', '_').replace('/', '_').replace('.', '_')}"
        )
        override = os.environ.get(variable)
        if override is not None:
            binary = Path(override)
        else:
            repository = next(parent for parent in Path(__file__).resolve().parents if (parent / "Cargo.toml").is_file())
            filename = name if Path(name).suffix else f"{name}{'.exe' if os.name == 'nt' else ''}"
            home = home or ("bin" if name == "dokime" else "fixtures/cli" if name == "rust" else "fixtures/host")
            binary = paths.output(repository, "build", os.environ.get("TEST_PROFILE", "dev")) / home / filename
        if not binary.is_file():
            raise RuntimeError(f"Locate SDK Fixture: Build {name} for TEST_PROFILE or Set {variable} to Its Prepared Binary")
        return binary

    @property
    def client(self) -> Client:
        if self._client is None:
            raise RuntimeError("Use SDK Host: Start the Host Before Calling Its Client")
        return self._client

    async def advance(self, at_ns: int) -> None:
        if self.process is None or self.process.stdin is None:
            raise RuntimeError("Advance SDK Host Clock: Start a Host With manual_clock=True")
        self.process.stdin.write(f"advance {at_ns}\n".encode())
        await self.process.stdin.drain()

    async def close(self) -> None:
        try:
            if self._client is not None:
                await self._client.close()
                self._client = None
        finally:
            try:
                if self.process is not None:
                    if self.process.stdin is not None:
                        self.process.stdin.close()
                    result = await self.process.wait()
                    self.process = None
                    if result != 0:
                        raise RuntimeError(f"Close SDK Host: Host Exited With {result}")
            finally:
                self.root.cleanup()


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
