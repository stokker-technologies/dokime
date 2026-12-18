/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

import type { EvidenceScope } from "@generated/host/model";
import type { Wire } from "../rpc/canonical";
import type { JsonObject } from "../types";
import type { ArtifactLifecycle } from "./content";
import type { Severity } from "./records";

/* === Hub / runtime / artifact / traceability types ===
   Command status, notes, and the artifact/evidence/traceability cluster. */

export type Metadata = {
  uuid?: string | null;
  created_at?: string | null;
  id?: string | null;
  identifier: string;
  label: string;
  description?: string | null;
  tags?: string[];
};

export type OperatorNote = {
  note_id: string;
  /** The authenticated identity that filed the note. */
  author?: string | null;
  text: string;
  timestamp: string;
  elapsed_since_start_label?: string | null;
  related_record_id?: string | null;
  related_sample_id?: string | null;
  related_artifact_id?: string | null;
  scope?: Wire<EvidenceScope> | null;
};

export type TraceabilityItem = {
  label: string;
  value: unknown;
  unit?: string | null;
  level: Severity;
  details: JsonObject;
  scope?: Wire<EvidenceScope> | null;
};

export type TraceabilityGroup = {
  group_id: string;
  title: string;
  summary?: string | null;
  level: Severity;
  items: TraceabilityItem[];
  details: JsonObject;
  updated_at: string;
};

export type TraceabilitySnapshot = {
  groups: TraceabilityGroup[];
  warnings: string[];
  artifacts: string[];
  updated_at: string;
  scope?: Wire<EvidenceScope> | null;
};

export type ArtifactRecord = {
  artifact_id: string;
  label: string;
  path: string;
  href?: string | null;
  downloadHref?: string | null;
  media_type?: string | null;
  stream_state?: ArtifactLifecycle | null;
  description?: string | null;
  size_bytes?: number | null;
  group_id?: string | null;
  group_label?: string | null;
  supersedes_artifact_id?: string | null;
  created_at: string;
  scope?: Wire<EvidenceScope> | null;
};

export type DocumentStatistic =
  "last" | "first" | "mean" | "median" | "std" | "rms" | "min" | "max" | "max_abs" | "sum" | "count" | "p95" | "p99";

export type ExecutionFact = {
  test_cycle_id: string;
  template_id: string;
  case_id: string;
  queue_item_id: string;
  test_execution_id?: string | null;
  ordinal: number;
  values: JsonObject;
};

export type MetricPresentation = "value" | "progress" | "badge";

export type MetricState = "ok" | "warning" | "critical" | "muted";

export type CommandStatus = "queued" | "running" | "applied" | "failed" | "rejected";

export type CommandReceipt = {
  command_id: string;
  kind: "runtime.command" | "prompt.response" | "note.add";
  target_id: string;
  status: CommandStatus;
  accepted_at: string;
  updated_at: string;
  dedupe_key?: string | null;
  message?: string | null;
  result?: Record<string, unknown> | null;
};
