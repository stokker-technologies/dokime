# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Event Loop Shared by Every Asynchronous Story"""

# === Imports === #

# Standard Library Imports
import asyncio
from collections.abc import Callable
from contextvars import Context
from unittest import IsolatedAsyncioTestCase

# Third Party Imports

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class StoryLoop(asyncio.EventLoop):
    """A Loop That Ignores Callbacks Arriving After It Closed.

    On Windows, gRPC delivers completions from one thread shared by the whole process. A completion
    that arrives after its story's loop closed would raise there and end that thread, so every later
    story in the worker would hang until its timeout.
    """

    def call_soon_threadsafe[*Ts](self, callback: Callable[[*Ts], object], *args: *Ts, context: Context | None = None) -> asyncio.Handle:
        try:
            return super().call_soon_threadsafe(callback, *args, context=context)
        except RuntimeError:
            if not self.is_closed():
                raise
            late = asyncio.Handle(callback, args, self, context)
            late.cancel()
            return late


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

IsolatedAsyncioTestCase.loop_factory = StoryLoop
