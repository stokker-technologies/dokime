/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === External Imports === */

import { toast } from "@/lib/notifications";
import { failureOf } from "@/lib/notification-details";
import type { QueryClient } from "@tanstack/svelte-query";

/* === Local Imports === */

import type { ConnectedSession } from "@/app/native-session/session";
import { invalidateRuntimeProjectionQueries } from "@/features/cycle/server-state";
import { workflowQueryKeys } from "@/features/cycle/workflow-query-keys";
import { cyclesHomeQueryKeys } from "@/features/cycles-home/cycles-query-options";
import { exploreQueryKeys } from "@/features/explore/explore-queries";
import type { RuntimeStateFrame } from "@/lib/api/native-observation";
import { openNativeRuntimeStream } from "@/lib/api/native-observation";
import { isClientCancellation, isHostReopen } from "@/lib/rpc/errors";
import { type BackendOperationsPatch, hubStore } from "@/stores/hub-store";
import { createRuntimeProjectionRefreshCoordinator, runtimeStateOf, type RuntimeProjectionRefreshCoordinator } from "./runtime-refresh";

/* === Constants === */

const GUI_RECONNECT_MS = 1_000;
const EMPTY_OPERATIONS: NonNullable<BackendOperationsPatch["operations"]> = [];

/* === Runtime stream ===
   The single live subscription. Native frames carry an observed cursor and
   lifecycle flags; the generation-scoped queries re-read each affected
   projection through the same native session. */

/* === Public Functions === */

export function observeRuntime(session: ConnectedSession): () => void {
  const { queryClient } = session;
  const { setHubState } = hubStore.getState();
  let active = true;
  let stream: Awaited<ReturnType<typeof openNativeRuntimeStream>> | undefined;
  let retry: number | undefined;
  const refreshCoordinator = createRuntimeProjectionRefreshCoordinator(async () => {
    await Promise.all([
      invalidateRuntimeProjectionQueries(queryClient),
      queryClient.invalidateQueries({ queryKey: workflowQueryKeys.runtimeShell() }, { cancelRefetch: false }),
      // Artifacts Are Created and Closed With a Runtime Change; Growing Bytes Are Followed per Artifact.
      queryClient.invalidateQueries({ queryKey: workflowQueryKeys.artifacts() }, { cancelRefetch: false }),
      queryClient.invalidateQueries({ queryKey: cyclesHomeQueryKeys.all }, { cancelRefetch: false }),
      // An Open History Page Follows Executions as They Start and Seal; Closed Ones Only Go Stale.
      queryClient.invalidateQueries({ queryKey: exploreQueryKeys.all }, { cancelRefetch: false }),
    ]);
  });

  const connect = async () => {
    if (!active || !session.identity.isCurrent()) {
      return;
    }
    // A Host Deadline Reopens The Watch At Once, Silently.
    let reopen = false;
    try {
      stream = await openNativeRuntimeStream({ ...session.identity, own: session.own }, undefined);
      if (!active || !session.identity.isCurrent()) {
        await stream.cancel();
        return;
      }
      setHubState({ connection: "connected", error: null });
      let observed: string | null = null;
      for await (const frame of stream) {
        if (!active) {
          break;
        }
        observed = handleRuntimeFrame(
          frame,
          observed,
          queryClient,
          refreshCoordinator,
          setHubState,
          session.identity.generation,
          () => active && session.identity.isCurrent(),
        );
      }
    } catch (error: unknown) {
      reopen = isHostReopen(error);
      if (active && session.identity.isCurrent() && !isClientCancellation(error) && !reopen) {
        toast.error(failureOf(error, "Runtime Stream Failed"), { context: "background" });
        setHubState({
          error: failureOf(error, "Operation Failed").message,
        });
      }
    } finally {
      stream = undefined;
      if (active && session.identity.isCurrent()) {
        if (reopen) {
          void connect();
        } else {
          setHubState({ connection: "reconnecting", operations: EMPTY_OPERATIONS });
          retry = window.setTimeout(() => void connect(), GUI_RECONNECT_MS);
        }
      }
    }
  };

  void connect();
  return () => {
    active = false;
    if (retry !== undefined) {
      window.clearTimeout(retry);
    }
    refreshCoordinator.dispose();
    void stream?.cancel();
  };
}

/* === Private Functions === */

function handleRuntimeFrame(
  frame: RuntimeStateFrame,
  observed: string | null,
  queryClient: QueryClient,
  refreshCoordinator: RuntimeProjectionRefreshCoordinator,
  setHubState: (patch: BackendOperationsPatch) => void,
  sessionGeneration: string,
  isActive: () => boolean,
): string | null {
  setHubState({ error: null, operations: EMPTY_OPERATIONS, sync: frame.overview?.sync ?? null });
  if (frame.overview?.shuttingDown) {
    setHubState({ connection: "reconnecting" });
  }
  /* Projections, artifacts included, follow changes to the state cursor. */
  const cursor = runtimeStateOf(frame);
  if (frame.opening || (cursor !== null && cursor !== observed)) {
    const ensureTrailing =
      queryClient.isFetching({
        predicate: (query) => query.queryKey[0] === workflowQueryKeys.all[0] && query.queryKey.at(-1) === sessionGeneration,
      }) > 0;
    void refreshCoordinator.request({ ensureTrailing }).catch((error: unknown) => {
      if (!isActive()) {
        return;
      }
      toast.error(failureOf(error, "Runtime Stream Failed"), { context: "background" });
      setHubState({ error: failureOf(error, "Runtime Stream Failed").message });
    });
  }
  return cursor ?? observed;
}
