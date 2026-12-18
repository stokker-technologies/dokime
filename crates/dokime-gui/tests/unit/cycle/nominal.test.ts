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
import { render } from "@testing-library/svelte";
import { test } from "vitest";
// Third Party Imports
import { executionControlState, inputNeededLabel, progressCount } from "@/features/cycle/control-model";
import {
  archiveRefusal,
  buildCycleExecutionRows,
  CYCLE_STATE_LABELS,
  type CycleCase,
  type CycleSelection,
  cycleRowSelection,
  cycleState,
  followSelection,
  isCycleArchivable,
  isFollowing,
  isUnstartedExecution,
  offersNewExecution,
  reportDownloadState,
  reportFilename,
  selectedCycleRow,
} from "@/features/cycle/cycle-workspace-model";
import {
  documentRetry,
  documentRetryDelay,
  evidencePaneState,
  isBusyRefusal,
  RECONNECT_MAX_MS,
} from "@/features/cycle/document-query-model";
import {
  CLOSED_LABEL_DRAFT,
  EMPTY_LABEL_ERROR,
  labelEditorKey,
  openLabelEdit,
  refuseLabel,
  updateLabelText,
} from "@/features/cycle/label-editor-model";
// Local Imports
import SettingsFields from "@/features/cycle/SettingsFields.svelte";
import { cycleSettingsReadOnly } from "@/features/cycle/settings-fields";
import CycleStatusPill from "@/features/cycles-home/CycleStatusPill.svelte";
import { archivedCycleGroups, type CycleRow, groupCycleRows } from "@/features/cycles-home/cycles-model";
import { EMPTY_TITLE_ERROR, initialNewCycleForm, newCycleFormError, newCycleRequest } from "@/features/cycles-home/new-cycle-form";
import { sameFrontiers } from "@/lib/api/native-documents";
import { appendRecordTail, RECORD_TAIL } from "@/lib/api/native-evidence";
import { failureOf } from "@/lib/notification-details";
import { ROW_WINDOW_THRESHOLD, rowWindow } from "@/lib/row-window";
import { defaultCycleLabel } from "@/lib/time-format";
import type { HubRecord } from "@/lib/types";
import { focusPresentation } from "@/shell/focus-mode";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

type Execution = Parameters<typeof buildCycleExecutionRows>[1][number];

type ControlInput = Parameters<typeof executionControlState>[0];

type RunControl = ControlInput["controls"];

type FollowInput = Parameters<typeof followSelection>[0];

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

function cases(...ids: string[]): CycleCase[] {
  return ids.map((caseId) => ({ caseId }) as CycleCase);
}

function execution(fields: Record<string, unknown>): Execution {
  return fields as unknown as Execution;
}

/* === Entry Point === */

test("Active Containers Persist", () => {
  const rows = [
    { cycleId: "finished-run", phase: "Active", status: "Completed", attentionCount: 0 },
    { cycleId: "saving-evidence", phase: "Sealing", status: "Stopped", attentionCount: 0 },
    { cycleId: "history", phase: "Sealed", status: "Completed", attentionCount: 0 },
    { cycleId: "unreadable", phase: "SealFailed", status: "Stopped", attentionCount: 0 },
  ] as CycleRow[];
  const groups = groupCycleRows(rows);
  assert.deepEqual(
    groups.find((group) => group.id === "active")?.rows.map((row) => row.cycleId),
    ["finished-run", "saving-evidence"],
  );
  // A Failed Seal Waits On The Operator: Retry Or Archive
  assert.deepEqual(
    groups.find((group) => group.id === "attention")?.rows.map((row) => row.cycleId),
    ["unreadable"],
  );
  assert.deepEqual(
    groups.find((group) => group.id === "recent")?.rows.map((row) => row.cycleId),
    ["history"],
  );
});

