// Dokime — SPDX-License-Identifier: Apache-2.0
import { untrack } from "svelte";
import { SvelteMap } from "svelte/reactivity";
import { failureOf, type NotificationFailure } from "../lib/notification-details";
import { artifactContentKey, mediaBlobType, type MediaGalleryArtifact } from "./media-gallery-model";

export type MediaTransfers = {
  generation: string;
  isCurrent(): boolean;
  open(artifact: MediaGalleryArtifact): Promise<unknown>;
  download(artifact: MediaGalleryArtifact): Promise<unknown>;
  /** A Bounded PNG Thumbnail; Only Images Have One. */
  thumbnail(artifact: MediaGalleryArtifact): Promise<Blob>;
};

type Request = { artifact: MediaGalleryArtifact; key: string; transfers: MediaTransfers };
type Preview = { url: string; failure?: never } | { url?: never; failure: NotificationFailure };

const MAX_ACTIVE_MEDIA_DOWNLOADS = 2;

export function mediaPreviews(
  getArtifacts: () => readonly MediaGalleryArtifact[],
  getRequested: () => ReadonlySet<string>,
  getTransfers: () => MediaTransfers | undefined,
) {
  const previews = new SvelteMap<string, Preview>();
  const active = new Map<string, Request>();
  let desired = new Map<string, Request>();

  function pump() {
    for (const [id, request] of desired) {
      if (active.size >= MAX_ACTIVE_MEDIA_DOWNLOADS) {
        return;
      }
      if (active.has(id) || previews.has(id) || !request.transfers.isCurrent()) {
        continue;
      }
      active.set(id, request);
      void load(id, request);
    }
  }

  async function load(id: string, request: Request) {
    let preview: Blob | NotificationFailure;
    try {
      preview = await request.transfers.thumbnail(request.artifact);
    } catch (error) {
      preview = failureOf(error, "Media Preview Unavailable");
    }
    if (desired.get(id) === request && request.transfers.isCurrent()) {
      previews.set(id, preview instanceof Blob ? { url: URL.createObjectURL(preview) } : { failure: preview });
    }
    active.delete(id);
    pump();
  }

  /** Forget One Preview, Releasing Its Object URL. */
  function drop(id: string) {
    const url = previews.get(id)?.url;
    if (url) URL.revokeObjectURL(url);
    previews.delete(id);
  }

  $effect(() => {
    const transfers = getTransfers();
    const artifacts = getArtifacts();
    const requested = getRequested();
    const next = new Map<string, Request>();
    if (transfers) {
      for (const artifact of artifacts) {
        const id = artifact.artifact_id;
        // Audio and Video Open in the System Player; Only Images Have a Thumbnail.
        if (!requested.has(id) || artifact.href || artifact.downloadHref || !mediaBlobType(artifact)?.startsWith("image/")) {
          continue;
        }
        const key = artifactContentKey(artifact);
        const previous = desired.get(id);
        next.set(
          id,
          previous?.key === key && previous.transfers.generation === transfers.generation ? previous : { artifact, key, transfers },
        );
      }
    }
    untrack(() => {
      for (const [id, request] of desired) {
        if (next.get(id) !== request) {
          drop(id);
        }
      }
      desired = next;
      pump();
    });
  });

  $effect(() => () => {
    desired.clear();
    for (const id of [...previews.keys()]) drop(id);
  });

  return {
    get(id: string) {
      return previews.get(id);
    },
    retry(id: string) {
      drop(id);
      pump();
    },
  };
}

export type MediaActions = ReturnType<typeof mediaActions>;

type ActionError = { artifactId: string; failure: NotificationFailure };

/** Native Open and Download, One at a Time, Keeping the Last Failure of Each. */
export function mediaActions(getTransfers: () => MediaTransfers | undefined) {
  let openingId = $state<string | null>(null);
  let downloadingId = $state<string | null>(null);
  let openError = $state<ActionError | null>(null);
  let downloadError = $state<ActionError | null>(null);

  return {
    get openingId() {
      return openingId;
    },
    get downloadingId() {
      return downloadingId;
    },
    busy(id: string) {
      return openingId === id || downloadingId === id;
    },
    openError(id: string) {
      return openError?.artifactId === id ? openError.failure : null;
    },
    downloadError(id: string) {
      return downloadError?.artifactId === id ? downloadError.failure : null;
    },
    async open(artifact: MediaGalleryArtifact) {
      const transfers = getTransfers();
      if (!transfers || openingId || downloadingId) {
        return;
      }
      openingId = artifact.artifact_id;
      openError = null;
      try {
        await transfers.open(artifact);
      } catch (error: unknown) {
        openError = { artifactId: artifact.artifact_id, failure: failureOf(error, "Artifact Action Failed") };
      } finally {
        openingId = null;
      }
    },
    async download(artifact: MediaGalleryArtifact) {
      const transfers = getTransfers();
      if (!transfers || downloadingId) {
        return;
      }
      downloadingId = artifact.artifact_id;
      downloadError = null;
      try {
        await transfers.download(artifact);
      } catch (error: unknown) {
        downloadError = { artifactId: artifact.artifact_id, failure: failureOf(error, "Artifact Action Failed") };
      } finally {
        downloadingId = null;
      }
    },
  };
}
