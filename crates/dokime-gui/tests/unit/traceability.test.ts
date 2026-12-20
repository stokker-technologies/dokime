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
import { test } from "vitest";

// Local Imports
import { traceabilitySnapshotFromItems } from "@/lib/traceability";

/* === Tests === */

const entry = (identifier: string, value: unknown, section = "") => ({ metadata: { identifier, label: identifier }, value, section });

test("Traceability Groups Entries by Their Section, Later Values Replacing Earlier Ones in Place", () => {
  const snapshot = traceabilitySnapshotFromItems(
    [
      {
        traceability_id: "a",
        entries: [entry("host.cpu", "Old CPU", "Host"), entry("git.name", "Ada", "Git Identity"), entry("serial", "42")],
        created_at: "2026-12-20T10:00:00Z",
      },
      {
        traceability_id: "b",
        entries: [entry("host.cpu", "New CPU", "Host"), entry("host.memory", 32, "Host"), entry("empty", "", "Host")],
        created_at: "2026-12-20T10:00:01Z",
      },
    ],
    () => null,
  );
  const groups = snapshot.groups.map((group) => [group.title, group.items.map((item) => item.value)]);
  assert.deepEqual(groups, [
    ["Host", ["New CPU", 32]],
    ["Git Identity", ["Ada"]],
    ["Traceability", ["42"]],
  ]);
});

test("Traceability Keeps a Stated Snapshot as Its Own Section", () => {
  const stated = (id: string) => ({
    traceability_id: id,
    metadata: { identifier: "dut", label: "Device Under Test" },
    entries: [entry("serial", id)],
    created_at: "2026-12-20T10:00:00Z",
  });
  const snapshot = traceabilitySnapshotFromItems([stated("1"), stated("2")], () => null);
  assert.deepEqual(
    snapshot.groups.map((group) => group.title),
    ["Device Under Test", "Device Under Test"],
  );
});

test("Traceability Moves a Re-Sectioned Entry, Drops a Cleared One and Keeps Each Execution's Value", () => {
  const scope = (executionId: string) => ({ executionId });
  const snapshot = traceabilitySnapshotFromItems(
    [
      {
        traceability_id: "a",
        scope: scope("1"),
        entries: [entry("serial", "42", "Device"), entry("note", "x")],
        created_at: "2026-12-20T10:00:00Z",
      },
      {
        traceability_id: "b",
        scope: scope("1"),
        entries: [entry("serial", "42", "Bench"), entry("note", "")],
        created_at: "2026-12-20T10:00:01Z",
      },
      {
        traceability_id: "c",
        scope: scope("2"),
        entries: [entry("serial", "42", "Bench"), entry("operator", "Ada", "App")],
        created_at: "2026-12-20T10:00:02Z",
      },
      { traceability_id: "d", scope: scope("3"), entries: [entry("operator", "Bob", "App")], created_at: "2026-12-20T10:00:03Z" },
    ],
    (value) => (value ?? null) as never,
  );
  const groups = snapshot.groups.map((group) => [group.title, group.items.map((item) => item.value)]);
  assert.deepEqual(groups, [
    ["Bench", ["42"]],
    ["App", ["Ada", "Bob"]],
  ]);
});
