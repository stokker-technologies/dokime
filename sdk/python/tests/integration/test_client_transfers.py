# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Owned Client Uploads and Artifact Attachments"""

# === Imports === #

# Standard Library Imports
import unittest
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from tempfile import mkdtemp
from typing import Any, cast

# Third Party Imports
from google.protobuf.descriptor_pb2 import FileDescriptorSet
from google.protobuf.message import Message
from google.protobuf.wrappers_pb2 import BoolValue
from grpc import StatusCode
from grpc.aio import Channel, ServicerContext, server
from harmos import FileMetadata, OperationPolicy, plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

from dokime_sdk import ArtifactState, Plugin, Suite, operations
from dokime_sdk._client import Case, Cycle, Execution
from dokime_sdk._connection import connect
from dokime_sdk._generated.proto.host.v1 import documents_pb2, evidence_pb2
from dokime_sdk._generated.proto.host.v1.content import artifacts_pb2
from dokime_sdk._generated.proto.host.v1.content.artifacts_pb2_grpc import ArtifactsServicer, add_ArtifactsServicer_to_server
from dokime_sdk._generated.proto.host.v1.cycles_pb2 import CycleSummary
from dokime_sdk._generated.proto.host.v1.documents_pb2_grpc import DocumentsServicer, add_DocumentsServicer_to_server
from dokime_sdk._generated.proto.host.v1.evidence import notes_pb2, records_pb2
from dokime_sdk._generated.proto.host.v1.evidence.notes_pb2_grpc import NotesServicer, add_NotesServicer_to_server
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2_grpc import RecordsServicer, add_RecordsServicer_to_server
from dokime_sdk._generated.proto.host.v1.evidence_pb2_grpc import EvidenceServicer, add_EvidenceServicer_to_server
from dokime_sdk._generated.proto.host.v1.executions import schemas_pb2
from dokime_sdk._generated.proto.host.v1.executions.schemas_pb2_grpc import SchemasServicer, add_SchemasServicer_to_server
from dokime_sdk._generated.proto.host.v1.executions_pb2 import ExecutionDetail
from dokime_sdk._generated.proto.host.v1.files import uploads_pb2
from dokime_sdk._generated.proto.host.v1.files.uploads_pb2_grpc import UploadsServicer, add_UploadsServicer_to_server

# Local Imports
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._transfers import upload
from dokime_sdk.operations import OperationError
from dokime_sdk.templates import Context, Document, Field, Observer, Record, Section, Stream, Termination, Text, field
from dokime_sdk.templates import TestTemplate as Template

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ScopedCarrier(plugin.Context):
    def __init__(self, channel: Channel) -> None:
        super().__init__(Request(scope="execution", attempt=1), "plugin", {})
        self.channel = channel

    async def _call[Q: Message, R: Message](
        self, operation: plugin.Operation[Q, R], request: Q, *, policy: OperationPolicy | None = None
    ) -> R:
        invoke = self.channel.unary_unary(
            f"/{operation.id}",
            request_serializer=operation.request.SerializeToString,
            response_deserializer=operation.response.FromString,
        )
        return await invoke(request)


