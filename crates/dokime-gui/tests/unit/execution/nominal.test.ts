// @vitest-environment happy-dom
/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { fireEvent, render } from "@testing-library/svelte";
import { tick } from "svelte";
import { onTestFinished, test, vi } from "vitest";

// Local Imports
import Metric from "@/components/Metric.svelte";
import OperatorNotes from "@/components/document/OperatorNotes.svelte";
import ArtifactTreeView from "@/components/ArtifactTreeView.svelte";
import { embeddedArtifactSource } from "@/components/artifact-source";
import ArtifactTree from "@/components/ArtifactTree.svelte";
import MediaGalleryView from "@/components/MediaGalleryView.svelte";
import { artifactContentKey, mediaBlobType } from "@/components/media-gallery-model";
import PromptPanel from "@/components/PromptPanel.svelte";
import { formatPreview } from "@/components/start-cycle-form-model";
import ExecutionParameters from "@/features/cycle/ExecutionParameters.svelte";
import {
  executionDocumentSections,
  executionPagePrompts,
  executionParameterColumns,
  executionParameterRows,
  executionSectionOf,
} from "@/features/cycle/execution-sections-model";
import {
  CLOSED_NOTE_DRAFT,
  noteSubmission,
  notesNewestFirst,
  openNewNote,
  openNoteEdit,
  selectNoteTab,
  updateNoteMarkdown,
} from "@/features/cycle/operator-notes-model";
import {
  answerablePrompts,
  answeredPromptRequests,
  answeredPrompts,
  highestPromptLevel,
  orderPendingPrompts,
  pendingPromptCountLabel,
  queuePrompts,
  type RankedPrompt,
  type ScopedPrompt,
} from "@/features/cycle/prompt-banner-model";
import { NativeIntegerValue, NativeNumberValue } from "@/lib/api/native-values";
import { formatValue } from "@/lib/dashboard";
import { documentSummaryTile, documentTableRows } from "@/lib/document-presentation";
import { formatRecordValue } from "@/lib/record-display";
import { durationText } from "@/features/cycle/elapsed";
import { buildArtifactTree, type ArtifactTreeInput } from "@/lib/artifact-tree";
import { shouldFollowArtifact } from "@/lib/artifact-text";
import { advanceFollowCursor, connectingFollowCursor, followTailOffset } from "@/lib/artifact-paging";
import { defaultPlotNumber, durationParts, formatDecimal, formatDuration, formatNumber, formatUnitLabel } from "@/lib/format";
import { promptDecision } from "@/lib/prompts";
import type { ArtifactIdentity, DocumentViewCard, ParameterDefinition, PromptField, PromptRequest } from "@/lib/types";

/* === Re-Exports === */

/* === Constants === */

const IDENTITY: ArtifactIdentity = {
  store: "store",
  epoch: "epoch",
  fileId: "file",
  executionId: "execution",
  filename: "obc.steady_state.single_phase/stream.000000.log",
};

/* === Types === */

type CardKind = DocumentViewCard["kind"];

type PromptLevel = RankedPrompt["level"];

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

function cards(...kinds: string[]): Pick<DocumentViewCard, "kind">[] {
  return kinds.map((kind) => ({ kind: kind as CardKind }));
}

function note(id: string, timestamp: string, text = `note ${id}`) {
  return { note_id: id, text, timestamp };
}

function prompt(id: string, level: string, createdAt: string): RankedPrompt {
  return { correlation_id: id, created_at: createdAt, level: level as PromptLevel };
}

function bytes(length: number) {
  return Uint8Array.from({ length }, (_, index) => index % 251);
}

/* === Entry Point === */

test("Page Sections", () => {
  // Built-In Card Kinds Own Their Sections and Every Other Kind Is Report
  assert.equal(executionSectionOf("steps"), "steps-criteria");
  assert.equal(executionSectionOf("criteria"), "steps-criteria");
  assert.equal(executionSectionOf("notes"), "notes");
  assert.equal(executionSectionOf("traceability"), "traceability");
  for (const kind of ["plots", "overview", "table", "health"]) {
    assert.equal(executionSectionOf(kind as CardKind), "report", kind);
  }

  // The Sections Follow Page Order Whatever Order the Document Authored
  const sections = executionDocumentSections(cards("traceability", "plots", "records", "criteria", "media", "notes", "artifacts", "steps"));
  assert.deepEqual(sections, ["steps-criteria", "notes", "media", "artifacts", "report", "records", "traceability"]);

  // A Section the Document Leaves Out Stays Out
  assert.deepEqual(executionDocumentSections(cards("steps", "records")), ["steps-criteria", "records"]);

  // A Prompt Has One Home: The Execution That Asked It, Or The Cycle When No Execution Owns It
  const prompts = [
    { correlation_id: "own", scope: { executionId: "e1" } },
    { correlation_id: "other", scope: { executionId: "e2" } },
    { correlation_id: "cycle", scope: { executionId: null } },
    { correlation_id: "unscoped" },
  ] as unknown as PromptRequest[];
  assert.deepEqual(
    executionPagePrompts(prompts, "e1").map((item) => item.correlation_id),
    ["own"],
  );
  assert.deepEqual(
    executionPagePrompts(prompts, null).map((item) => item.correlation_id),
    ["cycle", "unscoped"],
  );
});

