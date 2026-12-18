# SPDX-License-Identifier: Apache-2.0

"""Standard Logging Buffered in the Current Invocation's Host Call Order."""

# === Imports === #

# Standard Library Imports
import asyncio
import inspect
import logging
import time
from collections.abc import AsyncGenerator, Awaitable, Callable
from contextvars import ContextVar
from typing import TYPE_CHECKING, TextIO, cast, overload

# Third Party Imports
from google.protobuf.message import Message
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import OperationError, OperationPolicy, plugin

from ._generated.host import HostRoot

# Local Imports
from ._generated.proto.model.v1.evidence_pb2 import SEVERITY_DEBUG, SEVERITY_FAILURE, SEVERITY_INFO, SEVERITY_WARNING

# Type Checking Imports
if TYPE_CHECKING:
    from ._context import Context

# === Public Exports === #

# === Constants === #

_CURRENT: ContextVar["_Buffer | None"] = ContextVar("dokime_execution_logs", default=None)

# The Host Stamps Each Line's Time and Plugin; the Line Carries the Level and Logger It Would Otherwise Lose.
_FORMAT = "%(levelname)s %(name)s: %(message)s"

# === Types === #

# === Classes === #


class _Handler(logging.StreamHandler):
    """Every Record Reaches the Host Log Through Standard Error at Once; an Execution's Records Also Become Its Evidence.

    Logger levels decide what is logged: the plugin's own package from INFO, libraries from Python's WARNING default.
    Writing at once keeps a record that a crash or kill would otherwise lose from an unflushed execution buffer.
    """

    def __init__(self, stream: TextIO | None = None) -> None:
        super().__init__(stream)
        self.setFormatter(logging.Formatter(_FORMAT))

    def emit(self, record: logging.LogRecord) -> None:
        super().emit(record)
        buffer = _CURRENT.get()
        if buffer is not None and buffer.execution:
            buffer.records.append(record)


class _Buffer:
    def __init__(self, transport: plugin.Context, execution: str) -> None:
        self.transport = transport
        self.host = HostRoot(transport)
        self.execution = execution
        self.records: list[logging.LogRecord] = []
        self.lock = asyncio.Lock()

    async def flush(self) -> None:
        records, self.records = self.records, []
        if not records:
            return
        token = _CURRENT.set(None)
        try:
            # One Host Time Reading Dates the Whole Batch: Each Line Keeps Its Offset From the Moment It Was Logged.
            host_ns = (await self.host.time.get()).ToNanoseconds()
            local_ns = time.time_ns()
            for record in records:
                severity = SEVERITY_DEBUG
                if record.levelno >= logging.ERROR:
                    severity = SEVERITY_FAILURE
                elif record.levelno >= logging.WARNING:
                    severity = SEVERITY_WARNING
                elif record.levelno >= logging.INFO:
                    severity = SEVERITY_INFO
                source_at = Timestamp()
                source_at.FromNanoseconds(host_ns + int(record.created * 1e9) - local_ns)
                text = record.getMessage()
                if record.exc_info:
                    text += "\n" + logging.Formatter().formatException(record.exc_info)
                await self.host.evidence.logs.append(self.execution, severity, text, source_at)
        finally:
            _CURRENT.reset(token)


class HostCalls:
    """The Single Buffer Boundary for Generated Host Calls and Peer Invocations."""

    def __init__(self, transport: plugin.Context) -> None:
        self.transport = transport

    async def _call[Q: Message, R: Message](
        self, operation: plugin.Operation[Q, R], request: Q, *, policy: OperationPolicy | None = None
    ) -> R:
        buffer = _CURRENT.get()
        if buffer is None:
            return await self.transport._call(operation, request, policy=policy)
        async with buffer.lock:
            await buffer.flush()
            return await self.transport._call(operation, request, policy=policy)

    async def watch[Q: Message, R: Message](
        self, operation: plugin.Operation[Q, R], request: Q, *, max_item_bytes: int
    ) -> AsyncGenerator[R]:
        call = self.transport.watch(operation, request, max_item_bytes=max_item_bytes)
        try:
            while True:
                await flush()
                try:
                    item = await anext(call)
                except StopAsyncIteration:
                    return
                yield item
        finally:
            await call.aclose()


# === Public Functions === #


def install(module: str) -> None:
    # The Plugin's Own Package Logs From INFO Unless Its Author Set a Level; Library Loggers Keep Theirs.
    package = logging.getLogger(module.partition(".")[0])
    if package.level == logging.NOTSET:
        package.setLevel(logging.INFO)
    root = logging.getLogger()
    if not any(isinstance(handler, _Handler) for handler in root.handlers):
        root.addHandler(_Handler())


@overload
async def run[R](context: "Context", handler: Callable[..., Awaitable[R]], *arguments: object, **keywords: object) -> R: ...


@overload
async def run[R](context: "Context", handler: Callable[..., R], *arguments: object, **keywords: object) -> R: ...


async def run[R](context: "Context", handler: Callable[..., R | Awaitable[R]], *arguments: object, **keywords: object) -> R:
    try:
        execution = context._transport.scope()
    except OperationError as error:
        if error.value.code != "scope_required":
            raise
        execution = ""
    buffer = _Buffer(context._transport, execution)
    token = _CURRENT.set(buffer)
    try:
        result = handler(*arguments, **keywords)
        if inspect.isawaitable(result):
            return await result
        return cast(R, result)
    finally:
        try:
            async with buffer.lock:
                await buffer.flush()
        finally:
            _CURRENT.reset(token)


def host() -> HostRoot:
    """The Running Handler's Host, So a Value One Handler Made Calls Through a Later Handler's Invocation."""
    buffer = _CURRENT.get()
    if buffer is None:
        raise ValueError("Call the Host: Call From a Plugin Handler")
    return HostRoot(cast(plugin.Context, HostCalls(buffer.transport)))


async def flush() -> None:
    buffer = _CURRENT.get()
    if buffer is not None:
        async with buffer.lock:
            await buffer.flush()


# === Private Functions === #

# === Entry Point === #
