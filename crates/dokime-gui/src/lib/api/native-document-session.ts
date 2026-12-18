/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Native Document Operations
 */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

import { documentsGet, documentsWatch, plotsSettingsGet, plotsSettingsSet } from "@/lib/host/client";

import { cutKey, required } from "@/lib/rpc/canonical";

import type { SessionIdentity } from "@/lib/rpc/transport";

import type { DocumentDownsampleTechnique, DocumentTrace } from "@/lib/types";

import { ColorScale, Downsample, TraceAxis } from "@generated/host/model";

import { assembleDocument, sameFrontiers, type CompletedDocument } from "@/lib/api/native-documents";

import type { DocumentFrame } from "@generated/host/model";

/* === Re-Exports === */

/* === Constants === */

const COLOR_SCALES = {
  thermal: ColorScale.THERMAL,
  viridis: ColorScale.VIRIDIS,
  cividis: ColorScale.CIVIDIS,
  inferno: ColorScale.INFERNO,
} as const;

const DOCUMENT_FRAME_PAGE_SIZE = 32;

/* === Types === */

export interface NativeDocumentRequest {
  at?: Parameters<typeof documentsGet>[1]["at"];
  cycleId: string;
  executionId: string;
  documentId: string;
  epoch: string;
  structureOnly?: boolean;
  cardIds?: string[];
  page?: string;
}

export interface NativeDocumentSession extends SessionIdentity {
  /** Keep the stream attached to the owning generation until it settles. */
  own(dispose: () => void): () => void;
}

export interface NativeDocumentCapture extends CompletedDocument {
  resolvedAt: NonNullable<NativeDocumentRequest["at"]>;
}

/** One operator edit of a plot's display settings on a running cycle's frozen document. */
export interface PlotSettingsUpdate {
  cycleId: string;
  executionId: string;
  documentId: string;
  plotId: string;
  /** `null` restores the host default; `0` keeps every sample. Absent keeps the saved count. */
  displayPoints?: number | null;
  /** Absent keeps the saved technique. */
  downsample?: DocumentDownsampleTechnique;
  /** The viewer's traces; empty restores the document's. Absent keeps the saved traces. */
  traces?: DocumentTrace[];
}

/* === Classes === */

/* === Public Functions === */

/**
 * Persist a plot's display settings and traces into the execution's frozen
 * document, so the live view and the sealed report render the same plot.
 *
 */
export async function updatePlotSettings(session: SessionIdentity, update: PlotSettingsUpdate): Promise<void> {
  if (!session.isCurrent()) throw new Error("The backend connection was replaced.");
  if (!update.cycleId || !update.executionId || !update.documentId || !update.plotId) {
    throw new Error("An execution document and a plot are required.");
  }
  const variants = {
    auto: Downsample.AUTO,
    raw: Downsample.RAW,
    min_max: Downsample.MIN_MAX,
    lttb: Downsample.LTTB,
  } as const;
  const identity = {
    scope: { cycleId: update.cycleId, executionId: update.executionId },
    documentId: update.documentId,
    plotId: update.plotId,
  };
  const current = await plotsSettingsGet(session, identity);
  const saved = current.value;
  await plotsSettingsSet(session, {
    ...identity,
    expectedRevision: current.revision,
    requestId: crypto.randomUUID(),
    value: {
      displayPoints: update.displayPoints === undefined ? saved?.displayPoints : (update.displayPoints ?? undefined),
      downsample: update.downsample === undefined ? saved?.downsample : variants[update.downsample],
      traces:
        update.traces === undefined
          ? saved?.traces
          : update.traces.map((trace) => ({
              y: trace.y,
              ...(trace.z ? { z: trace.z } : {}),
              axis: trace.axis === "right" ? TraceAxis.RIGHT : TraceAxis.LEFT,
              ...(trace.color ? { color: trace.color, colorScale: COLOR_SCALES[trace.color_scale ?? "thermal"] } : {}),
            })),
    },
  });
  if (!session.isCurrent()) throw new Error("The backend connection was replaced.");
}

/** The display points the operator saved for each plot, `null` where none is saved. */
export async function savedPlotPoints(
  session: SessionIdentity,
  scope: { cycleId: string; executionId: string; documentId: string },
  plotIds: readonly string[],
): Promise<Record<string, number | null>> {
  const saved = await Promise.all(
    plotIds.map((plotId) =>
      plotsSettingsGet(session, {
        scope: { cycleId: scope.cycleId, executionId: scope.executionId },
        documentId: scope.documentId,
        plotId,
      }),
    ),
  );
  return Object.fromEntries(plotIds.map((plotId, index) => [plotId, saved[index].value?.displayPoints ?? null]));
}

