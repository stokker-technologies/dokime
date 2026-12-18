<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import DocumentCardContent from "@/components/document/DocumentCardContent.svelte";
  import DocumentViewRenderer, { type DocumentSectionChrome } from "@/components/document/DocumentViewRenderer.svelte";
  import PlotGroupGrid from "@/components/document/PlotGroupGrid.svelte";
  import { createDocumentSurface } from "@/features/cycle/document-surface.svelte";
  import type { DocumentViewPayload, DocumentViewPlot } from "@/lib/types";

  type Props = { document: DocumentViewPayload; sectionChrome?: DocumentSectionChrome; headingsOnly?: boolean };
  let { document, sectionChrome, headingsOnly = false }: Props = $props();
  const surface = createDocumentSurface(
    {
      get document() {
        return document;
      },
      execution: null,
      live: false,
      snapshot: null,
      scope: {},
      parameters: { case: null, execution: null },
      noteElapsedStart: null,
    },
    { artifacts: [], notes: [], health: [], records: [], traceability: null },
  );
</script>

<DocumentViewRenderer {document} {sectionChrome}>
  {#snippet renderCard(card)}
    {#if headingsOnly}
      <PlotGroupGrid
        documentPlots={[
          {
            plot_id: card.card_id,
            title: `${card.title} Plot`,
            plot_type: "time_series",
            stream: "readings",
            y: ["value"],
          } as DocumentViewPlot,
        ]}
        title={card.title}
        showGroupHeaders={false}
        viewportMode="fit"
      />
    {:else if card.kind === "overview"}
      <DocumentCardContent {card} sectionTitle={card.title} {surface} />
    {:else}
      <p>{card.title}</p>
    {/if}
  {/snippet}
</DocumentViewRenderer>
