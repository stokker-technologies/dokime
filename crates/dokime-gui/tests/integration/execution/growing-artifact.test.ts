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
 * A Growing Artifact Is Listed Live and Its Viewer Follows New Bytes in Place
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { create } from "@bufbuild/protobuf";
import { ArtifactMetadataSchema, ArtifactState } from "@generated/host/model";
import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { test, vi } from "vitest";

// Local Imports
import type { ConnectedSession } from "@/app/native-session/session";
import ArtifactTree from "@/components/ArtifactTree.svelte";
import { nativeArtifactSource } from "@/components/native-artifact-source";
import { mapArtifactMetadata } from "@/lib/api/native-content-projection";

/* === Constants === */

const host = vi.hoisted(() => ({ get: vi.fn(), watch: vi.fn(), artifacts: vi.fn() }));

const encoder = new TextEncoder();

/* === Private Functions === */

vi.mock("@/lib/host/client", () => ({
  contentArtifactsGet: (...args: unknown[]) => host.get(...args),
  contentArtifactsWatch: (...args: unknown[]) => host.artifacts(...args),
  filesWatch: (...args: unknown[]) => host.watch(...args),
}));

function artifact(state: ArtifactState, sizeBytes: bigint) {
  return create(ArtifactMetadataSchema, {
    artifactId: "console",
    uploadId: "upload",
    scope: { cycleId: "cycle", executionId: "execution" },
    filename: "console.log",
    contentType: "text/plain",
    sizeBytes,
    state,
  });
}

/** The Live Upload's Watch: The Test Pushes Each Frame The Host Would Send. */
function watch() {
  const frames: unknown[] = [];
  let wake: (() => void) | undefined;
  let ended = false;
  return {
    push(frame: unknown) {
      frames.push(frame);
      wake?.();
    },
    end() {
      ended = true;
      wake?.();
    },
    cancel: vi.fn(async () => {
      ended = true;
      wake?.();
    }),
    async *[Symbol.asyncIterator]() {
      for (;;) {
        const frame = frames.shift();
        if (frame) {
          yield frame;
        } else if (ended) {
          return;
        } else {
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
        }
      }
    },
  };
}

/* === Entry Point === */

test("Growing Artifact Follow", async () => {
  // The Listing Shows the Growing Artifact Live With Its Current Size
  const upload = {
    id: "upload",
    history: { store: "store", epoch: "epoch" },
    writerGeneration: 1n,
    acceptedLength: 0n,
    durableLength: 0n,
  };
  const stream = watch();
  host.get.mockResolvedValue({ metadata: artifact(ArtifactState.GROWING, 0n), upload });
  host.watch.mockResolvedValue(stream);
  const session = {
    identity: { generation: "1", isCurrent: () => true },
    own: () => () => {},
  } as unknown as ConnectedSession;
  const source = nativeArtifactSource(session);
  const view = render(ArtifactTree, {
    artifacts: [mapArtifactMetadata(artifact(ArtifactState.GROWING, 5n))],
    emptyMessage: "",
    source,
  });
  const row = view.getByRole("button", { name: /console\.log/u });
  assert.match(row.textContent ?? "", /Live · 5 B/u);

  // Opening It Follows the Live Upload
  await fireEvent.click(row);
  await waitFor(() => assert.equal(host.watch.mock.calls.length, 1));
  assert.deepEqual(host.watch.mock.calls[0][1], { target: { case: "upload", value: upload }, offset: 0n });
  const pane = () => view.baseElement.querySelector("[data-testid='text-artifact-code-pane']")?.textContent ?? "";
  const status = () => view.baseElement.querySelector("[data-testid='text-artifact-status']")?.textContent ?? "";

  // New Bytes Appear in the Same View Without a Reload
  stream.push({ data: { offset: 0n, bytes: encoder.encode("boot\n") } });
  await waitFor(() => assert.match(pane(), /boot/u));
  stream.push({ data: { offset: 5n, bytes: encoder.encode("ready\n") } });
  await waitFor(() => assert.match(pane(), /ready/u));
  assert.match(pane(), /boot/u);
  assert.match(status(), /Live · 11 B/u);

  // Closing Finishes the Follow Once the Complete Record Lands, and the Listing Shows It
  const records = watch();
  host.artifacts.mockResolvedValue(records);
  stream.push({ completion: { bytes: 11n } });
  stream.end();
  records.push({ artifacts: [artifact(ArtifactState.GROWING, 11n)] });
  records.push({ artifacts: [{ ...artifact(ArtifactState.COMPLETE, 11n), sha256: "digest" }] });
  await waitFor(() => assert.match(status(), /Finished · 11 B/u));
  assert.equal(host.get.mock.calls.length, 1);
  assert.equal(records.cancel.mock.calls.length, 1);
  await view.rerender({ artifacts: [mapArtifactMetadata(artifact(ArtifactState.COMPLETE, 11n))], emptyMessage: "", source });
  assert.match(view.getByRole("button", { name: /console\.log/u }).textContent ?? "", /Finished · 11 B/u);
});