/** Read bounded document pages at one cut and assemble their frames. */
export async function fetchNativeDocument(
  session: NativeDocumentSession,
  request: NativeDocumentRequest,
  signal?: AbortSignal,
  previous?: NativeDocumentCapture | null,
  publish?: (document: NativeDocumentCapture) => void,
): Promise<NativeDocumentCapture> {
  if (request.cardIds?.length && !request.at) throw new Error("Read Card Results: Refresh the Document to Select Its Cut");
  const scope = createDocumentScope(request);
  const documentId = request.executionId && request.documentId === "default" ? "" : request.documentId;
  let cancelled = false;
  const dispose = session.own(() => {
    cancelled = true;
  });
  const active = () => !cancelled && !signal?.aborted && session.isCurrent();
  let at: NativeDocumentRequest["at"] = request.at;
  const frames = (async function* () {
    let pageToken = request.page ?? "";
    const tokens = new Set<string>();
    for (let index = 0; index < 4096; index++) {
      if (!active()) throw new Error("Read Document: Selection Changed or Transfer Cancelled");
      const reply = await documentsGet(session, {
        scope,
        documentId,
        structureOnly: request.structureOnly ?? false,
        cardIds: request.cardIds ?? [],
        pageToken,
        maxFrames: DOCUMENT_FRAME_PAGE_SIZE,
        at,
      });
      const cut = required(reply.resolvedAt, "Read Document Cut");
      if (at && cutKey(at) !== cutKey(cut)) invalid("retained document cut changed");
      at = cut;
      for (const frame of reply.frames) yield frame;
      if (!reply.nextPageToken) return;
      if (tokens.has(reply.nextPageToken)) invalid("document continuation did not advance");
      pageToken = reply.nextPageToken;
      tokens.add(pageToken);
    }
    invalid("document page budget exceeded");
  })();
  try {
    const document = await assembleDocument(
      frames,
      { scope, documentId, epoch: request.epoch, structureOnly: request.structureOnly, cardIds: request.cardIds },
      active,
      publish ? (document) => publish(Object.assign(document, { resolvedAt: required(at, "Read Document Cut") })) : undefined,
      async (header) => {
        if (
          previous &&
          cutKey(previous.resolvedAt.revisions) === cutKey(at?.revisions) &&
          previous.complete !== false &&
          ![...previous.bindings].some(
            ([id, binding]) => (!request.cardIds?.length || request.cardIds.includes(id)) && binding.result?.kind.case === "failure",
          ) &&
          sameFrontiers(header.frontiers, previous.header.frontiers)
        )
          return previous;
        return undefined;
      },
    );
    return Object.assign(document, { resolvedAt: required(at, "Read Document Cut") });
  } finally {
    dispose();
  }
}

/**
 * Follow a live document's structure through the host's document watch. Each
 * pass the watch sends ends with its completion frame and is assembled at its
 * own cut; a pass that reads the same inputs as the one before is skipped.
 * Returns once the host ends the watch, such as after its execution closed.
 */
export async function followNativeDocument(
  session: NativeDocumentSession,
  request: NativeDocumentRequest,
  apply: (document: NativeDocumentCapture) => void,
  signal?: AbortSignal,
  held?: NativeDocumentCapture,
): Promise<void> {
  const scope = createDocumentScope(request);
  const documentId = request.executionId && request.documentId === "default" ? "" : request.documentId;
  let cancelled = false;
  const stream = await documentsWatch(session, { scope, documentId, structureOnly: true, maxFrames: DOCUMENT_FRAME_PAGE_SIZE });
  const dispose = session.own(() => {
    cancelled = true;
    void stream.cancel();
  });
  const active = () => !cancelled && !signal?.aborted && session.isCurrent();
  signal?.addEventListener("abort", () => void stream.cancel(), { once: true });
  let previous = held;
  let pass: DocumentFrame[] = [];
  let at: NativeDocumentRequest["at"];
  try {
    for await (const reply of stream) {
      if (!active()) return;
      if (reply.resyncRequired) throw new Error(reply.resyncRequired.message || "Watch Document: Resynchronize");
      at = required(reply.resolvedAt, "Watch Document Cut");
      for (const frame of reply.frames) {
        pass.push(frame);
        if (frame.frame?.kind.case !== "completion") continue;
        const frames = pass;
        pass = [];
        const resolvedAt = at;
        const document = await assembleDocument(
          (async function* () {
            yield* frames;
          })(),
          { scope, documentId, epoch: request.epoch, structureOnly: true },
          active,
          undefined,
          async (header) =>
            previous &&
            cutKey(previous.resolvedAt.revisions) === cutKey(resolvedAt.revisions) &&
            sameFrontiers(header.frontiers, previous.header.frontiers)
              ? previous
              : undefined,
        );
        if (document === previous) continue;
        previous = Object.assign(document, { resolvedAt });
        apply(previous);
      }
    }
  } finally {
    dispose();
  }
}

function createDocumentScope(request: NativeDocumentRequest) {
  return {
    cycleId: request.cycleId,
    executionId: request.executionId,
  };
}

/* === Private Functions === */

function invalid(message: string): never {
  throw new Error(`Document transfer rejected: ${message}`);
}

/* === Entry Point === */