test("Cycle State", () => {
  // Stopping One Execution Leaves Its Active Cycle Idle
  const idle = cycleState("active", "stopped", false);
  assert.equal(idle.variant, "outline");
  assert.equal(cycleState("active", "completed", false).label, idle.label);
  assert.equal(cycleState("active", "planned", false).label, idle.label);

  // Running Covers Every Lifecycle That Still Produces Evidence
  const running = cycleState("active", "running", false);
  assert.notEqual(running.label, idle.label);
  for (const lifecycle of ["paused", "stopping"] as const) {
    assert.equal(cycleState("active", lifecycle, false).label, running.label);
  }

  // An Answerable Prompt Means the Cycle Waits on the Operator
  const waiting = cycleState("active", "running", true);
  assert.notEqual(waiting.label, idle.label);
  assert.notEqual(waiting.label, running.label);

  // The Closing Phases Name Only Themselves
  const closing = ["sealing", "sealed", "seal_failed"] as const;
  for (const phase of closing) {
    const state = cycleState(phase, "stopping", true);
    assert.equal(cycleState(phase, "failed", false).label, state.label);
    assert.notEqual(state.label, idle.label);
    assert.notEqual(state.label, running.label);
    assert.notEqual(state.label, waiting.label);
    for (const other of closing) {
      if (other !== phase) {
        assert.notEqual(cycleState(other, "stopping", true).label, state.label);
      }
    }
  }
  assert.equal(cycleState("seal_failed", "stopped", true).variant, "destructive");

  // Only a Settled Seal, Sealed or Failed, Archives
  assert.deepEqual((["active", "sealing", "seal_failed", "sealed"] as const).filter(isCycleArchivable), ["seal_failed", "sealed"]);
});

test("Status Pill", () => {
  // The Longest State Label Renders Whole, on a Track Every Label Sizes
  const longest = CYCLE_STATE_LABELS.reduce((wide, label) => (label.length > wide.length ? label : wide));
  const view = render(CycleStatusPill, { label: longest, tone: "good" });
  const badges = [...view.container.querySelectorAll('[data-slot="badge"]')];
  const visible = badges.filter((badge) => !badge.hasAttribute("aria-hidden"));
  assert.deepEqual(
    visible.map((badge) => badge.textContent),
    [longest],
    "the visible pill states the full label",
  );
  const sizers = badges.filter((badge) => badge.getAttribute("aria-hidden") === "true").map((badge) => badge.textContent);
  assert.deepEqual(sizers, [...CYCLE_STATE_LABELS], "every label sizes the shared track");
  assert.doesNotMatch(view.container.innerHTML, /pill-width|truncate|text-ellipsis/, "no fixed width or ellipsis can clip a label");
  assert.ok(view.container.querySelector(".inline-grid"));
  assert.ok(visible[0].classList.contains("w-full") && visible[0].classList.contains("[grid-area:1/1]"));
  view.unmount();
});

test("Live Data Flow", () => {
  // A Record Tail Appends from Its Stream, Keeps the Latest, Counts Each New Record and Never Duplicates
  const record = (id: number) => ({ record_id: `r${id}` }) as HubRecord;
  const cursor = (position: number) => ({
    positions: [{ history: { store: "s", epoch: "e" }, sequence: BigInt(position) }],
    revisions: [],
  });
  const tail = { cursor: cursor(2), records: [record(1), record(2)], total: 40 };
  const appended = appendRecordTail(tail, [record(2), record(3)], cursor(3));
  assert.deepEqual(
    appended.records.map((item) => item.record_id),
    ["r1", "r2", "r3"],
  );
  assert.equal(appended.cursor?.positions[0]?.sequence, 3n);
  assert.equal(appended.total, 41, "the host's count grows by the records the tail did not hold");
  assert.equal(appendRecordTail(tail, [record(1)], null).records, tail.records, "a page of held records leaves the tail as it was");
  const full = { cursor: cursor(1), records: Array.from({ length: RECORD_TAIL }, (_, index) => record(index)), total: RECORD_TAIL };
  const capped = appendRecordTail(full, [record(RECORD_TAIL)], cursor(2), 5);
  assert.equal(capped.records.length, RECORD_TAIL);
  assert.equal(capped.records.at(-1)?.record_id, `r${RECORD_TAIL}`);
  assert.equal(capped.total, RECORD_TAIL + 6, "records dropped before their frame still count");

  // A Capture with the Held Frontiers Is the Held Document
  const frontiers = { artifactsSha256: "a", processEpoch: "p", stateRevision: 7n } as never;
  assert.ok(sameFrontiers(frontiers, { ...(frontiers as object) } as never));
  assert.ok(!sameFrontiers(frontiers, { ...(frontiers as object), stateRevision: 8n } as never));
  assert.ok(!sameFrontiers(undefined, frontiers));

  // Short Lists Render Whole; Long Ones Render The Viewport And Its Overscan
  assert.deepEqual(rowWindow(50, 28, 0, 600), { after: 0, before: 0, first: 0, last: 50 });
  assert.equal(rowWindow(ROW_WINDOW_THRESHOLD, null, 0, 600).last, 64, "a long list renders a first slice before its pitch is known");
  const scrolled = rowWindow(1_000, 28, 28 * 500, 280);
  assert.equal(scrolled.first, 484);
  assert.equal(scrolled.last, 526);
  assert.equal(scrolled.before, 484 * 28);
  assert.equal(scrolled.after, (1_000 - 526) * 28);
  assert.equal(rowWindow(1_000, 28, 28 * 2_000, 280).last, 1_000, "the window never runs past the end");
});

