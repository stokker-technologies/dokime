# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Throwaway Host for Tests."""

# === Imports === #

# Standard Library Imports
import asyncio
import shutil
from asyncio.subprocess import PIPE
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager

# Third Party Imports
# Local Imports
from ._client import Client
from ._connection import connect

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


@asynccontextmanager
async def host() -> AsyncGenerator[Client]:
    """A Client of an Empty Host That Lives Inside `async with host() as client:`.

    The installed `dokime` command serves it from a temporary folder with credentials of its own, and deletes the folder
    when the block ends, also after a failure. Nothing it stores reaches the host you normally use.
    """
    command = shutil.which("dokime")
    if command is None:
        raise RuntimeError(
            "Start Test Host: Put the dokime Command on PATH; "
            "Install It as https://github.com/stokker-technologies/dokime#install Describes"
        )
    process = await asyncio.create_subprocess_exec(command, "server", "--throwaway", "--stop-on-input-end", stdin=PIPE, stdout=PIPE)
    try:
        assert process.stdin is not None and process.stdout is not None  # Both Are Pipes.
        endpoint = (await process.stdout.readline()).decode().strip()
        if not endpoint:
            raise RuntimeError(
                f"Start Test Host: {command} Ended With Exit Code {await process.wait()}; "
                "Its Message Is Above, and One Older Than This SDK Needs an Update"
            )
        client = await connect(endpoint)
        try:
            yield client
        finally:
            await client.close()
        # The Host Ends When Its Input Closes, Here or When This Process Is Gone.
        process.stdin.close()
        if await process.wait() != 0:
            raise RuntimeError(f"Stop Test Host: {command} Ended With Exit Code {process.returncode}; Its Message Is Above")
    finally:
        await _end(process)


# === Private Functions === #


async def _end(process: asyncio.subprocess.Process) -> None:
    if process.returncode is not None:
        return
    if process.stdin is not None:
        process.stdin.close()
    try:
        await process.wait()
    except asyncio.CancelledError:
        # The Next Test Host Deletes the Folder of One That Was Killed.
        process.kill()
        raise


# === Entry Point === #
