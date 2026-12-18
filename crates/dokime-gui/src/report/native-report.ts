/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Decode Embedded Native Report Responses
 */

/* === Imports === */

// Third Party Imports
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { FileDescriptorSetSchema } from "@bufbuild/protobuf/wkt";
import {
  type DocumentsGetResponse,
  type FileReference,
  type PlotEnvelope,
  type ReportCapture,
  ReportCaptureSchema,
  ResultStatus,
} from "@generated/host/model";
// Local Imports
import type { CycleSnapshotSource } from "@/features/cycle/snapshot-source";
import { mapNativeNote } from "@/lib/api/native-annotation-projection";
import { mapArtifactMetadata } from "@/lib/api/native-content-projection";
import { assembleDocument, mapNativeDocument } from "@/lib/api/native-documents";
import { mapNativeExecution } from "@/lib/api/native-execution-projection";
import { mapNativeCyclePlan } from "@/lib/api/native-planning-projection";
import { mapNativePlotEnvelope } from "@/lib/api/native-plot-projection";
import { mapNativePrompts } from "@/lib/api/native-prompt-projection";
import { type CapturedRecord, decodeFrozenRecords } from "@/lib/api/native-record-projection";
import { mapNativeTraceability } from "@/lib/api/native-traceability-projection";
import { timestampIso } from "@/lib/api/native-values";
import { frozenRegistry } from "@/lib/host/schema-registry";
import { mapSuite } from "@/lib/host/suites";
import { cutKey, required, type Wire } from "@/lib/rpc/canonical";
import type { ArtifactRecord, DocumentViewPayload } from "@/lib/types";
import { frozenPlotState, type LivePlotStates } from "@/plots/live-frames";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Public Functions === */

export function readReportCapture(): ReportCapture {
  const data = document.getElementById("hub-report-data")?.textContent?.trim();
  if (!data) throw new Error("Open Report: Create a Report with Reports/Create First");
  const bytes = Uint8Array.from(atob(data), (character) => character.charCodeAt(0));
  return fromBinary(ReportCaptureSchema, bytes);
}

export async function materializeReport(capture: ReportCapture) {
  const urls = await fileUrls(capture);
  const source = await reportSource(capture, urls);
  return { source, executionId: capture.report?.testExecutionId ?? null };
}

export function reportOutcome(source: CycleSnapshotSource): { label: string; variant: "success" | "destructive" | "secondary" } {
  if (source.result === ResultStatus.PASSED) return { label: "Passed", variant: "success" };
  if (source.result === ResultStatus.FAILED) return { label: "Failed", variant: "destructive" };
  return { label: "Not Evaluated", variant: "secondary" };
}

async function reportSource(capture: ReportCapture, urls: Map<string, Blob>): Promise<CycleSnapshotSource> {
  const metadata = required(capture.report, "Open Report Metadata");
  const cycle = required(capture.cycle?.cycle, "Open Report Cycle");
  const plan = mapNativeCyclePlan(
    cycle,
    capture.cases.map((entry) => {
      const detail = required(entry.detail?.value, "Open Report Case");
      return {
        detail,
        item: required(detail.summary, "Open Report Case Summary"),
        parameters: required(entry.parameters, "Open Report Case Parameters").parameters,
      };
    }),
    capture.suites.map((reply) => mapSuite(required(reply.value, "Open Report Suite"))),
  );
  const documents = new Map<string | null, DocumentViewPayload>();
  const plots = new Map<string | null, LivePlotStates>();
  if (capture.document) {
    const document = await reportDocument(capture.document);
    documents.set(null, document);
    plots.set(null, frozenPlots(document, []));
  }
  const traceability = new Map(
    capture.executions.map((entry) => {
      const detail = required(entry.detail?.execution, "Open Report Execution");
      const id = required(detail.summary, "Open Report Execution Summary").executionId;
      return [
        id,
        mapNativeTraceability(
          entry.traceability.flatMap((reply) => reply.snapshots),
          { cycleId: cycle.cycleId, executionId: id },
          "Open Report Traceability",
        ),
      ];
    }),
  );
  const executions = capture.executions.map((entry) =>
    mapNativeExecution(
      {
        detail: required(entry.detail?.execution, "Open Report Execution"),
        inputs: required(entry.inputs, "Open Report Inputs").parameters,
        outputs: required(entry.outputs, "Open Report Outputs").parameters,
        steps: required(entry.steps, "Open Report Steps").steps,
        criteria: required(entry.steps, "Open Report Steps").criteria,
      },
      plan.cases,
      cycle,
    ),
  );
  const captured = new Map<string, CapturedRecord[]>();
  for (const record of capture.records.flatMap((reply) => reply.records)) {
    const id = record.scope?.executionId ?? "";
    const bucket = captured.get(id);
    if (bucket) bucket.push(record);
    else captured.set(id, [record]);
  }
  const records = [];
  for (const entry of capture.executions) {
    const detail = required(entry.detail?.execution, "Open Report Execution");
    const id = required(detail.summary, "Open Report Execution Summary").executionId;
    const document = await reportDocument(required(entry.document, "Open Report Document"));
    documents.set(id, document);
    plots.set(id, frozenPlots(document, required(entry.plots, "Open Report Plots").envelopes));
    const types = create(FileDescriptorSetSchema, {
      file: entry.schemas.flatMap((reply) => required(reply.types, "Open Report Schemas").file),
    });
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", toBinary(FileDescriptorSetSchema, types)));
    if (cutKey(digest) !== cutKey(required(detail.schemas, "Open Report Schema Digest").digest))
      throw new Error("Open Report: Restore Its Digest-Matched Frozen Schemas");
    const registry = frozenRegistry(types);
    // Appended One by One: Spreading a Large Execution's Records Exceeds the Argument Limit.
    for (const record of decodeFrozenRecords(captured.get(id) ?? [], registry, detail.schemas?.records)) records.push(record);
  }
  const artifacts = capture.artifacts.map((reply) =>
    attachFile(mapArtifactMetadata(required(reply.metadata, "Open Report Artifact")), reply.file, urls),
  );
  const cycleTraceability = mapNativeTraceability(
    capture.executions.flatMap((entry) => entry.traceability.flatMap((reply) => reply.snapshots)),
    { cycleId: cycle.cycleId },
    "Open Report Traceability",
  );
  const notes = capture.notes.flatMap((reply) => reply.notes).map(mapNativeNote);
  return {
    generatedAt: timestampIso(metadata.generatedAt),
    plan,
    executions,
    result: cycle.result?.status ?? null,
    records,
    notes,
    prompts: capture.executions.flatMap((entry) => entry.prompts.flatMap((reply) => mapNativePrompts(reply.prompts))),
    artifacts,
    document: (id) => documents.get(id) ?? null,
    executionArtifacts: (id) => (id === null ? [] : artifacts.filter((artifact) => artifact.scope?.executionId === id)),
    plotStates: (id) => plots.get(id) ?? new Map(),
    traceability: (id) => (id === null ? cycleTraceability : (traceability.get(id) ?? null)),
    warnings: metadata.warnings,
  };
}