test("Parameter Rows", () => {
  // Parameters Read in Declaration Order with Their Declared Label and Unit
  const definitions = [
    { name: "voltage", label: "Supply Voltage", unit: "V" },
    { name: "current", label: null, unit: " " },
    { name: "absent", label: "Absent", unit: "s" },
  ] as Pick<ParameterDefinition, "name" | "label" | "unit">[];
  const rows = executionParameterRows({ extra: true, current: 16, voltage: 230 }, definitions);
  assert.deepEqual(rows, [
    { key: "voltage", label: "Supply Voltage", value: 230, text: "230", unit: "V" },
    { key: "current", label: "current", value: 16, text: "16", unit: null },
    { key: "extra", label: "extra", value: true, text: "True", unit: null },
  ]);

  // A Case Without Parameters Has No Rows
  assert.deepEqual(executionParameterRows(null, []), []);

  // Durations Read with the Precision Their Value Needs, in the Unit Column
  const durations = executionParameterRows({ dwell_s: 90, outage_s: [0.05, 0.1, 0.2], sample_interval_s: 0.001, soak: 600 }, [
    { name: "soak", label: "Soak Time", unit: "s" },
  ]);
  assert.deepEqual(
    durations.map((row) => [row.label, row.text, row.unit]),
    [
      ["Soak Time", "10", "min"],
      ["dwell_s", "1 min 30", "s"],
      ["outage_s", "50, 100, 200", "ms"],
      ["sample_interval_s", "1", "ms"],
    ],
  );

  // A Native Number Is a Duration Too, Not the Raw Seconds Figure
  const native = (decimal: string) => ({ __dokime_native_number__: true, decimal });
  assert.deepEqual(
    executionParameterRows({ interval: native("0.001"), observe: native("120") }, [
      { name: "interval", label: "Simulation Sample Interval", unit: "s" },
      { name: "observe", label: "Observation Duration", unit: "s" },
    ]).map((row) => [row.text, row.unit]),
    [
      ["1", "ms"],
      ["2", "min"],
    ],
  );

  // Both Halves Share the Figure and Unit Widths of the Longest Entry
  assert.deepEqual(executionParameterColumns(durations), { value: 12, unit: 3 });
  assert.deepEqual(executionParameterColumns([]), { value: 1, unit: 0 });

  // The Grid Prints Label, Right-Aligned Figure and Dimmed Unit on One Column Template
  const { container } = render(ExecutionParameters, { rows: durations });
  const grid = container.querySelector("dl");
  assert.equal(grid?.style.getPropertyValue("--parameter-value"), "12ch");
  assert.equal(grid?.style.getPropertyValue("--parameter-unit"), "3ch");
  const soak = grid?.querySelector('[data-parameter="soak"]');
  assert.equal(soak?.querySelector('dt[title="soak"]')?.textContent?.trim(), "Soak Time");
  assert.equal(soak?.querySelector("dd.text-right")?.textContent?.trim(), "10");
  assert.equal(soak?.querySelector("dd.text-muted-foreground")?.textContent?.trim(), "min");
  assert.equal(grid?.querySelector(".truncate"), null, "a label wraps");
});

test("Numbers Use Ungrouped Decimal Points and Preserve Declared Precision", () => {
  for (const [value, expected] of [
    [1234567, "1234567"],
    [1234.5, "1234.5"],
    [-1234.5678, "-1234.568"],
    [0, "0"],
    [-0, "-0"],
    [0.00049, "0"],
  ] as const) {
    assert.equal(formatDecimal(value), expected);
  }
  assert.equal(formatDecimal(1234.56789, 4), "1234.5679");
  assert.equal(formatDecimal(1234.5, 0), "1235");
  assert.equal(formatDecimal(1152921504606848000), "1152921504606848000");
  assert.equal(formatPreview([1234567, 1234.56789], "float"), "1234567, 1234.5679");
  assert.equal(formatPreview([1234.56789], "int"), "1234");
  assert.equal(formatPreview([-0, 1e21], "float"), "0, 1e+21");
  assert.equal(defaultPlotNumber(1234.56789), "1234.5679");
  assert.equal(defaultPlotNumber(1234.56789, 0.01), "1234.57");
  assert.equal(defaultPlotNumber(0.0001234), "1.2e-4");
  assert.equal(defaultPlotNumber(1234567), "1.2e+6");
  assert.equal(formatNumber(1234.5678, { kind: { kind: { case: "normal", value: { maxFractionDigits: 2 } } } }), "1234.57");
  assert.equal(formatNumber(1234.5, { kind: { kind: { case: "fixed", value: { decimals: 2 } } } }), "1234.50");
  assert.equal(formatNumber(1234.5, { kind: { kind: { case: "scientific", value: { significantDigits: 3 } } } }), "1.23e+3");
  assert.equal(formatNumber(1234.5, { kind: { kind: { case: "engineering", value: { significantDigits: 4 } } } }), "1.234e+3");
  assert.equal(formatNumber(1234.5, { kind: { kind: { case: "siPrefix", value: { significantDigits: 4 } } } }), "1.234k");
  assert.equal(formatUnitLabel(formatDecimal(1234.5), "V"), "1234.5 [V]");
});

