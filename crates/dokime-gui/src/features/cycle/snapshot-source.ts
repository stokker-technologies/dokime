/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/** Captured evidence passed directly to shared presentation by the standalone report. */

/* === Local Imports === */

import type { ResultStatus } from "@generated/host/model";
import type {
  ArtifactRecord,
  DocumentViewPayload,
  HubRecord,
  OperatorNote,
  PromptRequest,
  TestCyclePlan,
  TestExecution,
  TraceabilitySnapshot,
} from "@/lib/types";
import type { LivePlotStates } from "@/plots/live-frames";

/* === Types === */

/**
 * One cycle, frozen. Every member is already a GUI projection type: the
 * snapshot boundary is crossed once, where the source is built, never inside a
 * component.
 */
export type CycleSnapshotSource = {
  /** ISO timestamp the report was generated at, for the status bar. */
  generatedAt: string | null;
  plan: TestCyclePlan | null;
  executions: TestExecution[];
  /** The cycle's own verdict, or null before one is reached. */
  result: ResultStatus | null;
  records: HubRecord[];
  notes: OperatorNote[];
  prompts: PromptRequest[];
  artifacts: ArtifactRecord[];
  /** The artifacts one attempt produced, as the live execution artifact read returns them. */
  executionArtifacts: (executionId: string | null) => ArtifactRecord[];
  /** The selected execution's document, or the cycle's own for `null`. */
  document: (executionId: string | null) => DocumentViewPayload | null;
  /** Every plot the selected document declares, with its captured frame or why it has none. */
  plotStates: (executionId: string | null) => LivePlotStates;
  traceability: (executionId: string | null) => TraceabilitySnapshot | null;
  /** Notices about evidence interpretation in the combined report. */
  warnings?: string[];
};