test("Settings Dialogs", () => {
  const values = { continueAutomatically: true, description: "Bench run", title: "Test Cycle" };
  const onChange = () => {};

  // An Active Cycle Edits Title And Continuation; Its Description Was Written At Creation.
  const active = render(SettingsFields, { onChange, values, readOnly: cycleSettingsReadOnly("active", false) });
  assert.equal((active.getByRole("textbox", { name: "Title" }) as HTMLInputElement).disabled, false);
  assert.equal((active.getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement).disabled, true);
  const continuation = active.getByRole("switch", { name: "Continue Automatically" }) as HTMLButtonElement;
  assert.equal(continuation.disabled, false);
  assert.equal(continuation.getAttribute("aria-checked"), "true");
  active.unmount();

  // A Sealed Cycle Shows All Three Settings Read-Only.
  const sealed = render(SettingsFields, { onChange, values, readOnly: cycleSettingsReadOnly("sealed", false) });
  assert.equal(sealed.container.querySelectorAll("input:disabled, textarea:disabled, button[role=switch]:disabled").length, 3);
  sealed.unmount();

  // An Execution Uses The Same Fields For Its Title.
  const execution = render(SettingsFields, { onChange, values: { title: "Charger Start-Up" } });
  assert.equal(execution.getAllByRole("textbox").length, 1);
  assert.ok(execution.getByRole("textbox", { name: "Title" }));
  assert.equal(execution.queryByRole("switch"), null);
  execution.unmount();
});

test("Node Menus", () => {
  // Archiving Waits for a Sealed Cycle or an Ended Run and Says So
  assert.equal(archiveRefusal(true, "cycle"), undefined);
  assert.ok(archiveRefusal(false, "cycle"));
  assert.ok(archiveRefusal(false, "execution"));

  // Download Report Waits for Sealed Evidence and a Save in Progress
  assert.deepEqual(reportDownloadState(false, true), {
    disabled: false,
    label: "Download Report",
    title: "Download Report",
  });
  const saving = reportDownloadState(true, true);
  assert.equal(saving.disabled, true);
  assert.equal(saving.label, "Download Report");
  assert.notEqual(saving.title, "Download Report");
  assert.equal(reportDownloadState(false, false).disabled, true);
  assert.match(reportDownloadState(false, false).title, /once the run is sealed/);

  // A Saved Report Is Named After Its Cycle or Execution
  assert.equal(reportFilename("Charger Soak"), "Charger Soak.html");
  assert.equal(reportFilename("Execution 1 · OBC / Reconnection"), "Execution 1 · OBC - Reconnection.html");
  assert.equal(reportFilename(' a:b*c? "d" '), "a-b-c- -d.html");
  assert.equal(reportFilename("..."), "report.html");

  // The Archived View Lists Every Archived Cycle in One Group
  const rows = [{ cycleId: "one" }, { cycleId: "two" }] as CycleRow[];
  const [group, ...rest] = archivedCycleGroups(rows);
  assert.equal(rest.length, 0);
  assert.equal(group.title, "Archived");
  assert.deepEqual(group.rows, rows);
});

