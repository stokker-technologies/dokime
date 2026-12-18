<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { ResolvedMediaGalleryArtifact } from "./media-gallery-model";
  import { artifactLabel } from "../lib/dashboard";

  function mediaArtifactTitle(artifact: Pick<ResolvedMediaGalleryArtifact, "displayPath" | "label">): string {
    return artifact.displayPath.split("/").filter(Boolean).at(-1) ?? artifactLabel(artifact.label);
  }
</script>

<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import MediaGalleryCard from "./MediaGalleryCard.svelte";
  import MediaPreviewDialog from "./MediaPreviewDialog.svelte";
  import { type MediaGalleryProps, resolveMediaArtifact } from "./media-gallery-model";
  import { mediaActions, mediaPreviews, type MediaTransfers } from "./media-previews.svelte";

  type Props = MediaGalleryProps & { transfers?: MediaTransfers };

  let { artifacts, emptyMessage, runDir, transfers }: Props = $props();
  let selectedId = $state<string | null>(null);
  const visible = new SvelteSet<string>();
  const preview = mediaPreviews(
    () => artifacts,
    () => new Set(selectedId ? [...visible, selectedId] : visible),
    () => transfers,
  );
  const actions = mediaActions(() => transfers);
  // Newest First, So a Running Test's Latest Capture Leads the Grid.
  const resolved = $derived(
    artifacts
      .flatMap((artifact) => resolveMediaArtifact(artifact, runDir, preview.get(artifact.artifact_id)?.url, Boolean(transfers)) ?? [])
      .sort((left, right) => (right.created_at ?? "").localeCompare(left.created_at ?? "")),
  );
  const selected = $derived(resolved.find((artifact) => artifact.artifact_id === selectedId));

  function markVisible(artifactId: string, isVisible: boolean) {
    if (isVisible) {
      visible.add(artifactId);
    } else {
      visible.delete(artifactId);
    }
  }
</script>

{#if resolved.length}
  <div class="grid grid-cols-[repeat(auto-fill,minmax(min(100%,--spacing(36)),1fr))] gap-2" data-testid="media-gallery">
    {#each resolved as artifact (artifact.artifact_id)}
      <MediaGalleryCard
        {artifact}
        title={mediaArtifactTitle(artifact)}
        onInspect={() => {
          selectedId = artifact.artifact_id;
        }}
        onNativeOpen={() => actions.open(artifact)}
        onNativeDownload={() => actions.download(artifact)}
        nativeBusy={actions.busy(artifact.artifact_id)}
        nativeOpenError={actions.openError(artifact.artifact_id)?.message ?? null}
        nativeDownloadError={actions.downloadError(artifact.artifact_id)?.message ?? null}
        onRetry={() => preview.retry(artifact.artifact_id)}
        previewError={preview.get(artifact.artifact_id)?.failure?.message ?? null}
        onVisibilityChange={transfers ? markVisible : undefined}
      />
    {/each}
  </div>
  <MediaPreviewDialog
    artifact={selected}
    failure={selected ? preview.get(selected.artifact_id)?.failure : undefined}
    {actions}
    onRetry={preview.retry}
    onClose={() => {
      selectedId = null;
    }}
  />
{:else}
  <p class="text-sm text-muted-foreground">{emptyMessage}</p>
{/if}
