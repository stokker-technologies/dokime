/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Content view models shared by native adapters and the original UI. */

/** Lifecycle of an artifact: a growing one only gains bytes until it closes complete. */
export type ArtifactLifecycle = "static" | "streaming" | "finalized";

/** One bounded `Files.Read` window of a complete artifact, mapped from the wire. */
export type ArtifactReadWindow = {
  offset: number;
  observedSizeBytes: number;
  data: Uint8Array;
};

/** The retained-content identity a follow resumes from at a nonzero offset. */
export type ArtifactIdentity = {
  store: string;
  epoch: string;
  fileId: string;
  executionId: string;
  filename: string;
};

/** One `Files.Watch` frame of a followed artifact, mapped from the wire. */
export type ArtifactFollowEvent =
  | {
      kind: "metadata";
      identity: ArtifactIdentity;
      phase: "producing" | "finished";
      availableLength: number;
      offset: number;
    }
  | { kind: "chunk"; offset: number; data: Uint8Array }
  | { kind: "terminal"; length: number; sha256: string };
