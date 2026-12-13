// @vitest-environment happy-dom
/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * History Executions Table Behavior
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { render } from "@testing-library/svelte";
import { onTestFinished, test } from "vitest";

// Local Imports
import HistoryExecutionsTable from "@/features/explore/HistoryExecutionsTable.svelte";
import type { ExecutionBrowseEntry } from "@/lib/types/browse";

/* === Tests === */

test("Each Execution Row Names the Machine and Operator That Ran It", () => {
  const entry: ExecutionBrowseEntry = {
    metadata: {
      execution_id: "execution",
      cycle_id: "cycle",
      case_id: "case",
      title: "Thermal Soak",
      operator: "Ada Lovelace",
      machine: "Bench 3",
      status: "passed",
      started_at: null,
      finished_at: null,
      result: null,
    },
    checkpoint: null,
    availability: "stored",
    archived: false,
  };
  const view = render(HistoryExecutionsTable, {
    rows: [entry],
    emptyCycle: false,
    loading: false,
    onInspect: () => {},
    onDelete: () => {},
  });
  onTestFinished(() => view.unmount());
  const headers = view.getAllByRole("columnheader").map((header) => header.textContent?.trim());
  assert.deepEqual(headers.slice(0, 4), ["Execution", "Machine", "Operator", "Status"]);
  const cells = view.getAllByRole("cell").map((cell) => cell.textContent?.trim());
  assert.deepEqual(cells.slice(0, 3), ["Thermal Soak", "Bench 3", "Ada Lovelace"]);
});
