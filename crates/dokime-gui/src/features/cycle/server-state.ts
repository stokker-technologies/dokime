/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === External Imports === */

import type { Wire } from "@/lib/rpc/canonical";
import type { EvidenceScope } from "@generated/host/model";
import { type Query, type QueryClient, replaceEqualDeep } from "@tanstack/svelte-query";

/* === Local Imports === */

import { createRuntimeProjectionRefreshCoordinator, type RuntimeProjectionRefreshCoordinator } from "@/app/live/runtime-refresh";

import type { ConnectedSession } from "@/app/native-session/session";
import { mapNativeDocument } from "@/lib/api/native-documents";
import {
  RECORD_TAIL,
  appendRecordTail,
  openNativeRecordStream,
  type NativeEvidenceSession,
  type RecordTail,
} from "@/lib/api/native-evidence";
import type { DocumentViewCard, DocumentViewPayload } from "@/lib/types";
import {
  followNativeDocument,
  type NativeDocumentCapture,
  type NativeDocumentRequest,
  type NativeDocumentSession,
} from "../../lib/api/native-document-session";
import { isClientCancellation, isHostReopen } from "../../lib/rpc/errors";
import { mergeDocumentProgress } from "@/features/cycle/document-query-model";
import { workflowQueryKeys } from "./workflow-query-keys";

/* === Constants === */

const GUI_RECONNECT_MS = 1_000;

/* === Types === */

export type RootDocument = {
  completed?: NativeDocumentCapture;
  current: NativeDocumentCapture;
  mapped: DocumentViewPayload;
};

export type CardRead = { document: NativeDocumentCapture; card: DocumentViewCard };

/* === Invalidation === */

export async function invalidateWorkflowResourceQueries(queryClient: QueryClient) {
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.runtimeShell() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.cycleDetails() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.executionDetails() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.prompts() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.notes() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.health() }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.traceability() }),
  ]);
}

export async function invalidateRuntimeProjectionQueries(queryClient: QueryClient) {
  const keepActiveRefetch = { cancelRefetch: false } as const;
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.cycleDetails() }, keepActiveRefetch),
    // A sealed execution never changes again: its detail is not re-read.
    queryClient.invalidateQueries(
      {
        predicate: (query) => !(query.state.data as { sealed?: boolean } | undefined)?.sealed,
        queryKey: workflowQueryKeys.executionDetails(),
      },
      keepActiveRefetch,
    ),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.prompts() }, keepActiveRefetch),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.notes() }, keepActiveRefetch),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.health() }, keepActiveRefetch),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.traceability() }, keepActiveRefetch),
  ]);
}

/** Re-read open documents after a change no document watch follows, such as an artifact upload. */
export async function invalidateWorkflowDocuments(queryClient: QueryClient) {
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: [...workflowQueryKeys.all, "documents"] }, { cancelRefetch: false }),
    queryClient.invalidateQueries({ queryKey: workflowQueryKeys.artifacts() }),
  ]);
}

export function nativeEpoch(session: ConnectedSession): string {
  const epoch = session.snapshot.connection.backend?.epoch;
  if (!epoch) {
    throw new Error("The connected native backend has no process epoch.");
  }
  return epoch;
}

export function nativeDocumentSession(session: ConnectedSession) {
  return { ...session.identity, own: session.own };
}

/* === Captured Documents === */

export function selectDocument(document: RootDocument): DocumentViewPayload {
  return document.mapped;
}

/**
 * Root query data owns native captures and their stable display projection:
 * a refresh keeps every unchanged card and plot of the projection as it was.
 */
export async function capturedDocument(
  queryClient: QueryClient,
  queryKey: readonly unknown[],
  capture: (previous: NativeDocumentCapture | null, publish: (document: NativeDocumentCapture) => void) => Promise<NativeDocumentCapture>,
): Promise<RootDocument> {
  const held = queryClient.getQueryData<RootDocument>(queryKey);
  let progress = held?.mapped;
  const completed = await capture(held?.completed ?? null, (document) => {
    progress = replaceEqualDeep(progress, mergeDocumentProgress(mapNativeDocument(document), progress));
    queryClient.setQueryData<RootDocument>(queryKey, { completed: held?.completed, current: document, mapped: progress });
  });
  if (held && completed === held.completed) {
    return held;
  }
  return { completed, current: completed, mapped: replaceEqualDeep(progress, mapNativeDocument(completed)) };
}

const cardRefreshes = new WeakMap<Query, RuntimeProjectionRefreshCoordinator>();

/** The Most Often a Live Document Re-Reads Its Cards. */
const GUI_DOCUMENT_REFRESH_MS = 5_000;

/**
 * Keep a document's structure query current from the host's document watch
 * while it is held, and re-read its card queries with each new pass, at most
 * once per refresh interval. Returns the release, which cancels the watch.
 */
