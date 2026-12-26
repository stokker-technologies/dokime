# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Product Client Failures"""

# === Imports === #

# Standard Library Imports
from asyncio import sleep
from collections.abc import AsyncGenerator, Awaitable, Callable, Sequence
from time import monotonic

# Third Party Imports
from google.protobuf.message import DecodeError, Message
from grpc import StatusCode
from grpc.aio import AioRpcError
from harmos import OperationError
from harmos._generated.proto.model.v1 import failure_pb2
from harmos._generated.proto.model.v1.failure_pb2 import Failure

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# Reopens After a Dropped Connection Wait Twice as Long Each Time, From the First Delay Up to the Last.
_BACKOFF_FIRST_S = 0.1
_BACKOFF_LAST_S = 5.0

# Closing Calls Repeat These Answers; Every Other Classification Raises at Once.
_SETTLING = frozenset((failure_pb2.CLASSIFICATION_TRANSIENT, failure_pb2.CLASSIFICATION_CANCELLED, failure_pb2.CLASSIFICATION_TIMED_OUT))

# === Types === #

# === Classes === #


class Reconnect:
    """Back Off Between Reopens or Attempts While the Host Is Unreachable; Every Received Frame Opens a Fresh Window."""

    def __init__(self, operation: str, reconnect_timeout: float) -> None:
        self._operation = operation
        self._reconnect_timeout = reconnect_timeout
        self._dropped_at: float | None = None
        self._delay_s = _BACKOFF_FIRST_S

    def received(self) -> None:
        self._dropped_at = None
        self._delay_s = _BACKOFF_FIRST_S

    async def wait(self, error: AioRpcError | OperationError) -> None:
        """Sleep Before the Next Attempt, or Raise Once the Host Answered So for the Whole Window."""
        now = monotonic()
        if self._dropped_at is None:
            self._dropped_at = now
        remaining_s = self._reconnect_timeout - (now - self._dropped_at)
        if remaining_s <= 0:
            if isinstance(error, OperationError):
                raise error
            failure = transport_error(self._operation, error)
            failure.value.message = f"The Host Stayed Unreachable for {self._reconnect_timeout:g} s"
            failure.value.action = "Check the Host and the Network, Then Watch or Follow Again"
            raise failure from error
        await sleep(min(self._delay_s, remaining_s))
        self._delay_s = min(self._delay_s * 2, _BACKOFF_LAST_S)


# === Public Functions === #


def chain(failures: Sequence[Failure]) -> Failure | None:
    cause: Failure | None = None
    for failure in reversed(failures):
        value = Failure()
        value.CopyFrom(failure)
        tail = value
        while tail.HasField("cause"):
            tail = tail.cause
        if cause is not None:
            tail.cause.CopyFrom(cause)
        cause = value
    return cause


def refused(operation: str, message: str, action: str, *, request_id: str | None = None) -> OperationError:
    failure = Failure(
        classification=failure_pb2.CLASSIFICATION_REFUSED,
        code="host_capability_required",
        message=message,
        action=action,
        operation=operation,
    )
    if request_id is not None:
        failure.details["request_id"] = request_id
    return OperationError(failure)


def invalid(operation: str, message: str, *, request_id: str | None = None) -> OperationError:
    failure = Failure(
        classification=failure_pb2.CLASSIFICATION_PERMANENT,
        code="invalid_response",
        message=message,
        action="Read Again from the Intended Host",
        operation=operation,
    )
    if request_id is not None:
        failure.details["request_id"] = request_id
    return OperationError(failure)


def empty(operation: str, message: str, *, action: str = "Ask count() First Whether There Are Any") -> OperationError:
    return OperationError(
        Failure(
            classification=failure_pb2.CLASSIFICATION_PERMANENT,
            code="empty_selection",
            message=message,
            action=action,
            operation=operation,
        )
    )


async def call[T](operation: str, pending: Awaitable[T], request_id: str | None = None) -> T:
    try:
        return await pending
    except AioRpcError as error:
        raise transport_error(operation, error, request_id) from error
    except ValueError as error:
        raise invalid(operation, str(error)) from error
    except RuntimeError as error:
        failure = refused(operation, str(error), "Connect a New Client", request_id=request_id)
        failure.value.code = "transport_unavailable"
        raise failure from error