test("Execution Controls", () => {
  const input = (patch: Partial<ControlInput>): ControlInput => ({
    controls: null,
    progress: null,
    promptWaiting: false,
    status: "running",
    stopping: false,
    newest: true,
    ...patch,
  });
  const running = {
    canStart: true,
    canCancel: true,
    canInspect: true,
    canExport: true,
    canPause: false,
    canResume: false,
    canStop: true,
    mode: null,
    paused: false,
    requestId: "r",
    stopRequested: false,
  } as unknown as NonNullable<RunControl>;

  for (const reportState of ["ready", "failed"] as const) {
    const settled = executionControlState(
      input({
        controls: running,
        status: "passed",
        report: { state: reportState, failure: reportState === "failed" ? "fixture failure" : null },
      }),
    );
    assert.equal(settled.phase, "sealed");
    assert.deepEqual(settled.actions, ["New Execution"]);
    assert.equal(settled.detail, reportState === "failed" ? "fixture failure" : null);
  }

  // An Unstarted Attempt Offers Start and Cancel, Never Stop
  for (const status of ["planned", "created"] as const) {
    const state = executionControlState(input({ status, controls: running }));
    assert.deepEqual(state.actions, ["Start", "Cancel"]);
    assert.doesNotMatch(state.line, /No step in progress/);
  }
  const startable = executionControlState(input({ status: "planned", controls: running }));
  for (const controls of [undefined, { ...running, canStart: false }]) {
    const state = executionControlState(input({ status: "planned", controls }));
    assert.equal(state.phase, "unstarted");
    assert.equal(state.actions.includes("Start"), false);
    assert.notEqual(state.line, startable.line);
    assert.ok(state.detail);
  }

  // Stop Shows Only While an Attempt Runs, After Pause When It Pauses
  assert.deepEqual(executionControlState(input({ controls: running })).actions, ["Stop"]);
  assert.deepEqual(executionControlState(input({ controls: { ...running, canPause: true } })).actions, ["Pause", "Stop"]);
  assert.deepEqual(executionControlState(input({ controls: { ...running, canResume: true, paused: true } })), {
    actions: ["Resume", "Stop"],
    detail: null,
    line: "Paused",
    phase: "paused",
  });
  assert.deepEqual(executionControlState(input({})).actions, []);

  // The Running Step Reads by Its Label Alone, Never Its Id
  const step = executionControlState(input({ controls: running, progress: { completed: 2, label: "Publish Evidence", total: 5 } }));
  assert.equal(step.line, "Publish Evidence");
  assert.equal(step.detail, null);
  assert.equal(executionControlState(input({ controls: running, progress: { completed: 0, label: "", total: 5 } })).line, "Running");

  // A Waiting Prompt Is Named, Not Shown, in Control
  assert.equal(executionControlState(input({ controls: running, promptWaiting: true })).line, "Waits on the prompt below");

  // Runtime Finalization Offers Nothing; A Completed Step Counter Does Not End The Run.
  const settled = executionControlState(input({ controls: { ...running, canPause: true }, status: "finalizing" }));
  assert.deepEqual(settled, { actions: [], detail: null, line: "Finalizing · saving evidence", phase: "finalizing" });
  assert.equal(executionControlState(input({ controls: running, progress: { completed: 5, label: "S", total: 5 } })).phase, "running");
  assert.equal(executionControlState(input({ controls: running, status: "finalizing" })).phase, "finalizing");
  assert.equal(executionControlState(input({ controls: running, status: "passed" })).phase, "sealed");
  const waiting = executionControlState(
    input({ controls: running, progress: { completed: 5, label: "S", total: 5 }, promptWaiting: true }),
  );
  assert.equal(waiting.phase, "waiting");
  assert.deepEqual(waiting.actions, ["Stop"]);

  // A Stop in Flight Offers Nothing Further
  assert.equal(executionControlState(input({ controls: running, stopping: true })).line, "Stopping · saving evidence");

  // The Newest Ended Execution Offers New Execution; An Earlier One Is History
  assert.deepEqual(executionControlState(input({ status: "passed", controls: running })).actions, ["New Execution"]);
  assert.deepEqual(executionControlState(input({ status: "passed", controls: running, newest: false })).actions, []);
  assert.equal(executionControlState(input({ status: "failed" })).phase, "sealed");

  // Missing Plugins Preserve The Terminal State And Offer No New Execution
  for (const status of ["passed", "failed", "interrupted", "stopped"] as const) {
    const unavailable = executionControlState(input({ pluginAvailable: false, status }));
    assert.equal(unavailable.phase, "sealed");
    assert.deepEqual(unavailable.actions, []);
    assert.ok(unavailable.detail);
  }

  // A Pending Catalog Does Not Assert Absence; Running Controls Remain Available
  assert.deepEqual(executionControlState(input({ pluginAvailable: undefined, status: "passed", controls: running })).actions, [
    "New Execution",
  ]);
  assert.deepEqual(executionControlState(input({ controls: running, pluginAvailable: false })).actions, ["Stop"]);

  // The Cycle Names The Executions Waiting On Input
  assert.equal(inputNeededLabel([1, 3]), "Input needed on #1, #3");
  assert.equal(inputNeededLabel([]), null);

  // The Bar Shows Phase and Count
  assert.equal(progressCount({ completed: 38, phase: "Samples", total: 100 }), "Samples 38/100");
  assert.equal(progressCount({ completed: 38, phase: "", total: 100 }), "38/100");
});

