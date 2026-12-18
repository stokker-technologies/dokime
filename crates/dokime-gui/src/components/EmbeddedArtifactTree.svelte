<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  /** A Text Preview Keeps the Dialog Responsive; the Download Button Holds the Whole File. */
  const TEXT_PREVIEW_MAX_CHARS = 1_000_000;

  async function readText(href: string): Promise<string> {
    const embedded = /^data:[^,]*;base64,(.*)$/su.exec(href);
    if (embedded) {
      return new TextDecoder().decode(Uint8Array.from(atob(embedded[1] ?? ""), (char) => char.charCodeAt(0)));
    }
    const response = await fetch(href);
    if (!response.ok) {
      throw new Error(`The file could not be read (${response.status}).`);
    }
    return response.text();
  }
</script>

<script lang="ts">
  import { Dialog } from "bits-ui";
  import { Download } from "@lucide/svelte";
  import { type ArtifactTreeFile, formatArtifactSize } from "../lib/artifact-tree";
  import { failureOf, type NotificationFailure } from "../lib/notification-details";
  import ArtifactTreeView, { type ArtifactTreeProps } from "./ArtifactTreeView.svelte";
  import ErrorCard from "./ErrorCard.svelte";
  import MediaPreviewDialog from "./MediaPreviewDialog.svelte";
  import { resolveMediaArtifact } from "./media-gallery-model";
  import { mediaActions } from "./media-previews.svelte";
  import { buttonVariants } from "./ui/button-variants";
  import DialogContent from "./ui/DialogContent.svelte";

  /** The Artifact Tree of a Saved Report or Export, Whose Files Travel With It as Links; Rows Open a Preview In Place. */
  let tree: ArtifactTreeProps = $props();
  let media = $state<ArtifactTreeFile | null>(null);
  let text = $state<{ artifact: ArtifactTreeFile; content: string | null; failure: NotificationFailure | null } | null>(null);
  const actions = mediaActions(() => undefined);
  const resolvedMedia = $derived(media ? (resolveMediaArtifact(media, tree.runDir, undefined, false) ?? undefined) : undefined);
  const outlineLink = buttonVariants({ size: "sm", variant: "outline" });

  async function preview(artifact: ArtifactTreeFile) {
    if (resolveMediaArtifact(artifact, tree.runDir, undefined, false)) {
      media = artifact;
      return;
    }
    const href = artifact.href ?? artifact.downloadHref;
    const opened = { artifact, content: null, failure: null };
    text = opened;
    if (!href) {
      return;
    }
    try {
      const content = await readText(href);
      if (text?.artifact.artifact_id === artifact.artifact_id) {
        text = { ...opened, content };
      }
    } catch (error: unknown) {
      if (text?.artifact.artifact_id === artifact.artifact_id) {
        text = { ...opened, failure: failureOf(error, "Artifact Preview Unavailable") };
      }
    }
  }
</script>

<ArtifactTreeView {...tree} onPreview={preview} />
<MediaPreviewDialog
  artifact={resolvedMedia}
  failure={undefined}
  {actions}
  onRetry={() => {}}
  onClose={() => {
    media = null;
  }}
/>
<Dialog.Root
  open={text !== null}
  onOpenChange={(open) => {
    if (!open) {
      text = null;
    }
  }}
>
  <DialogContent class="sm:max-w-5xl">
    {#if text}
      {@const href = text.artifact.downloadHref ?? text.artifact.href}
      <div class="grid min-w-0 gap-4">
        <div data-slot="dialog-header" class="flex flex-col gap-2 text-center sm:text-left">
          <Dialog.Title class="truncate text-base leading-none font-medium" title={text.artifact.fileName}
            >{text.artifact.fileName}</Dialog.Title
          >
          <Dialog.Description class="truncate text-sm text-muted-foreground" title={text.artifact.displayPath}>
            {text.artifact.displayPath}
          </Dialog.Description>
        </div>
        {#if text.failure}
          <ErrorCard failure={text.failure} />
        {:else if !href}
          <p class="p-8 text-center text-sm text-muted-foreground">This file's bytes were not saved with the report.</p>
        {:else if text.content === null}
          <p class="p-8 text-center text-sm text-muted-foreground">Loading preview…</p>
        {:else}
          <pre class="max-h-[70vh] overflow-auto rounded-lg border bg-muted/20 p-3 font-mono text-xs whitespace-pre">{text.content.slice(
              0,
              TEXT_PREVIEW_MAX_CHARS,
            )}</pre>
          {#if text.content.length > TEXT_PREVIEW_MAX_CHARS}
            <p class="text-sm text-muted-foreground">Showing the start of the file. Download it to see everything.</p>
          {/if}
        {/if}
        <div class="flex flex-wrap items-center justify-between gap-3">
          <span class="text-sm text-muted-foreground">{formatArtifactSize(text.artifact.size_bytes)}</span>
          {#if href}
            <a class={outlineLink} data-slot="button" data-size="sm" data-variant="outline" download={text.artifact.fileName} {href}>
              <Download data-icon="inline-start" size={14} />
              Download
            </a>
          {/if}
        </div>
      </div>
    {/if}
  </DialogContent>
</Dialog.Root>