test("Numbers Keep the Same Display Under Different Machine Locales", () => {
  const localeString = Number.prototype.toLocaleString;
  for (const locale of ["de-DE", "ar-EG"]) {
    const display = vi.spyOn(Number.prototype, "toLocaleString").mockImplementation(function (this: number, locales, options) {
      return localeString.call(this, locales ?? locale, options);
    });
    try {
      assert.notEqual((1234.5).toLocaleString(), "1234.5");
      assert.equal(formatDecimal(1234567), "1234567");
      assert.equal(formatDecimal(1234.5), "1234.5");
      assert.equal(defaultPlotNumber(1234.56789), "1234.5679");
      assert.equal(formatNumber(1234.5678, { kind: { kind: { case: "normal", value: { maxFractionDigits: 2 } } } }), "1234.57");
    } finally {
      display.mockRestore();
    }
  }
});

test("Duration Formatting", () => {
  // One Helper Prints Every Duration with the Precision Its Value Needs
  const cases: Array<[number, string]> = [
    [0, "0 s"],
    [0.000_25, "250 µs"],
    [0.001, "1 ms"],
    [0.05, "50 ms"],
    [0.2, "200 ms"],
    [0.9996, "1 s"],
    [2.5, "2.5 s"],
    [12.34, "12.3 s"],
    [59.7, "1 min"],
    [80, "1 min 20 s"],
    [3_600, "1 h"],
    [3_900, "1 h 5 min"],
    [-0.5, "-500 ms"],
  ];
  for (const [seconds, label] of cases) {
    assert.equal(formatDuration(seconds), label, `${seconds} s`);
  }
  assert.equal(formatDuration(null), null);
  assert.equal(formatDuration(Number.NaN), null);
  assert.deepEqual(durationParts(80), { figure: "1 min 20", unit: "s" });
});

test("Step Durations", () => {
  // A Pending Step Has No Duration, a Running One Ticks Live, an Ended One Is Measured
  assert.equal(durationText({ duration_s: 0, status: "pending" }, true, null), "");
  assert.equal(durationText({ duration_s: 0.1, status: "running" }, true, 12.7), "12 s");
  assert.equal(durationText({ duration_s: 2.5, status: "passed" }, true, null), "2.5 s");

  // A File Never Ticks: Running And Pending Stay Empty, Measured Ones Print
  assert.equal(durationText({ duration_s: 0.1, status: "running" }, false, 12.7), "");
  assert.equal(durationText({ duration_s: 80, status: "failed" }, false, null), "1 min 20 s");
});

test("Operator Notes", () => {
  // Adding a Note Opens an Empty Draft on the Code Tab
  const draft = openNewNote();
  assert.ok(draft.mode === "adding");
  assert.equal(draft.tab, "code");
  assert.equal(draft.markdown, "");
  assert.equal(noteSubmission(draft), null, "a blank draft files nothing");

  // The Tabs Switch Between Code and Preview and Keep the Markdown Source
  const written = updateNoteMarkdown(openNewNote(), "Fan **audible** at start.");
  const preview = selectNoteTab(written, "preview");
  assert.ok(preview.mode === "adding");
  assert.equal(preview.tab, "preview");
  assert.equal(preview.markdown, "Fan **audible** at start.");
  const code = selectNoteTab(preview, "code");
  assert.ok(code.mode === "adding");
  assert.equal(code.tab, "code");
  assert.equal(selectNoteTab(CLOSED_NOTE_DRAFT, "preview"), CLOSED_NOTE_DRAFT);

  // Adding Files the Trimmed Markdown as a New Note
  const list = updateNoteMarkdown(openNewNote(), "  - checked fuses\n- reseated probe  \n");
  assert.deepEqual(noteSubmission(list), {
    kind: "create",
    markdown: "- checked fuses\n- reseated probe",
  });
  assert.deepEqual(noteSubmission(selectNoteTab(list, "preview")), noteSubmission(list));

  // Editing Files Only a Changed Message Against the Same Note
  const editing = openNoteEdit(note("n1", "2026-10-14T08:00:00Z", "first look"));
  assert.ok(editing.mode === "editing");
  assert.equal(editing.markdown, "first look");
  assert.equal(noteSubmission(editing), null, "an unchanged edit files nothing");
  assert.equal(noteSubmission(updateNoteMarkdown(editing, "first look  ")), null);
  assert.deepEqual(noteSubmission(updateNoteMarkdown(editing, "second look")), {
    kind: "edit",
    noteId: "n1",
    markdown: "second look",
  });

  // Filed Notes List Newest First
  const ordered = notesNewestFirst([
    note("old", "2026-10-14T08:00:00Z"),
    note("broken", "not a time"),
    note("new", "2026-10-14T09:00:00Z"),
    note("middle", "2026-10-14T08:30:00Z"),
  ]);
  assert.deepEqual(
    ordered.map((item) => item.note_id),
    ["new", "middle", "old", "broken"],
  );
});

