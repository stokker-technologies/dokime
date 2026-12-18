/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Portable Media Gallery Values And Pure Artifact Computations.
 */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

import type { EvidenceScope } from "@generated/host/model";

// Local Imports
import type { Wire } from "@/lib/rpc/canonical";
import type { ArtifactLifecycle } from "@/lib/types";
import { artifactDisplayPath } from "../lib/artifact-tree";
import { type MediaArtifactKind, mediaArtifactKind } from "../lib/media";

/* === Re-Exports === */

/* === Constants === */
const SAFE_IMAGE_TYPES = new Set(["image/avif", "image/bmp", "image/gif", "image/jpeg", "image/png", "image/webp"]);
const SAFE_VIDEO_TYPES = new Set(["video/mp4", "video/mpeg", "video/ogg", "video/webm"]);
const SAFE_AUDIO_TYPES = new Set(["audio/flac", "audio/mp4", "audio/mpeg", "audio/ogg", "audio/wav", "audio/webm"]);

/* === Types === */
export type MediaGalleryArtifact = {
  artifact_id: string;
  label: string;
  path: string;
  href?: string | null;
  downloadHref?: string | null;
  media_type?: string | null;
  description?: string | null;
  size_bytes?: number | null;
  created_at?: string | null;
  stream_state?: ArtifactLifecycle | null;
  group_id?: string | null;
  group_label?: string | null;
  scope?: Wire<EvidenceScope> | null;
};

export type MediaGalleryProps = {
  artifacts: MediaGalleryArtifact[];
  emptyMessage: string;
  runDir?: string | null;
};

export type ResolvedMediaGalleryArtifact = MediaGalleryArtifact & {
  displayPath: string;
  kind: MediaArtifactKind;
  href: string | null;
  nativeTransfer: boolean;
};

/* === Classes === */

/* === Public Functions === */
export function artifactContentKey(artifact: MediaGalleryArtifact): string {
  return [
    artifact.artifact_id,
    artifact.group_id ?? "",
    artifact.path,
    artifact.media_type ?? "",
    artifact.size_bytes ?? "",
    artifact.stream_state ?? "",
    artifact.scope?.executionId ?? "",
  ].join("\u0000");
}

/** The Gallery Value For a Media Artifact, or Null When It Is Not Media. */
export function resolveMediaArtifact(
  artifact: MediaGalleryArtifact,
  runDir: string | null | undefined,
  previewUrl: string | undefined,
  native: boolean,
): ResolvedMediaGalleryArtifact | null {
  const kind = mediaArtifactKind(artifact);
  if (!kind) return null;
  return {
    ...artifact,
    kind,
    displayPath: artifactDisplayPath(artifact, runDir),
    href: artifact.href ?? artifact.downloadHref ?? previewUrl ?? null,
    downloadHref: artifact.downloadHref ?? artifact.href ?? null,
    nativeTransfer: native && !artifact.href && !artifact.downloadHref,
  };
}

export function mediaBlobType(artifact: MediaGalleryArtifact): string | null {
  // Cache Only Closed Files; A Growing Clip Has No Immutable Preview Yet.
  if (artifact.stream_state === "streaming") return null;
  const explicit = artifact.media_type?.split(";")[0]?.trim().toLowerCase();
  if (explicit && explicit !== "application/octet-stream") return safeMediaType(explicit) ? explicit : null;
  const path = artifact.path.toLowerCase().split(/[?#]/u)[0] ?? "";
  const extension = path.slice(path.lastIndexOf("."));
  if (extension === ".png") return "image/png";
  if (extension === ".jpg" || extension === ".jpeg") return "image/jpeg";
  if (extension === ".gif") return "image/gif";
  if (extension === ".webp") return "image/webp";
  if (extension === ".bmp") return "image/bmp";
  if (extension === ".avif") return "image/avif";
  if (extension === ".mp4" || extension === ".m4v") return "video/mp4";
  if (extension === ".webm") return "video/webm";
  if (extension === ".ogg") return "video/ogg";
  if (extension === ".mpeg" || extension === ".mpg") return "video/mpeg";
  if (extension === ".wav") return "audio/wav";
  if (extension === ".mp3") return "audio/mpeg";
  if (extension === ".flac") return "audio/flac";
  if (extension === ".m4a") return "audio/mp4";
  return null;
}

function safeMediaType(value: string): boolean {
  return SAFE_IMAGE_TYPES.has(value) || SAFE_VIDEO_TYPES.has(value) || SAFE_AUDIO_TYPES.has(value);
}

/* === Private Functions === */

/* === Entry Point === */
