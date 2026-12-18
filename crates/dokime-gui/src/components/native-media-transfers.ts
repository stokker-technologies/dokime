// Dokime — SPDX-License-Identifier: Apache-2.0
import type { ConnectedSession } from "../app/native-session/session";
import { downloadNativeArtifact, nativeContentSession, openNativeArtifact } from "../lib/api/native-content";
import { nativeMediaThumbnail } from "../lib/api/native-delivery";
import type { MediaTransfers } from "./media-previews.svelte";

export function nativeMediaTransfers(session: ConnectedSession): MediaTransfers {
  const content = nativeContentSession(session.identity, session.own);
  return {
    generation: session.identity.generation,
    isCurrent: () => session.identity.isCurrent(),
    open: (artifact) => openNativeArtifact(content, artifact),
    download: (artifact) => downloadNativeArtifact(content, artifact),
    thumbnail: (artifact) => nativeMediaThumbnail(content, { kind: "artifact", artifactId: artifact.artifact_id }),
  };
}
