/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/*
 * Live Plots Retain One Bounded Frame: Each Revision Replaces It Whole.
 */

/* === Local Imports === */

import type { PlotPayloadDiagnostics } from "@generated/host/model";
import type { Wire } from "../lib/rpc/canonical";
import { failureOf, type NotificationFailure } from "../lib/notification-details";
import { summaryInFlight } from "../lib/statistics";
import type { PlotPayload, PlotPayloadEnvelope, PlotPayloadStreamMessage } from "../lib/types";

/* === Types === */

export type LivePlotStatus = "idle" | "loading" | "waiting" | "live" | "reconnecting" | "error";

export type LivePlotState = {
  /** The retained frame the renderer draws. */
  payload: PlotPayload | null;
  diagnostics: Wire<PlotPayloadDiagnostics> | null;
  /** The latest applied revision; older frames are counted as dropped. */
  revision: number;
  epoch: string | null;
  selection: string | null;
  status: LivePlotStatus;
  error: string | null;
  failure?: NotificationFailure;
  droppedBatches: number;
  /** A window, zoom or plot change asked for summaries not yet delivered. */
  summaryInFlight: boolean;
  /** When the watch first said this plot is subscribed and reading, in epoch ms. */
  waitingSince?: number | null;
  /** When the watch last said so; each keepalive moves it and re-renders the wait. */
  heardAt?: number | null;
  /** How far the plot trails its sources, in whole seconds, and when that was last reported; null while it keeps up. */
  behind?: { seconds: number; at: number } | null;
};

export type LivePlotStateMap = Record<string, LivePlotState>;

/** Plot States Keyed By Plot: A Reader Of One Plot Follows Only That Plot. */
export type LivePlotStates = ReadonlyMap<string, LivePlotState>;

/* === Public Functions === */

export function emptyLivePlotState(): LivePlotState {
  return {
    payload: null,
    diagnostics: null,
    revision: 0,
    epoch: null,
    selection: null,
    status: "idle",
    error: null,
    droppedBatches: 0,
    summaryInFlight: false,
    waitingSince: null,
    heardAt: null,
  };
}

/**
 * A plot after the watch's pending notice at `now`: still without a frame,
 * it waits quietly, counting from the first notice; a plot that already draws
 * a frame, or reports an error, is left as it is.
 */
export function markPlotPending(current: LivePlotState, now: number): LivePlotState {
  if (current.payload || current.status === "error") return current;
  return { ...current, status: "waiting", error: null, waitingSince: current.waitingSince ?? now, heardAt: now };
}

/**
 * The plots after the watch's pending notice for `plotId`. Only a plot of this
 * watch moves; a plot it no longer requests is left out of the map.
 */
export function applyPendingNotice(current: LivePlotStateMap, plotId: string, now: number): LivePlotStateMap {
  const plot = current[plotId];
  if (!plot) return current;
  const next = markPlotPending(plot, now);
  return next === plot ? current : { ...current, [plotId]: next };
}

/** The quiet wait a pending plot shows, with how long it has waited. */
export function plotWaitingLabel(state: Pick<LivePlotState, "waitingSince" | "heardAt">): string {
  const since = state.waitingSince ?? null;
  const heard = state.heardAt ?? null;
  const seconds = since !== null && heard !== null ? Math.max(0, Math.round((heard - since) / 1_000)) : 0;
  return `Waiting for Data \u00b7 ${seconds} s`;
}

/** Once Refreshes Keep Up, a Plot Keeps Its Behind State This Long, So Alternating Slow and Quick Refreshes Never Flicker. */
const BEHIND_HOLD_MS = 5_000;

/**
 * How far a plot trails its sources after the watch reported `behindMs` at
 * `now`. The host reports only lag beyond a refresh interval and a write
 * flush, so any report shows at once; it clears only once refreshes kept up
 * for a while.
 */
export function behindState(previous: LivePlotState["behind"], behindMs: number, now: number): LivePlotState["behind"] {
  if (behindMs > 0) return { seconds: Math.max(1, Math.round(behindMs / 1_000)), at: now };
  return previous && now - previous.at < BEHIND_HOLD_MS ? previous : null;
}