test("File Follow", () => {
  // A Follow Accepts Metadata, Contiguous Chunks and a Matching Terminal
  let cursor = connectingFollowCursor();
  cursor = advanceFollowCursor(cursor, {
    kind: "metadata",
    identity: IDENTITY,
    phase: "producing",
    availableLength: 0,
    offset: 0,
  });
  assert.equal(cursor.phase, "producing");
  cursor = advanceFollowCursor(cursor, { kind: "chunk", offset: 0, data: bytes(200) });
  cursor = advanceFollowCursor(cursor, { kind: "chunk", offset: 200, data: bytes(114) });
  assert.equal(cursor.offset, 314);
  cursor = advanceFollowCursor(cursor, { kind: "terminal", length: 314, sha256: "0".repeat(64) });
  assert.equal(cursor.phase, "finished");

  // A Follow Refuses Gaps, Early Data, Short Terminals and a Replaced Identity
  const started = advanceFollowCursor(connectingFollowCursor(), {
    kind: "metadata",
    identity: IDENTITY,
    phase: "producing",
    availableLength: 10,
    offset: 0,
  });
  assert.throws(() => advanceFollowCursor(connectingFollowCursor(), { kind: "chunk", offset: 0, data: bytes(1) }));
  assert.throws(() => advanceFollowCursor(started, { kind: "chunk", offset: 5, data: bytes(1) }));
  assert.throws(() => advanceFollowCursor(started, { kind: "chunk", offset: 0, data: bytes(0) }));
  assert.throws(() => advanceFollowCursor(started, { kind: "terminal", length: 3, sha256: "0".repeat(64) }));
  assert.throws(() =>
    advanceFollowCursor(connectingFollowCursor(IDENTITY, 10), {
      kind: "metadata",
      identity: { ...IDENTITY, fileId: "other" },
      phase: "producing",
      availableLength: 10,
      offset: 10,
    }),
  );

  // A Large Follow Starts at the Tail and a Small One at Zero
  assert.equal(followTailOffset(314, 64 * 1024), 0);
  assert.equal(followTailOffset(200_000, 64 * 1024), 200_000 - 64 * 1024);
});

test("Prompt Ordering", () => {
  // The Banner Puts the Most Urgent Level First and the Oldest First Within It
  const ordered = orderPendingPrompts([
    prompt("info-old", "info", "2026-10-13T08:00:00Z"),
    prompt("warning-new", "warning", "2026-10-13T08:05:00Z"),
    prompt("error", "error", "2026-10-13T08:10:00Z"),
    prompt("warning-old", "warning", "2026-10-13T08:01:00Z"),
    prompt("debug", "debug", "2026-10-13T07:00:00Z"),
  ]);
  assert.deepEqual(
    ordered.map((item) => item.correlation_id),
    ["error", "warning-old", "warning-new", "info-old", "debug"],
  );

  // Prompts Asked in the Same Instant Keep a Stable Order
  const at = "2026-10-13T08:00:00Z";
  const instant = orderPendingPrompts([prompt("b", "info", at), prompt("a", "info", at)]);
  assert.deepEqual(
    instant.map((item) => item.correlation_id),
    ["a", "b"],
  );

  // An Unreadable Timestamp Sorts Last Within Its Level
  const unreadable = orderPendingPrompts([prompt("broken", "warning", "not a time"), prompt("dated", "warning", "2026-10-13T08:00:00Z")]);
  assert.deepEqual(
    unreadable.map((item) => item.correlation_id),
    ["dated", "broken"],
  );

  // Ordering Leaves the Pending List It Was Given Untouched
  const pending = [prompt("info", "info", "2026-10-13T08:00:00Z"), prompt("error", "error", "2026-10-13T08:00:00Z")];
  orderPendingPrompts(pending);
  assert.deepEqual(
    pending.map((item) => item.correlation_id),
    ["info", "error"],
  );
});

