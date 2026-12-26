# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Watches Outlive the Host's Per-Watch Deadline and Dropped Connections."""

# === Imports === #

# Standard Library Imports
from collections.abc import AsyncGenerator
from types import SimpleNamespace
from unittest import IsolatedAsyncioTestCase
from unittest.mock import Mock, patch

# Third Party Imports
from grpc import StatusCode
from grpc.aio import AioRpcError, Metadata

# Local Imports
from dokime_sdk import Client, Execution, Progress
from dokime_sdk._generated.proto.host.v1.executions.progress_pb2 import ProgressWatchResponse
from dokime_sdk._generated.proto.host.v1.executions_pb2 import ExecutionDetail
from dokime_sdk.operations import OperationError

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

type Pass = tuple[list[ProgressWatchResponse], StatusCode | None]

# === Classes === #


class WatchReopenTests(IsolatedAsyncioTestCase):
    def _execution(self, *passes: Pass) -> Execution:
        self.opened = 0

        async def watch(name: str) -> AsyncGenerator[ProgressWatchResponse]:
            frames, failure = passes[self.opened]
            self.opened += 1
            for frame in frames:
                yield frame
            if failure is not None:
                raise AioRpcError(failure, Metadata(), Metadata(), f"Watch Progress: {failure.name}")

        client = Mock(spec=Client)
        client._transport = SimpleNamespace(executions=SimpleNamespace(progress=SimpleNamespace(watch=watch)))
        client._reconnect_timeout = 1.0
        detail = ExecutionDetail(summary={"execution_id": "execution", "case_id": "case"}, cycle_id="cycle")
        return Execution._bind(client, detail)

    async def test_progress_continues_across_the_deadline_and_dropped_connections_without_a_repeat(self) -> None:
        # Reconnects Wait on a Frozen Virtual Clock, So the Window Never Expires Here.
        waits: list[float] = []

        async def wait(delay_s: float) -> None:
            waits.append(delay_s)

        self.enterContext(patch("dokime_sdk._transport.sleep", wait))
        self.enterContext(patch("dokime_sdk._transport.monotonic", lambda: 0.0))
        execution = self._execution(
            ([_frame(1), _frame(2)], StatusCode.DEADLINE_EXCEEDED),
            ([], StatusCode.UNAVAILABLE),
            ([_frame(2)], StatusCode.UNAVAILABLE),
            ([_frame(2), _frame(3, sealed=True)], None),
        )
        progress = [value async for value in execution.watch()]
        self.assertEqual([(value.completed, value.sealed) for value in progress], [(1, False), (2, False), (3, True)])
        self.assertEqual(progress[1], Progress("running", 2, 3, "Step", False))
        self.assertEqual(self.opened, 4)
        self.assertEqual(len(waits), 2)

    async def test_other_failures_and_an_unsealed_end_still_raise(self) -> None:
        for passes, code in (((([_frame(1)], StatusCode.INTERNAL),), "INTERNAL"), ((([_frame(1)], None),), "invalid_response")):
            with self.assertRaises(OperationError) as raised:
                [value async for value in self._execution(*passes).watch()]
            self.assertEqual(raised.exception.value.code, code)
            self.assertEqual(self.opened, 1)


# === Public Functions === #

# === Private Functions === #


def _frame(completed: int, *, sealed: bool = False) -> ProgressWatchResponse:
    return ProgressWatchResponse(
        value={"completed": completed, "total": 3, "label": "Step"}, phase="sealed" if sealed else "running", sealed=sealed
    )


# === Entry Point === #