test("Label Editing", () => {
  // The Pencil Opens a Draft Holding the Current Label
  assert.deepEqual(openLabelEdit("Charger #2"), {
    mode: "editing",
    original: "Charger #2",
    text: "Charger #2",
    error: null,
  });

  // Enter Saves the Trimmed Label
  const renamed = updateLabelText(openLabelEdit("Charger #2"), "  Charger Burn-In  ");
  assert.deepEqual(labelEditorKey(renamed, "Enter"), { kind: "save", label: "Charger Burn-In" });

  // Escape Cancels Whatever Was Typed
  const typed = updateLabelText(openLabelEdit("Charger #2"), "Charger Burn-In");
  assert.deepEqual(labelEditorKey(typed, "Escape"), { kind: "cancel" });

  // Enter on an Unchanged Label Closes the Draft Without Saving
  const unchanged = updateLabelText(openLabelEdit("Charger #2"), " Charger #2 ");
  assert.deepEqual(labelEditorKey(unchanged, "Enter"), { kind: "cancel" });

  // Enter on a Blank Label Is Refused in Place
  const blank = updateLabelText(openLabelEdit("Charger #2"), "   ");
  assert.deepEqual(labelEditorKey(blank, "Enter"), { kind: "refuse", error: EMPTY_LABEL_ERROR });

  // Other Keys Type, and a Closed Editor Ignores Every Key
  assert.deepEqual(labelEditorKey(openLabelEdit("Charger #2"), "a"), { kind: "none" });
  assert.deepEqual(labelEditorKey(CLOSED_LABEL_DRAFT, "Enter"), { kind: "none" });

  // A Refusal Stays Beside the Draft Until the Operator Types Again
  const refused = refuseLabel(openLabelEdit("Charger #2"), "label must not be empty");
  assert.ok(refused.mode === "editing");
  assert.equal(refused.error, "label must not be empty");
  assert.equal(refused.text, "Charger #2");
  const retyped = updateLabelText(refused, "Charger");
  assert.ok(retyped.mode === "editing");
  assert.equal(retyped.error, null);
  assert.equal(refuseLabel(CLOSED_LABEL_DRAFT, "ignored"), CLOSED_LABEL_DRAFT);
});

