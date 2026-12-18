import type { EvidenceScope } from "@generated/host/model";
import type { Wire } from "@/lib/rpc/canonical";
import type { ArtifactLifecycle } from "@/lib/types";
/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Local Imports === */

import { artifactLabel } from "./dashboard";

/* === Types === */

export type ArtifactTreeInput = {
  artifact_id: string;
  label: string;
  path: string;
  href?: string | null;
  downloadHref?: string | null;
  media_type?: string | null;
  stream_state?: ArtifactLifecycle | null;
  description?: string | null;
  size_bytes?: number | null;
  created_at?: string | null;
  group_id?: string | null;
  group_label?: string | null;
  scope?: Wire<EvidenceScope> | null;
};

export type ArtifactTreeFile = ArtifactTreeInput & {
  displayPath: string;
  fileName: string;
};

export type ArtifactTreeFolder = {
  kind: "folder";
  name: string;
  path: string;
  folders: ArtifactTreeFolder[];
  files: ArtifactTreeFile[];
};

/* === Public Functions === */

export function buildArtifactTree(artifacts: ArtifactTreeInput[]): ArtifactTreeFolder {
  const root: ArtifactTreeFolder = {
    kind: "folder",
    name: "Artifacts",
    path: "",
    folders: [],
    files: [],
  };

  artifacts.forEach((artifact) => {
    const displayPath = artifactDisplayPath(artifact);
    const parts = displayPath.split("/").filter(Boolean);
    const fileName = parts.pop() ?? artifactLabel(artifact.label);
    let folder = root;

    parts.forEach((part) => {
      let child = folder.folders.find((candidate) => candidate.name === part);
      if (!child) {
        const childPath = folder.path ? `${folder.path}/${part}` : part;
        child = { kind: "folder", name: part, path: childPath, folders: [], files: [] };
        folder.folders.push(child);
      }
      folder = child;
    });

    folder.files.push({
      ...artifact,
      displayPath,
      fileName,
    });
  });

  sortArtifactFolder(root);
  return root;
}

/** A relative path keeps its folders; an absolute one shows only its file name. */
export function artifactDisplayPath(artifact: Pick<ArtifactTreeInput, "label" | "path">): string {
  const path = normalizeArtifactPath(artifact.path);
  const shown = isAbsolutePath(path) ? path.split("/").pop() : path;
  return shown || artifactLabel(artifact.label);
}

export function formatArtifactSize(sizeBytes?: number | null): string {
  if (sizeBytes == null || !Number.isFinite(sizeBytes) || sizeBytes < 0) {
    return "";
  }
  if (sizeBytes < 1024) {
    return `${sizeBytes} B`;
  }
  if (sizeBytes < 1024 * 1024) {
    return `${Math.ceil(sizeBytes / 1024)} KiB`;
  }
  return `${(sizeBytes / (1024 * 1024)).toFixed(1)} MiB`;
}

export function normalizeArtifactPath(path: string): string {
  return path
    .trim()
    .replaceAll("\\", "/")
    .replace(/^file:\/+/u, "")
    .replace(/\/+/gu, "/")
    .replace(/\/$/u, "");
}

/* === Private Functions === */

function isAbsolutePath(path: string): boolean {
  return path.startsWith("/") || /^[a-zA-Z]:\//u.test(path);
}

function sortArtifactFolder(folder: ArtifactTreeFolder): void {
  folder.folders.sort((left, right) => left.name.localeCompare(right.name));
  // Versions Sharing a Name Follow Their Creation Order.
  folder.files.sort(
    (left, right) =>
      left.fileName.localeCompare(right.fileName, undefined, { numeric: true }) ||
      (left.created_at ?? "").localeCompare(right.created_at ?? ""),
  );
  folder.folders.forEach(sortArtifactFolder);
}
