// @vitest-environment happy-dom
// Dokime — SPDX-License-Identifier: Apache-2.0
import assert from "node:assert/strict";
import { fireEvent, render } from "@testing-library/svelte";
import { test, vi } from "vitest";
import DownloadReportAction from "@/features/cycle/DownloadReportAction.svelte";

test("Download Report Enables When the Seal Is Observed Without Remounting", async () => {
  const mutation = { isPending: false, mutateAsync: vi.fn().mockResolvedValue(null) };
  const props = { mutation, executionId: "execution", label: "Execution" };
  const view = render(DownloadReportAction, { ...props, sealed: false });
  try {
    const button = view.getByRole("button") as HTMLButtonElement;
    assert.equal(button.disabled, true);
    assert.match(button.title, /once the run is sealed/);
    await fireEvent.click(button);
    assert.equal(mutation.mutateAsync.mock.calls.length, 0);

    await view.rerender({ ...props, sealed: true });
    assert.equal(view.getByRole("button"), button);
    assert.equal(button.disabled, false);
    await fireEvent.click(button);
    assert.deepEqual(mutation.mutateAsync.mock.calls, [[{ executionId: "execution", label: "Execution" }]]);
    await view.rerender({ ...props, sealed: true, mutation: { ...mutation, isPending: true } });
    assert.equal(button.disabled, true);
    assert.equal(button.textContent?.trim(), "Saving Report…");
  } finally {
    view.unmount();
  }
});
