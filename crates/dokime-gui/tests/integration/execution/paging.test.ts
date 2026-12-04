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
import { ARTIFACT_WINDOW_BYTES, pageArtifact } from "@/lib/artifact-paging";
import type { ArtifactReadWindow } from "@/lib/types";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

function boundedServer(content: Uint8Array, { shrinkTo = Number.POSITIVE_INFINITY } = {}) {
  const requests: { offset: number; maxBytes: number }[] = [];
  const read = async (offset: number, maxBytes: number): Promise<ArtifactReadWindow> => {
    requests.push({ offset, maxBytes });
    if (maxBytes < 1 || maxBytes > ARTIFACT_WINDOW_BYTES) {
      throw new Error("max_bytes must be between 0 and 65536");
    }
    const start = Math.min(offset, content.byteLength);
    const end = Math.min(content.byteLength, start + Math.min(maxBytes, shrinkTo));
    return {
      offset: start,
      observedSizeBytes: content.byteLength,
      data: content.subarray(start, end),
    };
  };
  return { read, requests };
}

function bytes(length: number) {
  return Uint8Array.from({ length }, (_, index) => index % 251);
}

/* === Entry Point === */

test("File Paging", async () => {
  // A Small File Loads in One Request
  const small = new TextEncoder().encode("x".repeat(314));
  const single = boundedServer(small);
  const smallPage = await pageArtifact(single.read, { budgetBytes: 256 * 1024 });
  assert.equal(single.requests.length, 1);
  assert.equal(smallPage.stop, "complete");
  assert.equal(smallPage.nextOffset, 314);
  assert.deepEqual(smallPage.data, small);

  // A File Larger Than the Bound Is Read in Bounded Pages with Offset Continuation
  const large = bytes(3 * ARTIFACT_WINDOW_BYTES + 17);
  const bounded = boundedServer(large);
  const largePage = await pageArtifact(bounded.read, { budgetBytes: 256 * 1024 });
  assert.equal(largePage.stop, "complete");
  assert.equal(bounded.requests.length, 4);
  assert.ok(bounded.requests.every(({ maxBytes }) => maxBytes <= ARTIFACT_WINDOW_BYTES));
  assert.deepEqual(
    bounded.requests.map(({ offset }) => offset),
    [0, 1, 2, 3].map((index) => index * ARTIFACT_WINDOW_BYTES),
  );
  assert.deepEqual(largePage.data, large);

  // Continuation Follows the Bytes the Server Actually Returned
  const shrinking = bytes(10_000);
  const short = boundedServer(shrinking, { shrinkTo: 4_000 });
  const shortPage = await pageArtifact(short.read, { budgetBytes: 256 * 1024 });
  assert.deepEqual(
    short.requests.map(({ offset }) => offset),
    [0, 4_000, 8_000],
  );
  assert.deepEqual(shortPage.data, shrinking);

  // The Budget Caps Retained Bytes and the Last Request
  const budgeted = boundedServer(bytes(5 * ARTIFACT_WINDOW_BYTES));
  const budgetPage = await pageArtifact(budgeted.read, { budgetBytes: 100_000 });
  assert.equal(budgetPage.stop, "budget");
  assert.equal(budgetPage.data.byteLength, 100_000);
  assert.equal(budgeted.requests.at(-1)?.maxBytes, 100_000 - ARTIFACT_WINDOW_BYTES);

  // An Empty Window Before the Observed End Stops Instead of Spinning
  let calls = 0;
  const stalled = await pageArtifact(
    async (offset) => {
      calls += 1;
      return { offset, observedSizeBytes: 314, data: new Uint8Array() };
    },
    { budgetBytes: 256 * 1024 },
  );
  assert.equal(calls, 1);
  assert.equal(stalled.stop, "stalled");

  // An Empty File Is Complete After One Request
  const empty = boundedServer(new Uint8Array());
  const emptyPage = await pageArtifact(empty.read, { budgetBytes: 256 * 1024 });
  assert.equal(empty.requests.length, 1);
  assert.equal(emptyPage.stop, "complete");
});
