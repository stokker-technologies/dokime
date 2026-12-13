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
 * Sync Settings Behavior
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";
// Local Imports
import type { PreferencesSnapshot } from "@generated/typescript/application-settings";
import defaults from "@generated/typescript/application-settings.json";
import { SyncState } from "@generated/host/model";
// Third Party Imports
import { QueryClient } from "@tanstack/svelte-query";
import { fireEvent, render, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, onTestFinished, test, vi } from "vitest";
import type { ConnectedSession } from "@/app/native-session/session";
import SyncSection from "@/features/settings/sections/SyncSection.svelte";
import { hubStore } from "@/stores/hub-store";

/* === Constants === */

const fixture = vi.hoisted(() => ({
  read: vi.fn(),
  update: vi.fn(),
}));

/* === Private Functions === */

function snapshot(plugin = ""): PreferencesSnapshot {
  return {
    revision: [7],
    settings: {
      ...structuredClone(defaults),
      sync: { plugin, interval_ms: 60000 },
    } as PreferencesSnapshot["settings"],
  };
}

function show(advanced = false) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { gcTime: Infinity, retry: false } },
  });
  // The Backend Scope Without a Session Reads and Saves Through the Desktop Commands Alone.
  const view = render(SyncSection, {
    session: null as unknown as ConnectedSession,
    advanced,
    queryClient,
  });
  onTestFinished(() => {
    view.unmount();
    queryClient.clear();
    hubStore.getState().setHubState({ sync: null });
  });
  return view;
}

vi.mock("@/lib/desktop/settings", () => ({
  preferencesCommands: {
    desktopSettingsRead: fixture.read,
    desktopSettingsUpdate: fixture.update,
  },
}));
vi.mock("@/lib/notifications", async (original) => ({
  ...(await original<typeof import("@/lib/notifications")>()),
  toast: { success: vi.fn(), error: vi.fn() },
}));
beforeEach(() => {
  vi.resetAllMocks();
  fixture.read.mockImplementation(async () => snapshot());
  fixture.update.mockImplementation(async (_scope, request) => ({
    revision: [8],
    settings: request.settings,
  }));
});

/* === Tests === */

test("Choosing a Shared Store Saves It Under Its Plugin, Showing Only Its Label", async () => {
  hubStore.getState().setHubState({
    sync: {
      state: SyncState.OFF,
      stores: [{ plugin: "contoso.fabric", label: "Microsoft Fabric" }],
      pushed: 0n,
      pulled: 0n,
    },
  });
  const view = show();
  const trigger = await view.findByRole("combobox", { name: "Shared Store" });
  assert.ok(view.getByText("Sealed executions stay on this backend."));
  trigger.focus();
  await fireEvent.keyDown(trigger, { key: "ArrowDown" });
  const listbox = await view.findByRole("listbox");
  const options = within(listbox).getAllByRole("option");
  assert.deepEqual(
    options.map((option) => option.textContent?.trim()),
    ["Off", "Microsoft Fabric"],
  );
  await fireEvent.keyDown(trigger, { key: "End" });
  await fireEvent.keyDown(trigger, { key: "Enter" });
  await tick();
  await vi.waitFor(() => assert.equal(fixture.update.mock.calls.length, 1));
  const [scope, request] = fixture.update.mock.calls[0];
  assert.equal(scope, "backend");
  assert.deepEqual(request.expected_revision, [7]);
  assert.deepEqual(request.settings.sync, {
    plugin: "contoso.fabric",
    interval_ms: 60000,
  });
  assert.ok(!view.container.textContent?.includes("contoso.fabric"));
});

test("Naming the Operator Saves It for the Executions This Machine Runs", async () => {
  const view = show();
  const operator = await view.findByRole("textbox", { name: "Operator" });
  await fireEvent.change(operator, { target: { value: "  Ada Lovelace " } });
  await vi.waitFor(() => assert.equal(fixture.update.mock.calls.length, 1));
  const [, request] = fixture.update.mock.calls[0];
  assert.deepEqual(request.settings.workstation, { operator: "Ada Lovelace", machine: "" });
  assert.deepEqual(request.settings.sync, { plugin: "", interval_ms: 60000 });
});

test("Sync Status Follows the Live Backend Frame", async () => {
  fixture.read.mockImplementation(async () => snapshot("contoso.fabric"));
  const view = show(true);
  await view.findByRole("combobox", { name: "Shared Store" });
  hubStore.getState().setHubState({
    sync: {
      state: SyncState.IDLE,
      stores: [{ plugin: "contoso.fabric", label: "Microsoft Fabric" }],
      syncedAt: { seconds: 1_800_000_000n, nanos: 0 },
      pushed: 3n,
      pulled: 5n,
    },
  });
  await view.findByText(/3 shared, 5 imported since this backend started/);
  hubStore.getState().setHubState({
    sync: {
      state: SyncState.FAILED,
      stores: [],
      pushed: 3n,
      pulled: 5n,
      failure: "Sync: Wait for the Selected Plugin to Become Ready",
    },
  });
  await view.findByText("The last sync failed; it retries on its interval.");
  // A Selected Store That Went Away Stays Listed Instead of Silently Changing.
  assert.equal(view.getByRole("combobox", { name: "Shared Store" }).textContent?.trim(), "Unavailable Store");
  assert.ok(view.getByRole("spinbutton", { name: "Sync Interval" }));
});
