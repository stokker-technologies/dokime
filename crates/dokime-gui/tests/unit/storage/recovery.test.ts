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
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, test, vi } from "vitest";

// Local Imports
import { type StorageResetContext, storageResetAvailable } from "@/features/settings/storage-reset-model";
import ConnectionScreen from "@/app/native-session/ConnectionScreen.svelte";
import type { SessionState } from "@/app/native-session/session";
import { storageRecoveryAvailable } from "@/app/native-session/errors";

/* === Re-Exports === */

/* === Constants === */

const fixture = vi.hoisted(() => ({
  state: { phase: "failed", error: { kind: "startup", message: "fixture", diagnostics: null } } as {
    phase: string;
    error: unknown;
    reset?: boolean;
  },
  destination: vi.fn(),
  reset: vi.fn(),
  select: vi.fn(),
  status: vi.fn(),
}));

/* === Types === */

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

function resetContext(overrides: Partial<StorageResetContext> = {}): StorageResetContext {
  return {
    desktop: true,
    ownership: "owned_local",
    directory: "/home/operator/.local/share/com.stokker.dokime/data",
    ...overrides,
  } as StorageResetContext;
}

/* === Entry Point === */

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@/lib/desktop/commands", () => ({
  commands: {
    desktopSessionStatus: fixture.status,
    desktopStorageBackupDestination: fixture.destination,
  },
}));
vi.mock("@/lib/desktop/settings", () => ({
  preferencesCommands: { desktopBackendsList: async () => ({ profiles: [] }) },
}));

beforeEach(() => {
  vi.clearAllMocks();
  fixture.state = { phase: "failed", error: { kind: "startup", message: "fixture", diagnostics: null } };
  fixture.destination.mockResolvedValue({ directory: "/fixture/data", archive: "/fixture/archive.zip" });
  fixture.status.mockResolvedValue({ statusRevision: 1, phase: null, connection: { endpoint: null } });
});

afterEach(cleanup);

function renderConnection() {
  return render(ConnectionScreen, {
    owner: {
      subscribe: () => () => {},
      snapshot: () => fixture.state as SessionState,
      select: fixture.select,
      disconnect: async () => {},
      backupAndResetLocalStorage: fixture.reset,
    },
    launch: { localBackendAvailable: true, target: null, expectedBackendId: null, error: null },
    onSettings: () => {},
  });
}

test("Recovery Backs Up to the Picked Archive", async () => {
  const { container } = renderConnection();
  const trigger = container.querySelector<HTMLButtonElement>('[data-action="backup-reset"]');
  assert.ok(trigger);
  assert.equal(trigger.disabled, false);
  await fireEvent.click(trigger);
  await waitFor(() => assert.deepEqual(fixture.reset.mock.calls, [["/fixture/data", "/fixture/archive.zip"]]));
  assert.deepEqual(fixture.destination.mock.calls, [[true]]);
});

test("Cancelling the Archive Picker Leaves Storage Untouched", async () => {
  fixture.destination.mockResolvedValue(null);
  const { container } = renderConnection();
  const trigger = container.querySelector<HTMLButtonElement>('[data-action="backup-reset"]');
  assert.ok(trigger);
  await fireEvent.click(trigger);
  await waitFor(() => assert.equal(fixture.destination.mock.calls.length, 1));
  assert.equal(fixture.reset.mock.calls.length, 0);
});

test("Another Backend's Folder Never Offers Recovery", async () => {
  fixture.state.error = { kind: "backend_running", root: "/fixture/data", message: "fixture" };
  const { container } = renderConnection();
  assert.equal(container.querySelector('[data-action="backup-reset"]'), null);
  assert.equal(storageRecoveryAvailable(fixture.state.error, true, true), false);
});

test("Local Startup Failures Do Not Require Diagnostics or Specific Error Prose", () => {
  for (const error of [
    { kind: "startup", message: "decode", diagnostics: null },
    { kind: "startup", message: "format", diagnostics: { cause: "corrupt", log: null } },
    { kind: "storage_reset", reason: "failed", message: "fixture" },
  ])
    assert.equal(storageRecoveryAvailable(error, true, true), true);
  assert.equal(storageRecoveryAvailable({ kind: "connection" }, false, true), false);
  assert.equal(storageRecoveryAvailable({ kind: "startup" }, true, false), false);
});

test("A Saved Archive Remains Visible After Restart Fails", async () => {
  fixture.state.error = { kind: "archived", archive: "/fixture/archive.zip", error: { kind: "startup", diagnostics: null } };
  const { container } = renderConnection();
  assert.ok(container.querySelector('[title="/fixture/archive.zip"]'));
});

test("Reset Progress Includes the Archive Phase", async () => {
  fixture.state = { phase: "connecting", reset: true, error: null };
  fixture.status.mockResolvedValue({ statusRevision: 2, phase: "deleting", connection: { endpoint: null } });
  const { container } = renderConnection();
  await waitFor(() =>
    assert.deepEqual(
      [...container.querySelectorAll("li[data-state]")].map((step) => step.getAttribute("data-state")),
      ["done", "done", "active", "waiting"],
    ),
  );
});

test("Storage Reset", () => {
  // A Desktop That Owns Its Backend Offers the Reset
  assert.equal(storageResetAvailable(resetContext()), true);

  // A Browser Build Never Offers the Reset
  assert.equal(storageResetAvailable(resetContext({ desktop: false })), false);

  // A Backend This Desktop Did Not Start Is Never Offered the Reset
  for (const ownership of ["attached", "none", null, undefined]) {
    const context = resetContext({ ownership: ownership as StorageResetContext["ownership"] });
    assert.equal(storageResetAvailable(context), false, String(ownership));
  }

  // The Reset Waits Until the Backend Names Its Data Directory
  for (const directory of ["", null, undefined]) {
    assert.equal(storageResetAvailable(resetContext({ directory })), false, String(directory));
  }
});