/* === Private Functions === */

async function reportDocument(reply: DocumentsGetResponse): Promise<DocumentViewPayload> {
  const first = reply.frames[0]?.frame?.kind;
  if (first?.case !== "header") throw new Error("Open Report: Restore Its Document Header");
  const header = first.value;
  const scope = required(header.scope, "Open Report Document Scope");
  const frames = (async function* () {
    yield* reply.frames;
  })();
  const document = await assembleDocument(
    frames,
    {
      scope: { cycleId: required(scope.cycleId, "Open Report Cycle Scope"), executionId: scope.executionId ?? "" },
      documentId: header.documentId,
      epoch: required(header.frontiers, "Open Report Document Frontiers").processEpoch,
    },
    () => true,
  );
  return mapNativeDocument(document);
}

/** Every declared plot: one the host could not capture says so instead of waiting for a frame. */
function frozenPlots(document: DocumentViewPayload, envelopes: PlotEnvelope[]): LivePlotStates {
  const declared = new Map(document.cards.flatMap((card) => card.plots).map((plot) => [plot.plot_id, plot.plot_type]));
  const states = new Map([...declared.keys()].map((id) => [id, frozenPlotState(null)]));
  for (const envelope of envelopes) {
    const plotType = required(declared.get(envelope.plotId), "Open Report Plot Binding");
    states.set(envelope.plotId, frozenPlotState(mapNativePlotEnvelope(envelope, plotType)));
  }
  return states;
}

function fileKey(file: Wire<FileReference>): string {
  return `${file.length}/${[...file.sha256].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

/** Every embedded file, its digest checked concurrently, held as a Blob; a link is made only for an artifact that names it. */
async function fileUrls(capture: ReportCapture): Promise<Map<string, Blob>> {
  const verified = await Promise.all(
    capture.files.map(async (entry) => {
      const file = required(entry.file, "Open Report File Reference");
      const blob = new Blob(
        entry.reads.map((reply) => reply.data as Uint8Array<ArrayBuffer>),
        { type: file.metadata?.mediaType || "application/octet-stream" },
      );
      const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", await blob.arrayBuffer()));
      if (BigInt(blob.size) !== file.length || cutKey(digest) !== cutKey(file.sha256))
        throw new Error("Open Report: Restore Its Digest-Matched File Bytes");
      return [fileKey(file), blob] as const;
    }),
  );
  return new Map(verified);
}

/** An artifact whose bytes never reached the report, such as an abandoned growing artifact, stays listed without a link. */
function attachFile(artifact: ArtifactRecord, file: Wire<FileReference> | undefined, urls: Map<string, Blob>): ArtifactRecord {
  const blob = file ? urls.get(fileKey(file)) : undefined;
  if (!blob) return { ...artifact, href: null, downloadHref: null, stream_state: null };
  // An object URL points at the embedded bytes without copying or re-encoding them; it lives as long as the report page.
  const url = URL.createObjectURL(artifact.media_type ? blob.slice(0, blob.size, artifact.media_type) : blob);
  return { ...artifact, href: url, downloadHref: url };
}

/* === Entry Point === */