test("Prompt Queue", () => {
  // The Queue Answers in the Order the Run Asked, Whatever the Level
  const queued = queuePrompts([
    prompt("error-new", "error", "2026-10-13T08:10:00Z"),
    prompt("info-old", "info", "2026-10-13T08:00:00Z"),
    prompt("b-same", "warning", "2026-10-13T08:05:00Z"),
    prompt("a-same", "warning", "2026-10-13T08:05:00Z"),
  ]);
  assert.deepEqual(
    queued.map((item) => item.correlation_id),
    ["info-old", "a-same", "b-same", "error-new"],
  );

  // Answered Prompts Read Back From Their Records: Question, Answer, Time
  const records = [
    {
      details: { fields: [{ label: "Measured Voltage", name: "voltage" }], prompt_id: "p1", title: "Read the Meter" },
      record_type: "prompt.request.form",
      timestamp: "2026-10-13T08:00:00Z",
    },
    {
      details: { action: "submit", prompt_id: "p1", values: { voltage: 230 } },
      record_type: "prompt.response.submitted",
      timestamp: "2026-10-13T08:01:00Z",
    },
    {
      details: { prompt_id: "p2", title: "Confirm Wiring" },
      record_type: "prompt.request.confirmation",
      timestamp: "2026-10-13T08:02:00Z",
    },
    {
      details: { action: "confirm", prompt_id: "p2", values: {} },
      record_type: "prompt.response.submitted",
      timestamp: "2026-10-13T08:03:00Z",
    },
    { details: { prompt_id: "p3", title: "Too Late" }, record_type: "prompt.request.form", timestamp: "2026-10-13T08:04:00Z" },
    { details: { prompt_id: "p3" }, record_type: "prompt.response.expired", timestamp: "2026-10-13T08:05:00Z" },
    { details: { prompt_id: "p4", title: "Still Open" }, record_type: "prompt.request.form", timestamp: "2026-10-13T08:06:00Z" },
  ];
  assert.deepEqual(answeredPrompts(records), [
    { answer: "Measured Voltage: 230", at: "2026-10-13T08:01:00Z", promptId: "p1", question: "Read the Meter" },
    { answer: "Confirm", at: "2026-10-13T08:03:00Z", promptId: "p2", question: "Confirm Wiring" },
    { answer: "Expired", at: "2026-10-13T08:05:00Z", promptId: "p3", question: "Too Late" },
  ]);

  // A Live Queue Reads the Same Rows From the Host's Prompt List
  const listed = (id: string, title: string, response: Partial<NonNullable<PromptRequest["response"]>> | null) =>
    ({
      correlation_id: id,
      fields: [{ label: "Measured Voltage", name: "voltage" }],
      response: response && { action: "submit", values: {}, ...response },
      title,
    }) as unknown as PromptRequest;
  assert.deepEqual(
    answeredPromptRequests([
      listed("p2", "Confirm Wiring", { action: "confirm", responded_at: "2026-10-13T08:03:00Z" }),
      listed("p4", "Still Open", null),
      listed("p1", "Read the Meter", { responded_at: "2026-10-13T08:01:00Z", values: { voltage: 230 } }),
    ]),
    answeredPrompts(records).slice(0, 2),
  );

  // An Answer That Took a Declared Action Shows the Action's Label, Not Its Identifier
  const continued = {
    ...listed("p5", "Set Up the Bench", { action: "0", responded_at: "2026-10-13T08:07:00Z" }),
    actions: [{ id: "0", label: "Continue" }],
  };
  assert.equal(answeredPromptRequests([continued as unknown as PromptRequest])[0].answer, "Continue");
});