test("Execution Rows", () => {
  // A New Execution of a Case Appends a Plain Row While the Old Selection Still Names Its Evidence
  const first = execution({ case_id: "first", test_execution_id: "one", attempt_index: 0 });
  const second = execution({ case_id: "second", test_execution_id: "two", attempt_index: 1 });
  const again = execution({ case_id: "first", test_execution_id: "three", attempt_index: 2 });
  const rows = buildCycleExecutionRows(cases("first", "second"), [again, second, first]);

  assert.deepEqual(
    rows.map((row) => row.key),
    ["one", "two", "three"],
  );
  assert.equal(rows[0].newest, false);
  assert.equal(rows[2].newest, true);
  assert.equal(selectedCycleRow(rows, { executionId: "one" })?.execution, first);
  assert.deepEqual(cycleRowSelection(rows[2]), { executionId: "three" });
  assert.equal(selectedCycleRow(rows, { caseId: "first" }), null);

  // A Case Without an Execution Has a Placeholder and Stale Executions Select No Row
  const only = execution({ case_id: "first", test_execution_id: "one", attempt_index: 0 });
  const placeholders = buildCycleExecutionRows(cases("first", "second"), [only]);

  assert.equal(placeholders.length, 2);
  assert.deepEqual(cycleRowSelection(placeholders[1]), { caseId: "second" });
  assert.equal(selectedCycleRow(placeholders, { caseId: "second" }), placeholders[1]);
  assert.equal(selectedCycleRow(placeholders, { executionId: "removed" }), null);
  assert.equal(selectedCycleRow(placeholders, {}), null);

  // New Execution Is Offered on the Newest Ended Execution of a Case
  const attempts = buildCycleExecutionRows(cases("first", "second", "third"), [
    execution({
      case_id: "first",
      test_execution_id: "one",
      attempt_index: 0,
      status: "interrupted",
    }),
    execution({ case_id: "second", test_execution_id: "two", attempt_index: 1, status: "running" }),
    execution({ case_id: "first", test_execution_id: "three", attempt_index: 2, status: "passed" }),
  ]);

  assert.deepEqual(
    attempts.map((row) => [row.key, offersNewExecution(row)]),
    [
      ["one", false],
      ["two", false],
      ["three", true],
      ["case:third", false],
    ],
  );
});

test("Reloaded Execution Selection", () => {
  const selected: FollowInput = {
    active: "running",
    previousActive: null,
    selection: { executionId: "finished" },
    selectedStatus: undefined,
    previousSelected: null,
  };
  assert.equal(followSelection(selected), null);
  assert.equal(
    followSelection({ ...selected, selectedStatus: "passed", previousSelected: { executionId: "finished", status: undefined } }),
    null,
  );
  assert.equal(
    followSelection({ ...selected, selectedStatus: "passed", previousSelected: { executionId: "finished", status: "passed" } }),
    null,
  );
  assert.equal(
    followSelection({ ...selected, selectedStatus: "passed", previousSelected: { executionId: "another", status: "running" } }),
    null,
  );
  assert.equal(
    followSelection({ ...selected, selectedStatus: "passed", previousSelected: { executionId: "finished", status: "running" } }),
    "running",
  );
});

test("Follow Active", () => {
  // An Explicit Selection Beats Follow Active Until the Operator Returns to It
  const follow = (selection: CycleSelection, extra: Partial<FollowInput> = {}) =>
    followSelection({
      active: "ten",
      previousActive: "ten",
      selectedStatus: undefined,
      previousSelected: null,
      selection,
      ...extra,
    });

  assert.equal(follow({}), "ten", "landing follows the running execution");
  assert.equal(follow({ executionId: "twelve" }), null, "a click on a queued row stays there");
  assert.equal(follow({ view: "cycle" }), null, "the cycle is a selection of its own");
  assert.equal(follow({ caseId: "unrun" }), null);
  assert.equal(follow({ executionId: "ten" }), null, "already on the active one");
  assert.equal(follow({ executionId: "ten" }, { active: "eleven" }), "eleven", "a following selection moves on with the runtime");
  assert.equal(
    follow(
      { executionId: "three" },
      { active: "eleven", selectedStatus: "passed", previousSelected: { executionId: "three", status: "running" } },
    ),
    "eleven",
    "the selected execution ending resumes following",
  );
  assert.equal(
    followSelection({ active: null, previousActive: null, selectedStatus: undefined, previousSelected: null, selection: {} }),
    null,
  );

  // Following Reads the Selection Against the Active Execution
  assert.equal(isFollowing({}, "ten"), true);
  assert.equal(isFollowing({ executionId: "ten" }, "ten"), true);
  assert.equal(isFollowing({ executionId: "twelve" }, "ten"), false);
  assert.equal(isFollowing({ view: "cycle" }, "ten"), false);
  const statuses = ["planned", "created", "running", "passed"] as Parameters<typeof isUnstartedExecution>[0][];
  assert.deepEqual(statuses.map(isUnstartedExecution), [true, true, false, false]);
});

