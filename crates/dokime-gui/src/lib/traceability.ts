/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Local Imports === */

import type { EvidenceScope } from "@generated/host/model";
import type { Wire } from "@/lib/rpc/canonical";
import type { JsonObject, TraceabilityGroup, TraceabilityItem, TraceabilitySnapshot } from "@/lib/types";

/* === Types === */

type TraceabilityMetadata = {
  identifier: string;
  label: string;
  description?: string | null;
};

type TraceabilityEntryInput = {
  metadata: TraceabilityMetadata;
  source?: string | null;
  unit?: string | null;
  /** The heading the entry's author filed it under; entries without one share the untitled section. */
  section?: string | null;
  value: unknown;
};

type TraceabilitySnapshotInput<TScope> = {
  traceability_id: string;
  scope?: TScope | null;
  /**
   * What this group is, when something said so. A template states its
   * traceability as labelled sections, and a section arrives with its label
   * — so it is rendered as the author wrote it rather than guessed at.
   */
  metadata?: TraceabilityMetadata | null;
  entries: TraceabilityEntryInput[];
  created_at: string;
};

/** Names the execution a traceability export belongs to. */
export type TraceabilityExportName = {
  cycleLabel: string;
  executionOrdinal: number;
};

/* === Public Functions === */

/**
 * The traceability a card renders, as indented JSON.
 *
 * Groups and rows keep the card's order. Values stay raw rather than formatted.
 */
export function traceabilityJson(snapshot: TraceabilitySnapshot | null | undefined): string {
  const groups = (snapshot?.groups ?? []).map((group) => ({
    title: group.title,
    ...(group.summary ? { summary: group.summary } : {}),
    rows: group.items.map((item) => ({
      label: item.label,
      value: item.value,
      ...(item.unit ? { unit: item.unit } : {}),
      ...(typeof item.details.identifier === "string" ? { identifier: item.details.identifier } : {}),
      ...(typeof item.details.source === "string" ? { source: item.details.source } : {}),
    })),
  }));
  const warnings = snapshot?.warnings ?? [];

  return JSON.stringify({ groups, ...(warnings.length ? { warnings } : {}) }, null, 2);
}

/** `<cycle label>-<execution ordinal>-traceability.json`, safe as a filename. */
export function traceabilityJsonFilename(name: TraceabilityExportName | null | undefined): string {
  const cycle = name ? filenameStem(name.cycleLabel) : "";
  const stem = name && cycle ? `${cycle}-${name.executionOrdinal}` : "execution";
  return `${stem}-traceability.json`;
}

export function traceabilitySnapshotFromItems<TScope>(
  items: TraceabilitySnapshotInput<TScope>[],
  mapScope: (scope?: TScope | null) => Wire<EvidenceScope> | null,
): TraceabilitySnapshot {
  // Snapshots arrive oldest first: the latest revision of each execution's entry wins, wherever it was filed before,
  // and an entry cleared to an empty value drops out.
  const latest = new Map<string, { group: string; title: string; created_at: string; row: TraceabilityItem }>();
  for (const item of items) {
    const scope = mapScope(item.scope);
    for (const entry of item.entries) {
      // A template's stated snapshot is its own section: two templates may both call a section
      // "Device Under Test" and mean two different devices. Other entries are filed by their section.
      const title = item.metadata?.label || entry.section || UNTITLED;
      const stated = item.metadata ? `stated:${item.traceability_id}:${item.metadata.identifier}` : "";
      const key = `${scope?.executionId ?? ""}\n${stated}\n${entry.metadata.identifier}`;
      if (!hasTraceabilityValue(entry.value)) {
        latest.delete(key);
        continue;
      }
      // A replaced entry keeps its place, so a card does not reorder as values update.
      latest.set(key, {
        group: stated || `section:${title}`,
        title,
        created_at: item.created_at,
        row: {
          label: entry.metadata.label || entry.metadata.identifier,
          value: entry.value,
          unit: entry.unit || null,
          level: "info" as const,
          details: {
            identifier: entry.metadata.identifier,
            ...(entry.source ? { source: entry.source } : {}),
          },
          scope,
        },
      });
    }
  }
  const groups = new Map<string, TraceabilityGroup>();
  for (const { group: key, title, created_at, row } of latest.values()) {
    const group = groups.get(key) ?? {
      group_id: key,
      title,
      summary: "",
      level: "info" as const,
      items: [],
      details: {},
      updated_at: created_at,
    };
    // Executions of a cycle that agree on an entry show it once; where they differ, each value is shown.
    const same = (existing: TraceabilityItem) =>
      existing.details.identifier === row.details.identifier && JSON.stringify(existing.value) === JSON.stringify(row.value);
    if (!group.items.some(same)) group.items.push(row);
    if (group.updated_at.localeCompare(created_at) < 0) group.updated_at = created_at;
    groups.set(key, group);
  }

  return {
    groups: [...groups.values()],
    warnings: [],
    artifacts: [],
    updated_at: items.at(-1)?.created_at ?? new Date().toISOString(),
    scope: mapScope(items.at(-1)?.scope),
  };
}

/* === Private Functions === */

/** The section of entries their author filed under no heading. */
const UNTITLED = "Traceability";

function hasTraceabilityValue(value: unknown): boolean {
  if (value === null || value === undefined || value === "") {
    return false;
  }
  if (Array.isArray(value)) {
    return value.length > 0;
  }
  if (isJsonObject(value)) {
    return Object.values(value).some(hasTraceabilityValue);
  }
  return true;
}

function filenameStem(value: string): string {
  return value
    .trim()
    .replace(/[\\/:*?"<>|\p{Cc}]+/gu, "")
    .replace(/\s+/gu, "-")
    .replace(/^[.-]+|[.-]+$/gu, "");
}

function isJsonObject(value: unknown): value is JsonObject {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}