export function holdDocumentWatch(
  queryClient: QueryClient,
  session: NativeDocumentSession,
  request: NativeDocumentRequest,
  rootKey: readonly unknown[],
  cardKey: readonly unknown[],
): () => void {
  const controller = new AbortController();
  let latest: NativeDocumentCapture | undefined;
  let applied = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const owner = JSON.stringify(cardKey);
  const publish = () => {
    timer = undefined;
    const document = latest;
    if (!document || controller.signal.aborted) return;
    latest = undefined;
    applied = Date.now();
    const held = queryClient.getQueryData<RootDocument>(rootKey);
    queryClient.setQueryData<RootDocument>(rootKey, {
      completed: document,
      current: document,
      mapped: replaceEqualDeep(held?.mapped, mapNativeDocument(document)),
    });
    // A Card Still Reading Keeps Its Request and Reads Again Once It Ends, So a Slow Card Never Blocks the Rest.
    const cards = queryClient.getQueryCache().findAll({
      predicate: (query) =>
        JSON.stringify(query.queryKey.slice(0, cardKey.length)) === owner && query.queryKey[cardKey.length + 2] === "cards",
    });
    for (const query of cards) {
      let refresh = cardRefreshes.get(query);
      if (!refresh) {
        refresh = createRuntimeProjectionRefreshCoordinator(() =>
          queryClient.invalidateQueries({ predicate: (candidate) => candidate === query }, { cancelRefetch: false }),
        );
        cardRefreshes.set(query, refresh);
      }
      void refresh.request({ ensureTrailing: query.isActive() && query.state.fetchStatus === "fetching" });
    }
  };
  const watch = async () => {
    while (!controller.signal.aborted && session.isCurrent()) {
      try {
        await followNativeDocument(
          session,
          request,
          (document) => {
            latest = document;
            timer ??= setTimeout(publish, Math.max(0, applied + GUI_DOCUMENT_REFRESH_MS - Date.now()));
          },
          controller.signal,
          queryClient.getQueryData<RootDocument>(rootKey)?.completed,
        );
        return;
      } catch (error) {
        if (controller.signal.aborted || isClientCancellation(error)) return;
        // A host deadline reopens the watch at once; any other end retries after a pause.
        if (!isHostReopen(error)) await new Promise((resolve) => setTimeout(resolve, GUI_RECONNECT_MS));
      }
    }
  };
  void watch();
  return () => {
    controller.abort();
    if (timer !== undefined) clearTimeout(timer);
  };
}

/* === Record Tails === */

/** One live record stream per scope, shared by every holder of that scope. */
const recordTails = new Map<string, { holders: number; stop: () => void }>();

/**
 * Keep one scope's tail appended from its record stream while anything holds
 * it. Returns the release; the last release cancels the stream.
 */
export type RecordTailDelivery = {
  openStream?: typeof openNativeRecordStream;
  schedule?: (publish: () => void) => number | null;
};

export function holdRecordTail(
  queryClient: QueryClient,
  session: NativeEvidenceSession,
  queryKey: readonly unknown[],
  scope: Wire<EvidenceScope> | null,
  { openStream = openNativeRecordStream, schedule = (publish) => window.requestAnimationFrame(publish) }: RecordTailDelivery = {},
): () => void {
  const key = JSON.stringify(queryKey);
  const held = recordTails.get(key);
  if (held) {
    held.holders += 1;
    return () => releaseRecordTail(key);
  }
  let stopped = false;
  let stream: Awaited<ReturnType<typeof openNativeRecordStream>> | undefined;
  let frame: number | null = null;
  const pending = new Map<string, RecordTail["records"][number]>();
  // Records a Full Batch Drops Before Its Frame Still Count Toward the Scope's Total.
  let dropped = 0;
  let cursor: RecordTail["cursor"] = null;
  const flush = () => {
    if (frame !== null) window.cancelAnimationFrame(frame);
    frame = null;
    if (stopped || !session.isCurrent()) {
      return;
    }
    const records = [...pending.values()];
    pending.clear();
    const through = cursor;
    const unseen = dropped;
    cursor = null;
    dropped = 0;
    queryClient.setQueryData<RecordTail>(queryKey, (current) => (current ? appendRecordTail(current, records, through, unseen) : current));
  };
  const follow = async () => {
    while (!stopped && session.isCurrent()) {
      const tail = queryClient.getQueryData<RecordTail>(queryKey);
      let reopen = false;
      try {
        stream = await openStream(session, scope, cursor ?? tail?.cursor);
        if (stopped) {
          await stream.cancel();
          return;
        }
        for await (const page of stream) {
          if (stopped) {
            break;
          }
          for (const record of page.records) {
            pending.set(record.record_id, record);
            if (pending.size > RECORD_TAIL) {
              const oldest = pending.keys().next().value;
              if (oldest !== undefined) pending.delete(oldest);
              dropped += 1;
            }
          }
          cursor = page.cursor ?? cursor;
          if (pending.size > 0) {
            frame ??= schedule(flush);
          }
        }
      } catch (error) {
        // A host deadline resumes from the cursor at once; any other end re-reads the tail below.
        reopen = isHostReopen(error);
      }
      stream = undefined;
      if (stopped || !session.isCurrent()) {
        return;
      }
      if (reopen) {
        continue;
      }
      flush();
      await queryClient.invalidateQueries({ queryKey, exact: true });
      await new Promise((resume) => window.setTimeout(resume, GUI_RECONNECT_MS));
    }
  };
  recordTails.set(key, {
    holders: 1,
    stop: () => {
      if (pending.size === 0 && cursor) {
        flush();
      }
      stopped = true;
      if (frame !== null) window.cancelAnimationFrame(frame);
      pending.clear();
      void stream?.cancel().catch(() => undefined);
    },
  });
  void follow();
  return () => releaseRecordTail(key);
}

function releaseRecordTail(key: string) {
  const held = recordTails.get(key);
  if (!held) {
    return;
  }
  held.holders -= 1;
  if (held.holders > 0) {
    return;
  }
  recordTails.delete(key);
  held.stop();
}
