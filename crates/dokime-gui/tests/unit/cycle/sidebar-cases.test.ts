// @vitest-environment happy-dom
// Dokime — SPDX-License-Identifier: Apache-2.0
import assert from "node:assert/strict";
import { fireEvent, render } from "@testing-library/svelte";
import { test, vi } from "vitest";
import CycleSidebarCasesView from "@/features/cycle/CycleSidebarCasesView.svelte";

for (const [name, detailQuery] of [
  ["Pending", { isError: false, error: null }],
  ["Failed", { isError: true, error: new Error("Fixture Read Failed") }],
] as const) {
  test(`The Cycle Row Stays Selectable While Its Detail Read Is ${name}`, async () => {
    const onSelect = vi.fn();
    const view = render(CycleSidebarCasesView, {
      detailQuery,
      label: "Fixture Cycle",
      live: false,
      onSelect,
      selection: { executionId: "fixture-execution" },
    });
    const row = view.getByRole("treeitem", { name: "Fixture Cycle" });
    assert.equal(row.dataset.level, "overview");
    await fireEvent.click(view.getByRole("button", { name: "Fixture Cycle" }));
    assert.deepEqual(onSelect.mock.calls, [[{ view: "cycle" }]]);
    view.unmount();
  });
}
