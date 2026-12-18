<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { Dialog } from "bits-ui";
  import { Download, ExternalLink } from "@lucide/svelte";
  import { formatArtifactSize } from "../lib/artifact-tree";
  import { isEmbeddedHref } from "./artifact-source";
  import { artifactLabel } from "../lib/dashboard";
  import type { NotificationFailure } from "../lib/notification-details";
  import ErrorCard from "./ErrorCard.svelte";
  import { mediaBlobType, type ResolvedMediaGalleryArtifact } from "./media-gallery-model";
  import type { MediaActions } from "./media-previews.svelte";
  import { buttonVariants } from "./ui/button-variants";
  import Button from "./ui/Button.svelte";
  import DialogContent from "./ui/DialogContent.svelte";

  type Props = {
    artifact: ResolvedMediaGalleryArtifact | undefined;
    failure: NotificationFailure | undefined;
    actions: MediaActions;
    onRetry: (artifactId: string) => void;
    onClose: () => void;
  };

  let { artifact, failure, actions, onRetry, onClose }: Props = $props();
  const outlineLink = buttonVariants({ size: "sm", variant: "outline" });
</script>

<Dialog.Root
  open={artifact !== undefined}
  onOpenChange={(open) => {
    if (!open) {
      onClose();
    }
  }}
>
  <DialogContent class="sm:max-w-5xl">
    {#if artifact}
      {@const title = artifact.displayPath.split("/").filter(Boolean).at(-1) ?? artifactLabel(artifact.label)}
      {@const nativeBusy = actions.busy(artifact.artifact_id)}
      {@const openError = actions.openError(artifact.artifact_id)}
      {@const downloadError = actions.downloadError(artifact.artifact_id)}
      <div class="grid gap-4">
        <div data-slot="dialog-header" class="flex flex-col gap-2 text-center sm:text-left">
          <Dialog.Title data-slot="dialog-title" class="truncate text-base leading-none font-medium" {title}>{title}</Dialog.Title>
          <Dialog.Description data-slot="dialog-description" class="truncate text-sm text-muted-foreground" title={artifact.displayPath}>
            {artifact.displayPath}
          </Dialog.Description>
        </div>
        <div class="overflow-hidden rounded-lg border bg-muted/20 p-2">
          {#if artifact.href}
            {#if artifact.kind === "image"}
              <img alt={title} class="max-h-[70vh] w-full object-contain" src={artifact.href}>
            {:else if artifact.kind === "audio"}
              <!-- svelte-ignore a11y_media_has_caption (Operator Recordings Have No Caption Sidecars) -->
              <audio class="w-full" controls preload="metadata" src={artifact.href}></audio>
            {:else}
              <!-- svelte-ignore a11y_media_has_caption (Captured Videos Have No Caption Sidecars) -->
              <video autoplay class="max-h-[70vh] w-full" controls preload="metadata" src={artifact.href}></video>
            {/if}
          {:else if artifact.nativeTransfer && mediaBlobType(artifact)?.startsWith("image/")}
            <div class="grid justify-items-center gap-3 p-8 text-center text-sm text-muted-foreground">
              {#if failure}
                <ErrorCard {failure} onRetry={() => onRetry(artifact.artifact_id)} />
              {:else}
                <p>Loading media preview…</p>
              {/if}
            </div>
          {:else if artifact.nativeTransfer && artifact.kind !== "image"}
            <p class="p-8 text-center text-sm text-muted-foreground">Open plays this recording in the system player.</p>
          {:else}
            <p class="p-8 text-center text-sm text-muted-foreground">Preview unavailable for this media artifact.</p>
          {/if}
        </div>
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="text-sm text-muted-foreground">
            {artifact.group_label ? artifactLabel(artifact.group_label) : "Media Artifact"}
            {artifact.size_bytes ? ` • ${formatArtifactSize(artifact.size_bytes)}` : ""}
          </div>
          <div class="flex flex-wrap items-center gap-2">
            {#if artifact.nativeTransfer}
              <Button disabled={nativeBusy} size="sm" variant="outline" onclick={() => actions.open(artifact)}>
                <ExternalLink data-icon="inline-start" size={14} />
                {actions.openingId === artifact.artifact_id ? "Opening…" : "Open"}
              </Button>
              <Button disabled={nativeBusy} size="sm" variant="outline" onclick={() => actions.download(artifact)}>
                <Download data-icon="inline-start" size={14} />
                {actions.downloadingId === artifact.artifact_id ? "Saving…" : "Download"}
              </Button>
            {:else}
              <!-- An Embedded File Has No Page of Its Own To Open, Only Bytes To Save. -->
              {#if artifact.href && !isEmbeddedHref(artifact.href)}
                <a
                  class={outlineLink}
                  data-slot="button"
                  data-size="sm"
                  data-variant="outline"
                  href={artifact.href}
                  rel="noreferrer"
                  target="_blank"
                >
                  <ExternalLink data-icon="inline-start" size={14} />
                  Open
                </a>
              {/if}
              {#if artifact.downloadHref}
                <a
                  class={outlineLink}
                  data-slot="button"
                  data-size="sm"
                  data-variant="outline"
                  download={artifact.displayPath.split("/").at(-1)}
                  href={artifact.downloadHref}
                >
                  <Download data-icon="inline-start" size={14} />
                  Download
                </a>
              {/if}
            {/if}
            {#if openError}
              <ErrorCard notificationContext="action" failure={openError} />
            {/if}
            {#if downloadError}
              <ErrorCard notificationContext="action" failure={downloadError} />
            {/if}
          </div>
        </div>
      </div>
    {/if}
  </DialogContent>
</Dialog.Root>
