<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import { isDocumentSurfaceCard } from "../../components/document/document-surface-policy";
  import type { DocumentViewCard } from "../../lib/types";

  /** The Cycle Closes With One Shared Records Section. */
  export function isCycleEvidenceCard(card: DocumentViewCard): boolean {
    return isDocumentSurfaceCard(card) && card.kind !== "records";
  }
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import ErrorCard from "../../components/ErrorCard.svelte";
  import { pageContentClass } from "../../shell/page-layout";
  import { BUSY_NOTICE, type evidencePaneState } from "./document-query-model";
  import type { DocumentSurface } from "./document-surface.svelte";
  import { executionPagePrompts } from "./execution-sections-model";
  import DocumentWorkspacePresentation from "../../components/document/DocumentWorkspacePresentation.svelte";
  import PromptHistory from "./PromptHistory.svelte";
  import RecordsSection from "./RecordsSection.svelte";

  type Props = {
    surface: DocumentSurface;
    pane: ReturnType<typeof evidencePaneState>;
    onRetry?: (cardId?: string) => void;
    documentView?: Snippet;
    lead?: Snippet;
    promptQueue?: Snippet;
  };

  let { surface, pane, onRetry, documentView, lead, promptQueue }: Props = $props();
</script>

<div class="grid min-h-0">
  <div class={[pageContentClass, "min-h-0 overflow-y-auto"]}>
    {@render lead?.()}
    {#if promptQueue}
      {@render promptQueue()}
    {:else}
      <PromptHistory prompts={executionPagePrompts(surface.prompts, null)} />
    {/if}
    {#if pane.kind === "failed"}
      <ErrorCard failure={pane.failure} {onRetry} />
    {:else if pane.kind === "busy" || pane.kind === "loading"}
      <div class="grid justify-items-stretch gap-2 py-8">
        <p class="font-sans text-sm font-semibold">Loading</p>
        <p class="max-w-prose text-sm text-muted-foreground">
          {pane.kind === "busy" ? BUSY_NOTICE : "Reading the document for this selection."}
        </p>
      </div>
    {:else}
      <div class="grid gap-6">
        {#if pane.failure}
          <ErrorCard failure={pane.failure} {onRetry} />
        {/if}
        {#if documentView}
          {@render documentView()}
        {:else}
          <DocumentWorkspacePresentation cardFilter={isCycleEvidenceCard} {surface} {onRetry} />
        {/if}
        <RecordsSection records={surface.records} total={surface.recordTotal} failure={surface.recordsFailure} />
      </div>
    {/if}
  </div>
</div>
