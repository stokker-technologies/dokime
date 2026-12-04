/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Shared Native Response Projection
 */

/* === Imports === */

import type { Wire } from "@/lib/rpc/canonical";

import type { ArtifactLifecycle, ArtifactRecord } from "@/lib/types";

import * as hostModel from "@generated/host/model";

import { nowIso, safeNumber, timestampIso } from "@/lib/api/native-values";

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

export type ArtifactMetadata = Wire<hostModel.ArtifactsListResponse>["artifacts"][number];

type ArtifactState = ArtifactMetadata["state"];

export type NativeArtifactUploadOptions = {
  file: Blob;
  filename: string;
  label?: string | null;
  description?: string | null;
  mediaType?: string | null;
  scope?: ArtifactRecord["scope"];
  groupId?: string | null;
  groupLabel?: string | null;
};

/* === Classes === */

/* === Public Functions === */

export function mapArtifactMetadata(metadata: ArtifactMetadata, overrides?: NativeArtifactUploadOptions): ArtifactRecord {
  const scope = metadata.scope ?? null;
  const filename = metadata.filename || overrides?.filename || metadata.artifactId;
  const contentType = overrides?.mediaType ?? metadata.contentType;
  return {
    artifact_id: metadata.artifactId,
    label: overrides?.label ?? filename,
    path: filename,
    href: null,
    downloadHref: null,
    media_type: contentType ?? null,
    content_kind: mapContentKind(contentType, filename),
    stream_state: mapArtifactState(metadata.state),
    description: overrides?.description ?? null,
    size_bytes: safeNumber(metadata.sizeBytes, "Artifact Metadata size"),
    group_id: overrides?.groupId ?? "cycle-artifacts",
    group_label: overrides?.groupLabel ?? "Cycle Artifacts",
    supersedes_artifact_id: null,
    created_at: timestampIso(metadata.createdAt) ?? nowIso(),
    scope: overrides?.scope ?? scope,
  };
}

/** How a viewer reads an artifact's bytes, from its content type and filename. */
export function mapContentKind(contentType: string | undefined, filename: string): "text" | "binary" | "media" | "unknown" {
  const normalized = contentType?.toLowerCase() ?? "";
  if (
    normalized.startsWith("text/") ||
    ["application/json", "application/ndjson", "application/xml"].includes(normalized) ||
    /\.(csv|jsonl?|log|md|toml|txt|xml|ya?ml)$/iu.test(filename)
  ) {
    return "text";
  }
  if (normalized.startsWith("image/") || normalized.startsWith("audio/") || normalized.startsWith("video/")) {
    return "media";
  }
  return "binary";
}

/* === Private Functions === */

function mapArtifactState(state: ArtifactState): ArtifactLifecycle {
  switch (state) {
    case hostModel.ArtifactState.GROWING:
      return "streaming";
    case hostModel.ArtifactState.COMPLETE:
      return "finalized";
    default:
      return "static";
  }
}

/* === Entry Point === */