test("Prompt Decisions", () => {
  const field = (name: string, kind: PromptField["kind"], patch: Partial<PromptField> = {}) =>
    ({ kind, label: name, name, ...patch }) as PromptField;
  const action = (id: string, emphasis = "primary") => ({ emphasis, id, label: id }) as PromptRequest["actions"][number];
  const ask = (fields: PromptField[], actions = [action("cancel", "secondary"), action("submit")]) =>
    ({
      actions,
      correlation_id: "p",
      created_at: "2026-10-13T08:00:00Z",
      fields,
      kind: "form",
      level: "info",
      title: "Inspect the Charger",
    }) as unknown as PromptRequest;

  // Exactly One Boolean and One Answering Action Make the Prompt a Decision
  const inspection = ask([field("passed", "boolean", { label: "Charger Inspection Passed" }), field("note", "text", { required: true })]);
  assert.deepEqual(promptDecision(inspection), { action: "submit", field: inspection.fields[0] });
  assert.equal(promptDecision(ask([field("a", "boolean"), field("b", "boolean")])), null);
  assert.equal(promptDecision(ask([field("note", "text")])), null);
  assert.equal(promptDecision(ask([field("a", "boolean")], [action("retry"), action("submit")])), null);

  // A Decision Answers with No and Yes, Not a Checkbox, Cancel at the Far Left
  const panel = render(PromptPanel, { onAction: () => undefined, onValueChange: () => undefined, prompt: inspection, values: {} });
  assert.equal(panel.queryByRole("checkbox"), null);
  assert.deepEqual(
    panel.getAllByRole("button").map((button) => button.textContent?.trim()),
    ["cancel", "No", "Yes"],
  );

  // An Untouched Field States No Error Before a Submit Attempt
  assert.equal(panel.queryByRole("status"), null);
  panel.unmount();

  // Several Booleans Keep Their Controls and Submit
  const several = render(PromptPanel, {
    onAction: () => undefined,
    onValueChange: () => undefined,
    prompt: ask([field("a", "boolean"), field("b", "boolean")]),
    values: {},
  });
  assert.equal(several.getAllByRole("checkbox").length, 2);
  assert.ok(several.getByRole("button", { name: "submit" }));
  several.unmount();

  // The Answered Row States a Decision as Yes or No
  assert.equal(
    answeredPrompts([
      {
        details: { fields: [{ label: "Charger Inspection Passed", name: "passed" }], prompt_id: "d", title: "Inspect" },
        record_type: "prompt.request.form",
        timestamp: "2026-10-13T08:00:00Z",
      },
      {
        details: { action: "submit", prompt_id: "d", values: { passed: false } },
        record_type: "prompt.response.submitted",
        timestamp: "2026-10-13T08:01:00Z",
      },
    ])[0].answer,
    "Charger Inspection Passed: No",
  );
});

test("Prompt Answering", () => {
  // A Count Is Coloured by Its Most Urgent Prompt and Reads as a Phrase
  assert.equal(highestPromptLevel([]), null);
  assert.equal(
    highestPromptLevel([prompt("info", "info", "2026-10-13T08:00:00Z"), prompt("warning", "warning", "2026-10-13T08:00:00Z")]),
    "warning",
  );
  assert.equal(pendingPromptCountLabel(1), "1 prompt waiting");
  assert.equal(pendingPromptCountLabel(3), "3 prompts waiting");

  // A Prompt Is Answerable Only While Its Owner Runs
  type Owned = ScopedPrompt & { correlation_id: string };
  const scoped = (id: string, executionId: string): Owned => ({
    correlation_id: id,
    scope: { executionId: executionId },
  });
  const pending: Owned[] = [scoped("running", "one"), scoped("interrupted", "two"), { correlation_id: "cycle" }];
  const owners = (cycleUnavailable: boolean) => ({
    cycleUnavailable,
    executionActive: (executionId: string) => executionId === "one",
  });
  assert.deepEqual(
    answerablePrompts(pending, owners(false)).map((item) => item.correlation_id),
    ["running", "cycle"],
  );
  assert.deepEqual(
    answerablePrompts(pending, owners(true)).map((item) => item.correlation_id),
    ["running"],
  );
});

test("Live Artifact Tree", async () => {
  const file: ArtifactTreeInput = {
    artifact_id: "f1399950-a652-422c-8e3b-59405391b2e4",
    label: "device.log",
    path: "artifacts/logs/sub/device.log",
    stream_state: "streaming",
    size_bytes: 3,
  };
  const rendered = render(ArtifactTreeView, {
    artifacts: [{ ...file, path: "device.log" }],
    emptyMessage: "Empty",
  });
  assert.match(rendered.container.innerHTML, />Live · 3 B</);
  const tree = buildArtifactTree([file]);
  const nested = tree.folders[0].folders[0].folders[0];
  assert.equal(nested.path, "artifacts/logs/sub");
  assert.equal(nested.files[0].fileName, "device.log");
  assert.equal(nested.files[0].size_bytes, 3);
  assert.equal(shouldFollowArtifact(nested.files[0]), true);
  const finished = buildArtifactTree([{ ...file, size_bytes: 9, stream_state: "finalized" }]).folders[0].folders[0].folders[0].files[0];
  assert.equal(finished.artifact_id, file.artifact_id);
  assert.equal(finished.size_bytes, 9);
  assert.equal(shouldFollowArtifact(finished), false);
  await rendered.rerender({ artifacts: [{ ...finished, path: "device.log" }], emptyMessage: "Empty" });
  assert.match(rendered.container.innerHTML, />Finished · 9 B</);
  const collision = buildArtifactTree([file, { ...file, artifact_id: "other", path: "artifacts/logs/sub/device.2.log" }]);
  assert.deepEqual(
    collision.folders[0].folders[0].folders[0].files.map((entry) => entry.fileName),
    ["device.2.log", "device.log"],
  );
});

