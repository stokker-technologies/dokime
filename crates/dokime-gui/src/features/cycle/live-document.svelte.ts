// Dokime — SPDX-License-Identifier: Apache-2.0
import type { EvidenceScope } from "@generated/host/model";
import { createQuery } from "@tanstack/svelte-query";
import type { ConnectedSession } from "../../app/native-session/session";
import { fetchNativeNotes } from "../../lib/api/native-annotations";
import { fetchNativeExecutionArtifacts, followNativeArtifactSize } from "../../lib/api/native-content";
import { fetchNativeRecordTail } from "../../lib/api/native-evidence";
import { fetchNativeTraceability } from "../../lib/api/native-observation";
import { fetchNativePrompts } from "../../lib/api/native-prompts";
import { failureOf } from "../../lib/notification-details";
import type { Wire } from "../../lib/rpc/canonical";
import type { ArtifactRecord } from "../../lib/types";
import { createDocumentSurface, type DocumentSurface, type DocumentSurfaceOptions, surfaceCards } from "./document-surface.svelte";
import { holdRecordTail, type RecordTailDelivery } from "./server-state";
import { workflowQueryKeys } from "./workflow-query-keys";

const GUI_EVIDENCE_GC_MS = 30_000;

type RecordTailSource = RecordTailDelivery & { fetch?: typeof fetchNativeRecordTail };

export function createRecordsQuery(
  session: () => ConnectedSession,
  read: () => { enabled: boolean; scope: Wire<EvidenceScope> | null },
  source?: RecordTailSource,
) {
  // A New Object With the Same Scope Keeps Its Stream.
  const scopeKey = $derived(JSON.stringify(read().scope));
  const scope = $derived(JSON.parse(scopeKey) as Wire<EvidenceScope> | null);
  const enabled = $derived(read().enabled);
  const queryKey = $derived([...workflowQueryKeys.records(), session().identity.generation, scope]);
  const client = () => session().queryClient;
  const query = createQuery(() => {
    const { identity } = session();
    const held = scope;
    return {
      enabled,
      queryKey,
      queryFn: () => (source?.fetch ?? fetchNativeRecordTail)(identity, held),
      gcTime: GUI_EVIDENCE_GC_MS,
      staleTime: Number.POSITIVE_INFINITY,
    };
  }, client);
  const loaded = $derived(query.isSuccess);
  $effect(() => {
    if (enabled && loaded) {
      const { identity, own } = session();
      return holdRecordTail(client(), { ...identity, own }, queryKey, scope, source);
    }
  });
  return query;
}

/** The Surface Of A Connected Session: Each Evidence Kind Is One Query, Whose Options Follow Only Their Own Inputs. */
export function createLiveDocumentSurface(
  session: () => ConnectedSession,
  options: DocumentSurfaceOptions,
  source?: RecordTailSource,
): DocumentSurface {
  const surface: DocumentSurface = createDocumentSurface(options, {
    get artifacts() {
      return files.data ?? [];
    },
    get notes() {
      return notes.data ?? [];
    },
    get prompts() {
      return prompts.data ?? [];
    },
    get records() {
      return records.data?.records ?? [];
    },
    // The Host Counts the Scope's Records; the Tail Holds Only Its Newest.
    get recordTotal() {
      return records.data?.total ?? 0;
    },
    // A Tail That Cannot Be Read Says So Instead of Reading as an Empty Run.
    get recordsFailure() {
      return recordsFailure;
    },
    get traceability() {
      return traceability.data ?? null;
    },
  });
  const scope = $derived(surface.scope);
  const executionId = $derived(scope.executionId ?? null);
  const cards = $derived(surfaceCards(surface.sections));
  const shows = (...kinds: string[]) => cards.some((card) => kinds.includes(card.kind));
  const notesShown = $derived(shows("notes"));
  const traceabilityShown = $derived(shows("traceability"));
  const client = () => session().queryClient;
  const files = createQuery(() => {
    const { identity } = session();
    const id = executionId;
    return {
      // Every Execution Page Shows Its Artifacts, Whether or Not the Document Authors a Card for Them.
      enabled: Boolean(id),
      queryFn: () => fetchNativeExecutionArtifacts(identity, id ?? ""),
      queryKey: [...workflowQueryKeys.artifacts(id), identity.generation],
      staleTime: Infinity,
    };
  }, client);
  const notes = createQuery(() => {
    const { identity } = session();
    const at = scope;
    return {
      enabled: notesShown && Boolean(at.cycleId),
      queryFn: () => fetchNativeNotes(identity, at),
      queryKey: [...workflowQueryKeys.notes(), identity.generation, at],
    };
  }, client);
  // One Read Serves Every Execution of the Cycle; the Surface Keeps Those of Its Scope. A Planned Case Has None.
  const prompts = createQuery(() => {
    const { identity } = session();
    const { caseId, cycleId } = scope;
    return {
      enabled: Boolean(cycleId) && !caseId,
      queryFn: () => fetchNativePrompts(identity, cycleId ?? ""),
      queryKey: [...workflowQueryKeys.prompts(), cycleId, "all", identity.generation],
    };
  }, client);
  const traceability = createQuery(() => {
    const { identity } = session();
    const at = scope;
    return {
      // Every Execution Page Shows Its Traceability, Whether or Not the Document Authors a Card for It.
      enabled: traceabilityShown || Boolean(executionId),
      queryFn: () => fetchNativeTraceability(identity, at),
      queryKey: [...workflowQueryKeys.traceability(at), identity.generation],
      gcTime: GUI_EVIDENCE_GC_MS,
    };
  }, client);
  // Every Page Shows Its Records Section, So the Tail Is Read Whatever the Document Authors. A Planned Case Has
  // No Records Yet, and the Host Refuses a Case Scope, So Its Section Stays Empty Until the Case Starts.
  const records = createRecordsQuery(session, () => ({ enabled: !scope?.caseId && !scope?.sessionId, scope }), source);
  // A Growing Artifact's Size Follows Its Own Upload; Only Its Creation and Close Re-List the Execution. Identifiers
  // Are Hexadecimal, So the Joined Set Changes Only When Artifacts Start or Stop Growing.
  const growing = $derived(
    (files.data ?? [])
      .filter((artifact) => artifact.stream_state === "streaming")
      .map((artifact) => artifact.artifact_id)
      .join(","),
  );
  $effect(() => {
    const { identity } = session();
    const key = [...workflowQueryKeys.artifacts(executionId), identity.generation];
    const follows: { cancel(): Promise<void> }[] = [];
    let active = true;
    for (const id of growing.split(",").filter(Boolean)) {
      // A Follow That Fails Leaves the Listed Size; the Artifact's Close Re-Lists It.
      void (async () => {
        const sizes = await followNativeArtifactSize(identity, id);
        if (!active) return void (await sizes.cancel());
        follows.push(sizes);
        for await (const size of sizes)
          client().setQueryData<ArtifactRecord[]>(key, (records) =>
            // The Follow Counts Durable Bytes, Which Never Pass the Accepted Size the List Reported.
            records?.map((record) =>
              record.artifact_id === id ? { ...record, size_bytes: Math.max(record.size_bytes ?? 0, size) } : record,
            ),
          );
      })().catch(() => undefined);
    }
    return () => {
      active = false;
      for (const follow of follows) void follow.cancel().catch(() => undefined);
    };
  });
  const recordsFailure = $derived(records.error ? failureOf(records.error, "Records Unavailable") : null);
  return surface;
}
