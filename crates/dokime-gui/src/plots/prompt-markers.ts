/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Prompt lifecycle markers for time-series plots: when an execution asked the
 * operator something, and when the operator answered, read from its prompts.
 */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
import type { PromptRequest } from "../lib/types";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/** The two generic lifecycle moments a plot marks, whatever the prompt's kind. */
export type PromptMarkerKind = "asked" | "answered";

/** One prompt lifecycle moment at its time, in epoch seconds. */
export type PromptMarker = {
  kind: PromptMarkerKind;
  x: number;
  title: string;
};

/* === Classes === */

/* === Public Functions === */

/** The moments of `prompts`, in time order: each marks when it was asked and, once it has a response, when it was answered. */
export function promptMarkers(prompts: readonly PromptRequest[]): PromptMarker[] {
  return prompts
    .flatMap(({ created_at, response, title }) => [
      { kind: "asked" as const, x: Date.parse(created_at) / 1000, title },
      ...(response ? [{ kind: "answered" as const, x: Date.parse(response.responded_at) / 1000, title }] : []),
    ])
    .sort((left, right) => left.x - right.x);
}

/** What a marker's hover reads: the moment, then the prompt's title. */
export function promptMarkerLabel(marker: PromptMarker): string {
  return `${marker.kind === "asked" ? "Prompt Asked" : "Prompt Answered"}: ${marker.title}`;
}

/* === Private Functions === */

/* === Entry Point === */
