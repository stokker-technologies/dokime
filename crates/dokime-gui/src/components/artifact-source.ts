// Dokime — SPDX-License-Identifier: Apache-2.0
import type { ReadArtifactWindow } from "../lib/artifact-paging";
import type { ArtifactTreeInput } from "../lib/artifact-tree";
import type { NativeStream } from "../lib/rpc/transport";
import type { ArtifactFollowEvent, ArtifactIdentity } from "../lib/types";
import type { MediaTransfers } from "./media-previews.svelte";

/** Where artifact bytes come from: the connected host, or the report that embeds them. */
export type ArtifactSource = {
  /** A bounded window reader of one complete artifact; it refuses an artifact without bytes. */
  read(artifact: ArtifactTreeInput): Promise<ReadArtifactWindow>;
  /** The bytes a growing artifact has and those it still receives; nothing grows in a report. */
  follow?(artifactId: string, from: { identity: ArtifactIdentity | null; offset: number }): Promise<NativeStream<ArtifactFollowEvent>>;
  /** Opening, saving and thumbnails through the desktop; a report uses the artifact's own link. */
  transfers?: MediaTransfers;
};

/** Whether a link points at bytes embedded in the page rather than at a page of its own. */
export function isEmbeddedHref(href: string | null | undefined): boolean {
  return /^(?:data|blob):/u.test(href ?? "");
}

/** Reads the bytes a report carries behind its embedded links. */
export const embeddedArtifactSource: ArtifactSource = {
  async read({ href }) {
    if (!href || !isEmbeddedHref(href)) {
      throw new Error("This file's bytes were not saved with the report.");
    }
    const bytes = new Uint8Array(await (await fetch(href)).arrayBuffer());
    return async (offset, maxBytes) => ({
      offset,
      observedSizeBytes: bytes.length,
      data: bytes.subarray(offset, offset + maxBytes),
    });
  },
};
