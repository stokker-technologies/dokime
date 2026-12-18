<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { Snippet } from "svelte";
  import type { DocumentViewCard } from "@/lib/types";
  import type { LivePlotStates } from "@/plots/live-frames";
  import type { PlotMeasurements } from "@/plots/plot-interaction";
  import type { ReportDefaults } from "@/plots/plot-settings";
  import type { DocumentSurface } from "../../features/cycle/document-surface.svelte";
  import { type ArtifactSource, embeddedArtifactSource } from "../artifact-source";
  import type { PlotSettingsChange } from "./PlotGroupGrid.svelte";

  /** How A Document's Plots Are Drawn; A Frozen One Draws Its Captured Frames And Saves No Settings. */
  export type DocumentPlotProps = {
    plotStates?: LivePlotStates;
    plotPalette?: readonly string[];
    plotResetKey?: string;
    measurements?: PlotMeasurements | null;
    reportDefaults?: ReportDefaults;
    onPlotSettingsChange?: PlotSettingsChange;
  };

  /** Where Files Are Read And What An Operator Can Add; A Frozen Document Reads Its Own Bytes And Adds Nothing. */
  export type DocumentEvidenceProps = {
    artifactSource?: ArtifactSource;
    notesContent?: Snippet;
  };

  type Props = DocumentPlotProps &
    DocumentEvidenceProps & {
      card: DocumentViewCard;
      sectionTitle: string;
      surface: DocumentSurface;
      onRetry?: (cardId: string) => void;
    };
</script>

<script lang="ts">
  import ExecutionStepsCriteria from "../../features/cycle/ExecutionStepsCriteria.svelte";
  import ArtifactTree from "../ArtifactTree.svelte";
  import ErrorCard from "../ErrorCard.svelte";
  import MediaGalleryView from "../MediaGalleryView.svelte";
  import Metric from "../Metric.svelte";
  import DocumentStatus from "./DocumentStatus.svelte";
  import DocumentTable from "./DocumentTable.svelte";
  import DocumentTraceability from "./DocumentTraceability.svelte";
  import OperatorNotes from "./OperatorNotes.svelte";
  import PlotGroupGrid from "./PlotGroupGrid.svelte";
  import RecordTimeline from "./RecordTimeline.svelte";

  let {
    card,
    sectionTitle,
    surface,
    onRetry,
    artifactSource = embeddedArtifactSource,
    notesContent,
    plotStates,
    plotPalette,
    plotResetKey = "All",
    measurements,
    reportDefaults,
    onPlotSettingsChange,
  }: Props = $props();
  const live = $derived(surface.options.live);
</script>

{#if card.failure}
  <ErrorCard failure={card.failure} onRetry={onRetry ? () => onRetry(card.card_id) : undefined} />
{:else if card.loading}
  <p role="status" class="text-sm text-muted-foreground">Loading…</p>
{:else if card.kind === "overview"}
  <div class="grid gap-2 [grid-template-columns:repeat(auto-fit,minmax(min(100%,9.5rem),1fr))]">
    {#each card.groups.flatMap((group) => group.metrics) as metric}
      <Metric
        metricId={metric.metric_id}
        label={metric.label}
        value={metric.formatted}
        exactValue={metric.exact ?? undefined}
        rawValue={metric.value}
        detail={metric.detail ?? undefined}
        presentation={metric.presentation}
        state={metric.state}
      />
    {/each}
  </div>
{:else if card.kind === "table"}
  <DocumentTable rows={card.rows} />
{:else if card.kind === "plots"}
  <div class="plot-grid grid gap-3">
    <PlotGroupGrid
      documentPlots={card.plots}
      records={surface.records}
      liveStates={plotStates}
      parameters={surface.parameterContext}
      {plotPalette}
      resetKey={plotResetKey}
      showGroupHeaders={false}
      title={sectionTitle}
      viewportMode={live ? "live" : "fit"}
      zoom={!live}
      {measurements}
      {reportDefaults}
      {onPlotSettingsChange}
    />
  </div>
{:else if card.kind === "media"}
  <MediaGalleryView artifacts={surface.artifacts} emptyMessage="No media recorded." transfers={artifactSource.transfers} />
{:else if card.kind === "artifacts"}
  <ArtifactTree artifacts={surface.artifacts} emptyMessage="No artifacts recorded." source={artifactSource} />
{:else if card.kind === "traceability"}
  <DocumentTraceability traceability={surface.traceability} />
{:else if card.kind === "telemetry_context"}
  <DocumentStatus streams={surface.streams} />
{:else if card.kind === "notes"}
  {#if notesContent}
    {@render notesContent()}
  {:else}
    <OperatorNotes notes={surface.notes} />
  {/if}
{:else if card.kind === "steps"}
  <ExecutionStepsCriteria layout="document" records={surface.stepRecords} emptyMessage="No steps recorded." />
{:else if card.kind === "criteria"}
  <ExecutionStepsCriteria layout="document" records={surface.criterionRecords} emptyMessage="No criteria recorded." />
{:else if card.kind === "health"}
  <DocumentStatus health={surface.health} />
{:else if card.kind === "records"}
  <RecordTimeline records={surface.records} total={surface.recordTotal} />
{/if}
