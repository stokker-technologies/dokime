<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { Snippet } from "svelte";
  import type { DocumentSurface } from "../../features/cycle/document-surface.svelte";
  import type { PlotWindow } from "../../features/cycle/plot-window-state";
  import type { DocumentViewCard, DocumentViewPayload } from "@/lib/types";
  import type { DocumentPlotProps } from "./DocumentCardContent.svelte";
  import type { DocumentBlockChrome } from "./DocumentViewRenderer.svelte";

  export type DocumentWorkspaceProps = {
    surface: DocumentSurface;
    cardFilter?: (card: DocumentViewCard) => boolean;
    /** The frame each card gets; absent keeps the renderer's default. */
    cardChrome?: (card: DocumentViewCard) => DocumentBlockChrome;
    onRetry?: (cardId?: string) => void;
  };
</script>

<script lang="ts">
  import DocumentCardContent from "./DocumentCardContent.svelte";
  import DocumentViewRenderer from "./DocumentViewRenderer.svelte";
  import { isDocumentSurfaceCard } from "./document-surface-policy";
  import TraceabilityJsonDialog from "../traceability/TraceabilityJsonDialog.svelte";
  import PlotWindowControl from "../../features/cycle/PlotWindowControl.svelte";

  type Props = DocumentWorkspaceProps &
    DocumentPlotProps & {
      /** The document as drawn, where it differs from the surface's own. */
      document?: DocumentViewPayload | null;
      /** Draws the cards a live session adds actions to. */
      cardOverride?: Snippet<[DocumentViewCard]>;
      sectionWindow?: { sectionId: string; elapsedUnit: string | null; window: PlotWindow };
      traceabilitySave?: ((json: string, filename: string) => Promise<void>) | null;
    };

  let {
    surface,
    document = surface.options.document,
    cardFilter = isDocumentSurfaceCard,
    cardChrome,
    cardOverride,
    onRetry,
    sectionWindow,
    traceabilitySave,
    plotStates = surface.plotStates,
    ...plots
  }: Props = $props();

  /** A Report Adds No Evidence Later, So It Leaves Out The Cards That Would Stay Empty. */
  function shown(card: DocumentViewCard): boolean {
    const empty = (card.kind === "artifacts" && !surface.artifacts.length) || (card.kind === "media" && !surface.mediaArtifacts.length);
    return cardFilter(card) && (surface.options.live || !empty);
  }
</script>

<DocumentViewRenderer
  cardFilter={shown}
  {cardChrome}
  {document}
  {onRetry}
  hasSectionAction={(sectionId) => sectionWindow?.sectionId === sectionId}
  hasCardAction={(card) => card.kind === "traceability"}
>
  {#snippet renderCard(
    card,
    section,
  )}
    {#if cardOverride && !card.failure && !card.loading && (card.kind === "artifacts" || card.kind === "media" || card.kind === "notes")}
      {@render cardOverride(card)}
    {:else}
      <DocumentCardContent {...plots} {card} {onRetry} {plotStates} sectionTitle={section?.label ?? card.title} {surface} />
    {/if}
  {/snippet}
  {#snippet cardAction()}
    <TraceabilityJsonDialog
      exportName={surface.options.traceabilityExportName}
      traceability={surface.traceability}
      save={traceabilitySave}
    />
  {/snippet}
  {#snippet sectionAction()}
    {#if sectionWindow}
      <PlotWindowControl elapsedUnit={sectionWindow.elapsedUnit} live window={sectionWindow.window} />
    {/if}
  {/snippet}
</DocumentViewRenderer>
