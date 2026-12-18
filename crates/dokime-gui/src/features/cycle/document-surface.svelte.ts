/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * The One Evidence Surface A Live Execution And A Frozen Report Are Drawn From.
 */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
import type { EvidenceScope } from "@generated/host/model";
import type { Wire } from "@/lib/rpc/canonical";
import { isDocumentSurfaceCard } from "../../components/document/document-surface-policy";
import { localArtifactHref } from "../../lib/artifact-tree";
import { orderedDocumentSections } from "../../lib/document-layout";
import type { NotificationFailure } from "../../lib/notification-details";
import { scopeVisibleIn } from "../../lib/scope";
import { elapsedLabel } from "../../lib/time-format";
import type { TraceabilityExportName } from "../../lib/traceability";
import type {
  ArtifactRecord,
  DocumentViewCard,
  DocumentViewPayload,
  DocumentViewSection,
  HealthItem,
  HubLiveState,
  HubRecord,
  OperatorNote,
  TestExecution,
  TraceabilitySnapshot,
} from "@/lib/types";
import type { LivePlotStates } from "@/plots/live-frames";
import type { PlotWindow } from "./plot-window-state";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */
export type DocumentSurfaceOptions = {
  document: DocumentViewPayload | null | undefined;
  execution: TestExecution | null;
  live: boolean;
  snapshot: HubLiveState | null;
  scope: Wire<EvidenceScope>;
  /** The parameter scopes a plot resolves an expression against. */
  parameters: {
    case: Record<string, unknown> | null | undefined;
    execution: Record<string, unknown> | null | undefined;
  };
  /** Start of the run a note's elapsed label counts from. */
  noteElapsedStart: string | null | undefined;
  /** The Live Plot Window; A Frozen Report Has None. */
  plotWindow?: PlotWindow;
  traceabilityExportName?: TraceabilityExportName | null;
};

/** The evidence a source holds: host queries for a live execution, captured responses for a report. */
export type DocumentEvidence = {
  artifacts: ArtifactRecord[];
  notes: OperatorNote[];
  health: HealthItem[];
  records: HubRecord[];
  /** How many records the source counts, where it holds only the newest of them. */
  recordTotal?: number;
  recordsFailure?: NotificationFailure | null;
  traceability: TraceabilitySnapshot | null;
  /** The captured plots; a live document subscribes to its own. */
  plotStates?: LivePlotStates;
};

export type DocumentSurface = ReturnType<typeof createDocumentSurface>;

/* === Classes === */

/* === Public Functions === */
/**
 * `options` And `evidence` Read Through Getters And Every Field Of The Result Is
 * Its Own Derivation, So A Record, Note Or Document Change Reaches Only Its Readers.
 */
export function createDocumentSurface(options: DocumentSurfaceOptions, evidence: DocumentEvidence) {
  // A New Object With the Same Scope Keeps Its Readers.
  const scopeKey = $derived(JSON.stringify(options.scope));
  const scope = $derived(JSON.parse(scopeKey) as Wire<EvidenceScope>);
  const sections = $derived(orderedDocumentSections(options.document));
  const linked = $derived(surfaceArtifacts(uniqueArtifacts(evidence.artifacts), options.live));
  const notes = $derived(scopedNotes(evidence.notes, scope, options.noteElapsedStart));
  const health = $derived(evidence.health.filter((item) => scopeVisibleIn(item.scope, scope)));
  const records = $derived(evidence.records.filter((record) => scopeVisibleIn(record.scope, scope)));
  const stepRecords = $derived(executionRecords(options.execution, "step"));
  const criterionRecords = $derived(executionRecords(options.execution, "criterion"));
  const streams = $derived(options.snapshot ? Object.values(options.snapshot.telemetry) : []);
  // Each Scope's Parameters Keep Their Identity While Other Execution Fields Change.
  const caseParameters = $derived(options.parameters.case);
  const executionParameters = $derived(options.parameters.execution);
  const parameterContext = $derived(mergeParameterContexts(caseParameters, executionParameters));
  return {
    options,
    get scope() {
      return scope;
    },
    get sections() {
      return sections;
    },
    get artifacts() {
      return linked.artifacts;
    },
    get mediaArtifacts() {
      return linked.mediaArtifacts;
    },
    get notes() {
      return notes;
    },
    get health() {
      return health;
    },
    get records() {
      return records;
    },
    get recordTotal() {
      return evidence.recordTotal ?? records.length;
    },
    get recordsFailure() {
      return evidence.recordsFailure ?? null;
    },
    get stepRecords() {
      return stepRecords;
    },
    get criterionRecords() {
      return criterionRecords;
    },
    get streams() {
      return streams;
    },
    get traceability() {
      return evidence.traceability;
    },
    get parameterContext() {
      return parameterContext;
    },
    get plotStates() {
      return evidence.plotStates;
    },
  };
}

/** The Main Cards A Surface Renders, In Section Order. */
export function surfaceCards(sections: DocumentViewSection[]): DocumentViewCard[] {
  return sections.flatMap((section) => section.cards).filter(isDocumentSurfaceCard);
}

/* === Private Functions === */

function executionRecords(execution: TestExecution | null, type: "step" | "criterion") {
  return (execution?.steps ?? []).filter((item) => item.record_type === type);
}

/** Notes Visible In Scope, Labelled With Their Elapsed Time Since The Run Started. */
function scopedNotes(notes: OperatorNote[], scope: Wire<EvidenceScope>, start: string | null | undefined): OperatorNote[] {
  const visible = notes.filter((note) => scopeVisibleIn(note.scope, scope));
  if (!start) {
    return visible;
  }
  return visible.map((note) => {
    const noteTime = Date.parse(note.timestamp);
    return { ...note, elapsed_since_start_label: Number.isFinite(noteTime) ? elapsedLabel(start, noteTime) : null };
  });
}

/** Linked Artifacts And The Media A Surface Can Open. */
function surfaceArtifacts(records: ArtifactRecord[], nativeAvailable: boolean) {
  const artifacts = records.map((artifact) => {
    const localHref = localArtifactHref(artifact.path);
    return {
      ...artifact,
      href: artifact.href ?? localHref,
      downloadHref: artifact.downloadHref ?? localHref,
    };
  });
  const mediaArtifacts = records.flatMap((artifact) => {
    const href = artifact.href ?? artifact.downloadHref ?? localArtifactHref(artifact.path);
    if (!href && !nativeAvailable) {
      return [];
    }
    return [
      {
        ...artifact,
        href: href ?? null,
        downloadHref: artifact.downloadHref ?? href ?? null,
      },
    ];
  });
  return { artifacts, mediaArtifacts };
}

function mergeParameterContexts(...contexts: Array<Record<string, unknown> | null | undefined>): Record<string, unknown> | null {
  const merged: Record<string, unknown> = Object.assign({}, ...contexts);
  return Object.keys(merged).length ? merged : null;
}

function uniqueArtifacts(artifacts: ArtifactRecord[]): ArtifactRecord[] {
  const seen = new Set<string>();
  return artifacts.filter((artifact) => !seen.has(artifact.artifact_id) && seen.add(artifact.artifact_id));
}

/* === Entry Point === */