class ClientTransferStory(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.identities: list[str] = []
        self.requests: list[Message] = []
        self.bytes = bytearray()
        self.fail_append = False
        self.fail_attach = False
        owner = self

        class Uploads(UploadsServicer):
            async def Create(
                self, request: uploads_pb2.UploadsCreateRequest, context: ServicerContext
            ) -> uploads_pb2.UploadsCreateResponse:
                owner.identities.append(request.request_id)
                owner.requests.append(request)
                return uploads_pb2.UploadsCreateResponse(upload={"id": "upload", "writer_generation": 7}, chunk_bytes=2, message_bytes=100)

            async def Append(
                self, request: uploads_pb2.UploadsAppendRequest, context: ServicerContext
            ) -> uploads_pb2.UploadsAppendResponse:
                owner.identities.append(request.request_id)
                owner.requests.append(request)
                if owner.fail_append:
                    await context.abort(StatusCode.UNAVAILABLE, "Upload Lost Its Reply")
                if (
                    request.offset != len(owner.bytes)
                    or request.upload.accepted_length != len(owner.bytes)
                    or request.upload.writer_generation != 7
                ):
                    await context.abort(StatusCode.ABORTED, "Wrong Upload Fence or Offset")
                owner.bytes.extend(request.data)
                reply = uploads_pb2.UploadsAppendResponse(upload=request.upload)
                reply.upload.accepted_length = len(owner.bytes)
                return reply

            async def Publish(
                self, request: uploads_pb2.UploadsPublishRequest, context: ServicerContext
            ) -> uploads_pb2.UploadsPublishResponse:
                owner.identities.append(request.request_id)
                owner.requests.append(request)
                if request.upload.accepted_length != len(owner.bytes):
                    await context.abort(StatusCode.ABORTED, "Wrong Upload Fence")
                return uploads_pb2.UploadsPublishResponse(upload={"length": len(owner.bytes), "sha256": sha256(owner.bytes).digest()})

            async def Delete(
                self, request: uploads_pb2.UploadsDeleteRequest, context: ServicerContext
            ) -> uploads_pb2.UploadsDeleteResponse:
                owner.identities.append(request.request_id)
                owner.requests.append(request)
                return uploads_pb2.UploadsDeleteResponse(upload=request.upload)

        class Artifacts(ArtifactsServicer):
            async def Create(
                self, request: artifacts_pb2.ArtifactsCreateRequest, context: ServicerContext
            ) -> artifacts_pb2.ArtifactsCreateResponse:
                owner.identities.append(request.request_id)
                owner.requests.append(request)
                if owner.fail_attach:
                    await context.abort(StatusCode.FAILED_PRECONDITION, "Execution Is Sealed")
                return artifacts_pb2.ArtifactsCreateResponse(
                    artifact={
                        "artifact_id": "artifact",
                        "filename": request.filename,
                        "content_type": request.content_type,
                        "caption": request.caption,
                        "size_bytes": request.file.length,
                        "sha256": request.file.sha256.hex(),
                        "state": ArtifactState.COMPLETE,
                        "scope": request.scope,
                    }
                )

        types = FileDescriptorSet()
        BoolValue.DESCRIPTOR.file.CopyToProto(types.file.add())
        digest = sha256(types.SerializeToString()).digest()
        bindings = [{"record_type": "capture.flag", "message_name": BoolValue.DESCRIPTOR.full_name}]
        self.detail = ExecutionDetail(
            summary={"execution_id": "execution", "case_id": "case"},
            cycle_id="cycle",
            schemas={"digest": digest, "records": bindings},
            resolved_at={"sequence": 7},
        )

        class Schemas(SchemasServicer):
            async def Get(self, request: schemas_pb2.SchemasGetRequest, context: ServicerContext) -> schemas_pb2.SchemasGetResponse:
                return schemas_pb2.SchemasGetResponse(types=types, digest=digest, records=bindings, resolved_at=request.at)

        class Records(RecordsServicer):
            async def List(self, request: records_pb2.RecordsListRequest, context: ServicerContext) -> records_pb2.RecordsListResponse:
                owner.requests.append(request)
                index = 2 if request.page.page_token else 1
                row = records_pb2.CapturedRecord(
                    record_id=f"row-{index}",
                    record_type=request.record_type,
                    sequence=index,
                    scope={"execution_id": "execution"},
                    payload=BoolValue(value=index == 2).SerializeToString(),
                    timestamp={"seconds": 1, "nanos": index},
                    received_at={"seconds": 2, "nanos": index},
                )
                last = records_pb2.CapturedRecord.FromString(row.SerializeToString())
                last.sequence = 2
                last.payload = BoolValue(value=True).SerializeToString()
                return records_pb2.RecordsListResponse(
                    records=[row],
                    last=last,
                    count=2,
                    next_page_token="next" if index == 1 else "",
                    resolved_at={"positions": [{"sequence": 9}]},
                )

        class Evidence(EvidenceServicer):
            async def Statistics(
                self, request: evidence_pb2.EvidenceStatisticsRequest, context: ServicerContext
            ) -> evidence_pb2.EvidenceStatisticsResponse:
                owner.requests.append(request)
                if request.field == "unsaved":
                    return evidence_pb2.EvidenceStatisticsResponse(statistics={})
                return evidence_pb2.EvidenceStatisticsResponse(
                    statistics={
                        "count": 3,
                        "min": {"integer": 1},
                        "max": {"unsigned_integer": 2**64 - 1},
                        "first": {"integer": 1},
                        "last": {"unsigned_integer": 2**64 - 1},
                        "sum": {"exact": {"numerator": str(2**65), "denominator": "1"}},
                        "mean": {"exact": {"numerator": "7", "denominator": "2"}},
                        **{name: {"number": 2.0} for name in ("median", "p05", "p95", "p99")},
                        "stddev": 1.25,
                    }
                )

        class Notes(NotesServicer):
            async def Create(self, request: notes_pb2.NotesCreateRequest, context: ServicerContext) -> notes_pb2.NotesCreateResponse:
                owner.requests.append(request)
                scope = {"cycle_id": "cycle", "execution_id": request.owner.owner.execution.execution_id}
                return notes_pb2.NotesCreateResponse(note={"scope": scope, "author": "plugin", "message": request.value.message})

        class Documents(DocumentsServicer):
            async def AppendParts(
                self, request: documents_pb2.DocumentsAppendPartsRequest, context: ServicerContext
            ) -> documents_pb2.DocumentsAppendPartsResponse:
                owner.requests.append(request)
                return documents_pb2.DocumentsAppendPartsResponse(receipt={"request_id": "part"})

        host = server()
        add_UploadsServicer_to_server(Uploads(), host)
        add_EvidenceServicer_to_server(Evidence(), host)
        add_DocumentsServicer_to_server(Documents(), host)
        add_NotesServicer_to_server(Notes(), host)
        add_RecordsServicer_to_server(Records(), host)
        add_SchemasServicer_to_server(Schemas(), host)
        add_ArtifactsServicer_to_server(Artifacts(), host)
        port = host.add_insecure_port("127.0.0.1:0")
        await host.start()
        self.addAsyncCleanup(host.stop, None)
        self.client = await connect(f"http://127.0.0.1:{port}")
        self.addAsyncCleanup(self.client.close)
        self.cycle = Cycle._bind(self.client, CycleSummary(cycle_id="cycle"))

    async def test_upload_preserves_acknowledged_fences_and_child_identities(self) -> None:
        artifact = await self.cycle.artifact("capture.bin", b"abcde", mime="test/data", request_id="attach")
        self.assertEqual(
            self.identities, ["attach/create", "attach/append/0", "attach/append/2", "attach/append/4", "attach/publish", "attach/attach"]
        )
        self.assertEqual(
            (artifact.name, artifact.mime, artifact.size_bytes, artifact.sha256, artifact.state, artifact.cycle),
            ("capture.bin", "test/data", 5, sha256(b"abcde").digest(), ArtifactState.COMPLETE, "cycle"),
        )
        self.assertIsNone(artifact.execution)

    async def test_a_file_on_disk_is_sent_in_parts_with_its_caption(self) -> None:
        folder = Path(mkdtemp())
        self.addCleanup(folder.rmdir)
        path = folder / "burst-01.png"
        path.write_bytes(b"abcde")
        self.addCleanup(path.unlink)
        artifact = await self.cycle.artifact("scope/burst-01.png", path, caption="Load Step at 5 A", request_id="burst")
        self.assertEqual(
            (artifact.name, artifact.caption, artifact.sha256), ("scope/burst-01.png", "Load Step at 5 A", sha256(b"abcde").digest())
        )
        self.assertEqual([identity for identity in self.identities if "append" in identity], [f"burst/append/{part}" for part in (0, 2, 4)])
        with self.assertRaisesRegex(TypeError, "Pass Bytes or the Path of a File, Not str"):
            await self.cycle.artifact("burst-01.png", cast(Any, str(path)))
        with self.assertRaises(FileNotFoundError):
            await self.cycle.artifact("burst-02.png", folder / "burst-02.png")

    async def test_a_file_that_changes_size_is_never_published(self) -> None:
        class Shrinking(BytesIO):
            def seek(self, offset: int, whence: int = 0) -> int:
                return super().seek(offset, whence) + (1 if whence else 0)

        with self.assertRaisesRegex(ValueError, "Its Size Changed While It Was Read"):
            await upload(self.client._transport.files.uploads, Shrinking(b"abc"), metadata=FileMetadata(), request_id="growing")
        self.assertEqual(self.identities[-1], "growing/abandon")

    async def test_client_and_scoped_callers_share_publication_and_record_queries(self) -> None:
        class Voltage(Stream):
            identifier = "capture.voltage"
            volts: Field[float] = Field("Voltage", unit="V")

        class VoltageObserver(Observer):
            streams = (Voltage,)

            async def sample(self, ctx: operations.Context) -> Voltage:
                return Voltage(volts=0.0)

        class Flag(Record):
            value: Field[bool] = Field("Flag")

        class CaptureTestTemplate(Template):
            observers = (VoltageObserver,)
            records = (Flag,)
            execution_document = Document("Report")

        class CaptureSuite(Suite):
            templates = [CaptureTestTemplate]

        class CapturePlugin(Plugin):
            version = "1.0.0"
            suites = [CaptureSuite]

        owner = CapturePlugin()
        channel = self.client._transport._owned_channel
        assert channel is not None
        context = Context(ScopedCarrier(channel), owner, owner._suites[0].templates[0], TestCase())
        execution = Execution._bind(self.client, self.detail, self.cycle, Case._bind(self.client, "case", "", "", ""))
        client_artifact = await execution.artifact("trace.json", b"{}", request_id="same")
        client_requests = [type(request) for request in self.requests]
        self.bytes.clear()
        self.requests.clear()
        self.identities.clear()
        scoped_artifact = await context.artifact("trace.json", b"{}")
        self.assertEqual([type(request) for request in self.requests], client_requests)
        self.assertEqual(scoped_artifact.mime, client_artifact.mime)
        self.assertEqual(scoped_artifact.sha256, client_artifact.sha256)
        self.assertEqual(scoped_artifact.execution, "execution")
        self.assertEqual(scoped_artifact.name, "trace.json")
        self.bytes.clear()
        self.assertEqual((await context.artifact("trace.json", b"{}", mime="test/json")).mime, "test/json")

        self.requests.clear()
        rows = await execution.records("capture.flag", row_type=Flag).read(limit=2)
        client_requests = list(self.requests)
        self.requests.clear()
        query = context.records(Flag)
        self.assertEqual(await query.read(limit=2), rows)
        self.assertEqual(self.requests, client_requests)
        self.assertEqual([row.value for row in rows], [Flag(value=False), Flag(value=True)])
        self.assertEqual(await query.count(), 2)
        self.assertEqual(await query.last(), Flag(value=True))
        self.assertIs(context.termination, None)
        self.requests.clear()
        statistics = await context.statistics(Voltage.volts)
        self.assertEqual((statistics.count, statistics.max, statistics.sum), (3, 2**64 - 1, 2**65))
        self.assertEqual((type(statistics.sum), statistics.mean, statistics.stddev), (int, 3.5, 1.25))
        with self.assertRaisesRegex(OperationError, "voltage.unsaved Has No Values"):
            await context.statistics(field("voltage", "unsaved"))
        with self.assertRaisesRegex(TypeError, "a Calculated Value Has None"):
            await context.statistics(cast(Any, Voltage.volts * 2))
        self.requests.clear()
        measured = Section("Measured")
        await context.document(measured, section="results")
        remark = Text("Remark", "Stable")
        await context.document(remark)
        added = [request for request in self.requests if isinstance(request, documents_pb2.DocumentsAppendPartsRequest)]
        self.assertEqual([(request.execution, request.section) for request in added], [("execution", "results"), ("execution", "")])
        self.assertEqual((added[0].subsection, added[1].card), (measured.message, remark.card))
        self.requests.clear()
        note = await context.note("Operator Note")
        assert isinstance(self.requests[0], notes_pb2.NotesCreateRequest)
        self.assertEqual(self.requests[0].owner.owner.execution.execution_id, "execution")
        self.assertEqual((note.text, note.author, note.cycle, note.execution), ("Operator Note", "plugin", "cycle", "execution"))
        cleanup = Context(ScopedCarrier(channel), owner, owner._suites[0].templates[0], TestCase(), termination=Termination.STOPPED)
        self.assertIs(cleanup.termination, Termination.STOPPED)

    async def test_failed_upload_abandons_without_changing_the_request_identity(self) -> None:
        self.fail_append = True
        with self.assertRaises(OperationError) as failed:
            await self.cycle.artifact("capture.bin", b"abcde", request_id="failed")
        self.assertEqual(failed.exception.value.details["request_id"], "failed")
        self.assertEqual(self.identities, ["failed/create", "failed/append/0", "failed/abandon"])

    async def test_failed_attachment_never_deletes_a_published_file(self) -> None:
        self.fail_attach = True
        with self.assertRaises(OperationError) as failed:
            await self.cycle.artifact("capture.bin", b"abcde", request_id="published")
        self.assertEqual(failed.exception.value.details["request_id"], "published")
        self.assertEqual(self.identities[-2:], ["published/publish", "published/attach"])
        self.assertFalse(any(identity.endswith("/abandon") for identity in self.identities))


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