test("Media Cards and Tree Share Live Uploads", () => {
  const name = `${"capture-".repeat(30)}.png`;
  const image = {
    artifact_id: "image",
    label: name,
    path: `media/${name}`,
    media_type: "image/png",
    scope: { executionId: "running" },
    href: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
  };
  const audio = { ...image, artifact_id: "audio", path: "media/recording.wav", media_type: "audio/wav", href: "blob:audio" };
  const video = { ...image, artifact_id: "video", path: "media/clip.webm", media_type: "video/webm", href: "blob:video" };
  const { container, unmount } = render(MediaGalleryView, { artifacts: [image, audio, video], emptyMessage: "" });
  onTestFinished(unmount);
  const markup = container.innerHTML;
  assert.match(markup, /<img[^>]+src="data:image\/png;base64,/);
  assert.match(markup, /<audio[^>]+controls=""[^>]+src="blob:audio"/);
  assert.match(markup, /<video[^>]+controls=""[^>]+src="blob:video"/);
  assert.match(markup, /<h3 class="truncate[^"]*" title="/);
  // Names Belong Only In The Footer, Never In The Preview's Action Row.
  assert.equal(markup.includes("line-clamp-2"), false);
  assert.equal(mediaBlobType({ ...audio, media_type: "audio/wav; codecs=1" }), "audio/wav");
  assert.equal(mediaBlobType({ ...image, media_type: "application/octet-stream" }), "image/png");
  const saving = { ...image, stream_state: "streaming" as const };
  const saved = { ...image, stream_state: "finalized" as const };
  assert.equal(mediaBlobType(saving), null);
  assert.equal(mediaBlobType(saved), "image/png");
  assert.notEqual(artifactContentKey(saving), artifactContentKey(saved));
  const tree = buildArtifactTree([image, audio, video]);
  assert.equal(tree.folders[0].path, "media");
  assert.equal(tree.folders[0].files.find((file) => file.artifact_id === "image")?.fileName, name);
});

test("Media Gallery Shows the Newest Capture First", () => {
  const capture = (name: string, created_at: string) => ({
    artifact_id: name,
    label: name,
    path: `media/${name}`,
    created_at,
    href: "blob:x",
  });
  const artifacts = [capture("first.png", "2026-12-18T05:00:00Z"), capture("latest.png", "2026-12-18T06:00:00Z")];
  const { container, unmount } = render(MediaGalleryView, { artifacts, emptyMessage: "" });
  onTestFinished(unmount);
  assert.deepEqual(
    [...container.querySelectorAll("h3")].map((title) => title.textContent),
    ["latest.png", "first.png"],
  );
});

test("Artifact Tree Lists Media and Previews It on Click", async () => {
  const onPreview = vi.fn();
  const actions = { open: vi.fn(), download: vi.fn() };
  const media = ["capture.png", "recording.wav", "clip.webm"].map((name) => ({ artifact_id: name, label: name, path: `media/${name}` }));
  const { getByText, getByRole, unmount } = render(ArtifactTreeView, { artifacts: media, emptyMessage: "", actions, onPreview });
  onTestFinished(unmount);
  await fireEvent.click(getByRole("button", { name: /media/ }));
  for (const name of ["capture.png", "recording.wav", "clip.webm"]) {
    getByText(name);
  }
  await fireEvent.click(getByText("clip.webm"));
  assert.equal(onPreview.mock.calls[0]?.[0].artifact_id, "clip.webm");
});

test("Saved Report Artifacts Open a Preview Instead of Their data: Link", async () => {
  const log = {
    artifact_id: "log",
    label: "saved-report.log",
    path: "saved-report.log",
    href: `data:text/plain;base64,${btoa("ready\n")}`,
  };
  const png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  const image = { artifact_id: "image", label: "saved-capture.png", path: "saved-capture.png", href: png, downloadHref: png };
  const lost = { artifact_id: "lost", label: "lost.log", path: "lost.log", href: null };
  const { getByText, findAllByText, getAllByRole, unmount } = render(ArtifactTree, {
    artifacts: [log, image, lost],
    emptyMessage: "",
    source: embeddedArtifactSource,
  });
  onTestFinished(unmount);
  assert.equal(document.querySelector('a[href^="data:"]'), null);
  await fireEvent.click(getByText("saved-report.log"));
  await vi.waitFor(() => assert.match(document.querySelector("[data-testid='text-artifact-code-pane']")?.textContent ?? "", /ready/));
  await fireEvent.click(getByText("lost.log"));
  await findAllByText("This file's bytes were not saved with the report.");
  await fireEvent.click(getByText("saved-capture.png"));
  await tick();
  const viewer = getAllByRole("dialog").find((dialog) => dialog.querySelector("img"));
  assert.equal(viewer?.querySelector("img")?.getAttribute("src"), png);
  assert.equal(viewer?.querySelector('a[target="_blank"]'), null);
});