test("Focus Keeps Controls", () => {
  // Focus Drops the Heading but Keeps Start, Stop and a Labelled Exit
  const focused = focusPresentation(true);
  assert.equal(focused.actions, true);
  assert.equal(focused.heading, false);
  assert.equal(focused.toggleLabel, "Leave Focus");

  // Outside Focus the Whole Bar Shows
  assert.deepEqual(focusPresentation(false), {
    actions: true,
    heading: true,
    toggleLabel: "Focus",
  });

  // Only a Frozen Report Has No Actions
  assert.equal(focusPresentation(false, true).actions, false);
});

test("Evidence Pane", () => {
  const busy = Object.assign(new Error("Read Document: Storage Unavailable"), {
    kind: "grpc",
    detail: { code: 14, message: "Read Document: Storage Unavailable", details: [] },
  });
  const failed = Object.assign(new Error("document scope is unknown"), {
    kind: "grpc",
    detail: { code: 5, message: "document scope is unknown", details: [] },
  });
  const budget = Object.assign(new Error("document artifact source budget exhausted"), {
    kind: "grpc",
    detail: { code: 8, message: "document artifact source budget exhausted", details: [] },
  });

  // Busy Refusals Are an Unavailable Host or a Busy Bridge, Never a Message's Wording
  assert.ok(isBusyRefusal(busy));
  assert.ok(isBusyRefusal({ kind: "busy" }));
  assert.ok(!isBusyRefusal(failed));
  assert.ok(!isBusyRefusal(budget), "an exhausted budget is a real failure");
  assert.ok(!documentRetry(1, budget));
  assert.ok(!isBusyRefusal(null));

  // A Busy Read Retries With Capped Backoff; A Failure Retries Once
  assert.ok(documentRetry(50, busy), "busy reads keep retrying");
  assert.ok(documentRetry(0, failed));
  assert.ok(!documentRetry(1, failed));
  assert.equal(documentRetryDelay(0, busy), 1_000);
  assert.equal(documentRetryDelay(2, busy), 4_000);
  assert.equal(documentRetryDelay(20, busy), RECONNECT_MAX_MS);

  // A Read Document Stays on Screen Whatever Later Reads Do
  const pane = (fields: Partial<Parameters<typeof evidencePaneState>[0]>) =>
    evidencePaneState({
      hasDocument: false,
      error: null,
      failureReason: null,
      pending: false,
      ...fields,
    });
  assert.deepEqual(pane({ hasDocument: true, failureReason: busy }), {
    kind: "document",
    staleReason: null,
    failure: undefined,
  });
  assert.deepEqual(pane({ hasDocument: true, error: failed }), {
    kind: "document",
    staleReason: failed.message,
    failure: failureOf(failed, "fixture"),
  });

  // Without a Document, Busy Is Pending and Only a Real Failure Is a Notice
  assert.deepEqual(pane({ pending: true, failureReason: busy }), { kind: "busy" });
  assert.deepEqual(pane({ error: busy }), { kind: "busy" });
  assert.deepEqual(pane({ pending: true }), { kind: "loading" });
  assert.deepEqual(pane({ error: failed }), {
    kind: "failed",
    message: failed.message,
    failure: failureOf(failed, "fixture"),
  });
});

test("New Cycle Form", () => {
  const opened = new Date(2026, 9, 16, 14, 5);
  const form = initialNewCycleForm(opened);

  // The Title Opens as the Moment the Dialog Opened
  assert.equal(form.title, defaultCycleLabel(opened));
  assert.notEqual(form.title, defaultCycleLabel(new Date(2026, 9, 17, 9, 30)));
  assert.equal(form.description, "");
  assert.equal(form.continueAutomatically, false);
  assert.equal(newCycleFormError(form), null);

  // A Blank Title Is Refused
  assert.equal(newCycleFormError({ ...form, title: "   " }), EMPTY_TITLE_ERROR);

  // The Request Trims Its Text and Omits a Blank Description
  assert.deepEqual(newCycleRequest({ continueAutomatically: false, description: "  ", title: "  Bench A  " }), {
    continueAutomatically: false,
    description: undefined,
    label: "Bench A",
  });
  assert.deepEqual(newCycleRequest({ continueAutomatically: true, description: " Night run ", title: "Bench B" }), {
    continueAutomatically: true,
    description: "Night run",
    label: "Bench B",
  });
});