def transport_error(operation: str, error: AioRpcError, request_id: str | None = None) -> OperationError:
    for key, value in error.trailing_metadata() or ():
        if key != "grpc-status-details-bin" or not isinstance(value, bytes):
            continue
        try:
            remote = Failure.FromString(value)
        except DecodeError:
            continue
        if remote.classification:
            if request_id is not None:
                remote.details["request_id"] = request_id
            return OperationError(remote)
    classification = {
        StatusCode.CANCELLED: failure_pb2.CLASSIFICATION_CANCELLED,
        StatusCode.DEADLINE_EXCEEDED: failure_pb2.CLASSIFICATION_TIMED_OUT,
        StatusCode.UNAVAILABLE: failure_pb2.CLASSIFICATION_TRANSIENT,
        StatusCode.ABORTED: failure_pb2.CLASSIFICATION_REFUSED,
        StatusCode.FAILED_PRECONDITION: failure_pb2.CLASSIFICATION_REFUSED,
        StatusCode.PERMISSION_DENIED: failure_pb2.CLASSIFICATION_REFUSED,
        StatusCode.UNAUTHENTICATED: failure_pb2.CLASSIFICATION_REFUSED,
    }.get(error.code(), failure_pb2.CLASSIFICATION_PERMANENT)
    message = error.details() or operation
    action = "Check the Host Failure and Retry the Unchanged Request When Appropriate"
    if error.code() == StatusCode.UNAUTHENTICATED:
        # Remote Access Refuses Revoked or Altered Keys; Only a New Pairing Restores Access.
        message, action = "The Host Refused the Access Key; Its Pairing Was Revoked or Altered", "Export a New Pairing From the Host"
    failure = Failure(
        classification=classification,
        code=error.code().name,
        message=message,
        action=action,
        operation=operation,
        diagnostics=error.debug_error_string() or "",
    )
    if request_id is not None:
        failure.details["request_id"] = request_id
    return OperationError(failure)


async def settle[T](operation: str, attempt: Callable[[], Awaitable[T]], reconnect_timeout: float) -> T:
    """Repeat a Closing Call While the Host Answers Transiently, Backing Off Within the Reconnect Window.

    Beyond Transient Answers, a Closing Call Also Repeats a Cancelled or Timed-Out Answer: the Host Gives Those While It
    Still Freezes a Sealed Report or Archive, Keeps Freezing After the Caller's Deadline, and Answers the Repeat Once Done.
    Every Attempt Carries the Same Request Identity, So a Replayed Mutation Returns Its Original Receipt.
    """
    reconnect = Reconnect(operation, reconnect_timeout)
    while True:
        try:
            return await attempt()
        except OperationError as error:
            if error.value.classification not in _SETTLING:
                raise
            await reconnect.wait(error)


async def reopen[F: Message](
    operation: str,
    watch: Callable[[], AsyncGenerator[F]],
    reconnect_timeout: float,
    *,
    closed: Callable[[], Awaitable[bool]] | None = None,
    request_id: str | None = None,
) -> AsyncGenerator[F]:
    """Reopen a Watch After the Host's Per-Watch Deadline, Backing Off While the Host Is Unreachable; Other Failures Raise.

    With `closed`, Every Pass Replays Its Selection: a Resync Opens a New Pass, and a Clean End Is Final Only for a Pass
    Opened Once `closed` Held. Without It, the First Clean End Is Final.
    """
    reconnect = Reconnect(operation, reconnect_timeout)
    while True:
        final = True
        if closed is not None:
            try:
                final = await closed()
            except OperationError as error:
                # A Check Over a Dropped Connection Shares the Watch's Reconnect Window; Every Other Failure Raises.
                dropped = error.__cause__
                if not isinstance(dropped, AioRpcError) or dropped.code() != StatusCode.UNAVAILABLE:
                    raise
                await reconnect.wait(dropped)
                continue
        frames = watch()
        try:
            async for frame in frames:
                reconnect.received()
                if closed is not None and frame.HasField("resync_required"):
                    break
                yield frame
            else:
                if final:
                    return
        except AioRpcError as error:
            if error.code() == StatusCode.UNAVAILABLE:
                await reconnect.wait(error)
            elif error.code() != StatusCode.DEADLINE_EXCEEDED:
                raise transport_error(operation, error, request_id) from error
        finally:
            await frames.aclose()


# === Private Functions === #

# === Entry Point === #