test("Native Media Loads Only the Current Image Thumbnail", async () => {
  const artifact = { artifact_id: "image", label: "Image", path: "media/image.png", media_type: "image/png" };
  const recording = { artifact_id: "recording", label: "Recording", path: "media/recording.wav", media_type: "audio/wav" };
  let completePending!: (thumbnail: Blob) => void;
  const pending = new Promise<Blob>((resolve) => {
    completePending = resolve;
  });
  const thumbnail = vi.fn(() => pending);
  let completeCurrent!: (thumbnail: Blob) => void;
  const current = new Promise<Blob>((resolve) => {
    completeCurrent = resolve;
  });
  const thumbnailCurrent = vi.fn(() => current);
  const revoke = vi.spyOn(URL, "revokeObjectURL");
  const transfers = { generation: "1", isCurrent: () => true, open: vi.fn(), download: vi.fn(), thumbnail };
  const { getAllByRole, getByRole, rerender, unmount } = render(MediaGalleryView, {
    artifacts: [artifact, recording],
    emptyMessage: "",
    transfers,
  });

  const [inspectImage, inspectRecording] = getAllByRole("button", { name: "Inspect" });
  // A Recording Opens in the System Player; Only the Image Fetches a Thumbnail.
  await fireEvent.click(inspectRecording);
  assert.equal(thumbnail.mock.calls.length, 0);
  await fireEvent.click(inspectImage);
  assert.equal(thumbnail.mock.calls.length, 1);
  await rerender({
    artifacts: [artifact, recording],
    emptyMessage: "",
    transfers: { ...transfers, generation: "2", thumbnail: thumbnailCurrent },
  });
  assert.equal(thumbnailCurrent.mock.calls.length, 0);

  completePending(new Blob(["stale"], { type: "image/png" }));
  await pending;
  await tick();
  assert.equal(thumbnailCurrent.mock.calls.length, 1);
  assert.equal(getByRole("dialog").querySelector("img"), null);

  completeCurrent(new Blob(["current"], { type: "image/png" }));
  await current;
  await tick();
  const shown = getByRole("dialog").querySelector("img")?.getAttribute("src");
  assert.match(shown ?? "", /^blob:/);
  assert.equal(thumbnailCurrent.mock.calls.length, 1);
  unmount();
  assert.deepEqual(revoke.mock.calls, [[shown]]);
});

test("Note Preview Preserves the Draft and Submits It", async () => {
  const submit = vi.fn();
  const { container: host, unmount } = render(OperatorNotes, {
    notes: [],
    pending: false,
    failure: null,
    onReset: vi.fn(),
    onSubmit: submit,
  });
  onTestFinished(unmount);
  await fireEvent.click(host.querySelector<HTMLButtonElement>("button")!);
  const editor = host.querySelector("textarea");
  assert.ok(editor);
  await fireEvent.input(editor, { target: { value: "**fixture**" } });
  const tabs = host.querySelectorAll<HTMLButtonElement>('[role="tab"]');
  await fireEvent.keyDown(tabs[1], { key: "Enter" });
  assert.equal(tabs[1].getAttribute("aria-selected"), "true");
  const preview = document.getElementById(tabs[1].getAttribute("aria-controls") ?? "");
  assert.equal(preview?.querySelector("strong")?.textContent, "fixture");
  await fireEvent.keyDown(tabs[0], { key: "Enter" });
  assert.equal(host.querySelector("textarea")?.value, "**fixture**");
  const buttons = host.querySelectorAll<HTMLButtonElement>("button");
  await fireEvent.click(buttons[buttons.length - 1]);
  assert.deepEqual(submit.mock.calls[0][0], { kind: "create", markdown: "**fixture**" });
});

test("Integer Cards, Records, Parameters and Criteria Keep Decimal Digits", () => {
  for (const integer of [1152921504606847975n, 18446744073709551615n, -1152921504606847975n, 42n]) {
    const value = new NativeIntegerValue(integer, integer >= 0n);
    const expected = integer.toString();
    const { container, unmount } = render(Metric, {
      label: "Integer",
      value: expected,
      exactValue: expected,
      rawValue: value,
      presentation: "progress",
    });
    assert.equal(container.querySelector("[data-exact-value]")?.textContent, expected);
    unmount();
    assert.equal(formatRecordValue(value), expected);
    assert.equal(formatRecordValue(JSON.parse(JSON.stringify(value))), expected);
    assert.equal(formatValue(value, "V"), `${expected} V`);
    assert.equal(documentTableRows("criteria", [{ result: value }])[0].cells.result, expected);
    assert.equal(
      documentSummaryTile({ metadata: { identifier: "sum", label: "Sum" }, value, format: "number", presentation: "value" }).formatted,
      expected,
    );
  }
  assert.equal(
    documentSummaryTile({
      metadata: { identifier: "mean", label: "Mean" },
      value: new NativeNumberValue(1234.5),
      format: "number",
      presentation: "value",
    }).formatted,
    "1234.5",
  );
});