/** The plots of one watch after it reported `behindMs` at `now`; an unchanged plot keeps its state. */
export function applyBehind(current: LivePlotStateMap, plotIds: readonly string[], behindMs: number, now: number): LivePlotStateMap {
  let next = current;
  for (const id of plotIds) {
    const plot = next[id];
    if (!plot) continue;
    const behind = behindState(plot.behind, behindMs, now);
    if (behind !== (plot.behind ?? null)) next = { ...next, [id]: { ...plot, behind } };
  }
  return next;
}

/**
 * The marker of a drawn plot whose frame is stale or behind, or `null` while
 * it is current. A plot that drew a frame keeps it through a failed refresh,
 * so the failure reads as a compact marker instead of replacing the plot; slow
 * refreshes read as how far the plot trails, never as a failure.
 */
export function staleFrame(
  state: Pick<LivePlotState, "payload" | "status" | "error" | "behind">,
): { label: string; detail: string } | null {
  if (!state.payload) return null;
  if (state.status === "reconnecting" || state.status === "error") {
    return { label: state.status === "reconnecting" ? "Stale · Retrying" : "Stale", detail: state.error ?? "The plot stopped refreshing." };
  }
  if (!state.behind) return null;
  return {
    label: `Behind by ${state.behind.seconds} s`,
    detail: "Refreshes take longer than their interval; the plot shows the newest data read so far and keeps refreshing.",
  };
}

/** One plot's state after a batch of its stream messages, in arrival order. */
export function applyPlotMessages(current: LivePlotState, messages: readonly PlotPayloadStreamMessage[]): LivePlotState {
  let next = current;
  for (const message of messages) {
    // An error frame reports one plot's failure and carries no revision of its own.
    if (message.kind === "error") {
      next = {
        ...next,
        failure: failureOf({ message: message.warnings[0] ?? "Plot stream returned an error." }, "Plot Stream Failed"),
        error: message.warnings[0] ?? "Plot stream returned an error.",
        status: "error",
        summaryInFlight: summaryInFlight("failed"),
      };
      continue;
    }
    // A snapshot opens its own origin: an empty plot's first one is revision 0.
    const sameOrigin = message.epoch === next.epoch && message.selection === next.selection;
    if (message.kind !== "snapshot" && (!sameOrigin || message.revision <= next.revision)) {
      next = { ...next, droppedBatches: next.droppedBatches + 1 };
      continue;
    }

    const payload = message.payload;
    const summaries = payload.summaries?.length ? payload.summaries : sameOrigin ? next.payload?.summaries : [];
    next = {
      payload: { ...payload, summaries },
      diagnostics: message.diagnostics ?? null,
      revision: message.revision,
      epoch: message.epoch,
      selection: message.selection,
      status: "live",
      error: null,
      droppedBatches: next.droppedBatches,
      summaryInFlight: !message.payload.summaries?.length,
      waitingSince: null,
      heardAt: null,
      behind: next.behind ?? null,
    };
  }
  return next;
}

/** The state of a plot captured in a report: its one frame, or why it draws none. Nothing more is awaited. */
export function frozenPlotState(envelope: PlotPayloadEnvelope | null): LivePlotState {
  if (!envelope) {
    const error = "This plot's data was not saved with the report.";
    return { ...emptyLivePlotState(), status: "error", error, failure: failureOf({ message: error }, "Plot Unavailable") };
  }
  return { ...applyPlotMessages(emptyLivePlotState(), [{ ...envelope, kind: "snapshot" }]), summaryInFlight: false };
}

/** Commit All Arrived Frames To One Document State Without Mutating The Visible State. */
export function applyDocumentPlotMessages(current: LivePlotStateMap, messages: readonly PlotPayloadStreamMessage[]): LivePlotStateMap {
  if (messages.length === 0) return current;
  const next = { ...current };
  for (const message of messages) {
    const previous = next[message.plot_id];
    if (previous) next[message.plot_id] = applyPlotMessages(previous, [message]);
  }
  return next;
}
