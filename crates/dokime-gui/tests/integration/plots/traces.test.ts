// @vitest-environment happy-dom
/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Trace Table Editing
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { cleanup, fireEvent, render } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, test } from "vitest";

// Local Imports
import { seriesLegendColumns, seriesLegendRows } from "@/lib/statistics";
import type { DocumentDataExpression, DocumentTrace } from "@/lib/types";
import StatsSummaryTable from "@/plots/StatsSummaryTable.svelte";
import { addedTrace, traceField, type TraceEditor } from "@/plots/traces";

/* === Constants === */

const column = (field: string): DocumentDataExpression => ({ label: "", kind: { case: "stream", value: { identifier: "power", field } } });

/* === Tests === */

afterEach(cleanup);

test("Trace Rows Expand to One Line of Pickers, and Add and Reset Save the Traces", async () => {
  const saved: (DocumentTrace[] | null)[] = [];
  const traces: DocumentTrace[] = [{ y: column("voltage"), axis: "left" }];
  const choices = [column("voltage"), column("current")];
  const editor: TraceEditor = {
    traces,
    choices: [
      { value: "voltage", label: "Voltage" },
      { value: "current", label: "Current" },
    ],
    resettable: true,
    onChange: async (next) => {
      saved.push(next);
    },
    added: () => addedTrace(traces, choices),
  };
  const rows = seriesLegendRows({ hidden: new Set(), summaries: [], traces: [{ key: "voltage", label: "Voltage", color: "#000000" }] });
  const { container, getByRole, getByText } = render(StatsSummaryTable, {
    legend: { columns: seriesLegendColumns(null), rows, pending: false, editor },
  });

  assert.equal(container.querySelector("[data-trace-editor]"), null);
  await fireEvent.click(getByRole("button", { name: "Edit Voltage" }));
  const pickers = container.querySelector('[data-trace-editor="voltage"] .flex-nowrap');
  assert.ok(pickers);
  assert.deepEqual(
    [...pickers.querySelectorAll('[data-slot="select-trigger"]')].map((picker) => picker.getAttribute("aria-label")),
    ["Value", "Axis"],
  );
  // One Trace Is the Least a Plot Shows.
  assert.ok((getByText("Remove").closest("button") as HTMLButtonElement).disabled);

  await fireEvent.click(getByText("Add Trace"));
  await tick();
  assert.equal(saved.length, 1);
  assert.deepEqual(
    saved[0]?.map((trace) => traceField(trace.y)),
    ["voltage", "current"],
  );

  await fireEvent.click(getByText("Reset Traces"));
  await tick();
  assert.equal(saved[1], null);
});
