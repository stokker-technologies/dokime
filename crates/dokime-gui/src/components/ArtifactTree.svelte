<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { ArtifactTreeFile } from "../lib/artifact-tree";
  import { mediaArtifactKind } from "../lib/media";
  import type { ArtifactSource } from "./artifact-source";
  import ArtifactTreeView, { type ArtifactTreeProps } from "./ArtifactTreeView.svelte";
  import MediaPreviewDialog from "./MediaPreviewDialog.svelte";
  import { resolveMediaArtifact } from "./media-gallery-model";
  import { mediaActions, mediaPreviews } from "./media-previews.svelte";
  import TextArtifactViewer from "./TextArtifactViewer.svelte";

  let { source, ...tree }: ArtifactTreeProps & { source: ArtifactSource } = $props();
  let preview = $state<ArtifactTreeFile | null>(null);
  let media = $state<ArtifactTreeFile | null>(null);
  const transfers = $derived(source.transfers);
  // Media Rows Load Only The One Preview That Is Open.
  const mediaPreview = mediaPreviews(
    () => (media ? [media] : []),
    () => new Set(media ? [media.artifact_id] : []),
    () => transfers,
  );
  const mediaTransfers = mediaActions(() => transfers);
  const resolvedMedia = $derived(
    media ? (resolveMediaArtifact(media, mediaPreview.get(media.artifact_id)?.url, Boolean(transfers)) ?? undefined) : undefined,
  );
</script>

<ArtifactTreeView
  {...tree}
  actions={transfers}
  onPreview={(artifact) => {
    if (mediaArtifactKind(artifact)) {
      media = artifact;
    } else {
      preview = artifact;
    }
  }}
/>
<TextArtifactViewer
  artifact={preview}
  {source}
  open={preview !== null}
  onOpenChange={(open) => {
    if (!open) {
      preview = null;
    }
  }}
/>
<MediaPreviewDialog
  artifact={resolvedMedia}
  failure={resolvedMedia ? mediaPreview.get(resolvedMedia.artifact_id)?.failure : undefined}
  actions={mediaTransfers}
  onRetry={mediaPreview.retry}
  onClose={() => {
    media = null;
  }}
/>
