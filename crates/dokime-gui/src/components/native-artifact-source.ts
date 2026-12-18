// Dokime — SPDX-License-Identifier: Apache-2.0
import type { ConnectedSession } from "../app/native-session/session";
import {
  downloadNativeArtifact,
  followNativeArtifact,
  nativeContentSession,
  openNativeArtifact,
  openNativeArtifactWindows,
} from "../lib/api/native-content";
import { nativeMediaThumbnail } from "../lib/api/native-delivery";
import type { ArtifactSource } from "./artifact-source";

export function nativeArtifactSource(session: ConnectedSession): ArtifactSource {
  const content = nativeContentSession(session.identity, session.own);
  return {
    read: (artifact) => openNativeArtifactWindows(session.identity, artifact.artifact_id),
    follow: (artifactId, from) => followNativeArtifact(session.identity, artifactId, from),
    transfers: {
      generation: session.identity.generation,
      isCurrent: () => session.identity.isCurrent(),
      open: (artifact) => openNativeArtifact(content, artifact),
      download: (artifact) => downloadNativeArtifact(content, artifact),
      thumbnail: (artifact) => nativeMediaThumbnail(content, { kind: "artifact", artifactId: artifact.artifact_id }),
    },
  };
}
