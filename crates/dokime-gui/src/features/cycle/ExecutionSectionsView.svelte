<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { DocumentBlockChrome } from "../../components/document/DocumentViewRenderer.svelte";
  import { isDocumentSurfaceCard } from "../../components/document/document-surface-policy";
  import type { DocumentViewCard } from "../../lib/types";
  import { executionSectionOf } from "./execution-sections-model";

  /** Report Holds The Authored Main Cards With No Dedicated Section. */
  export function isExecutionReportCard(card: DocumentViewCard): boolean {
    return isDocumentSurfaceCard(card) && executionSectionOf(card.kind) === "report";
  }

  export function executionReportCardChrome(card: DocumentViewCard): DocumentBlockChrome {
    return card.kind === "plots" ? "flat" : "embedded";
  }
</script>

<script lang="ts">
  import { Tabs } from "bits-ui";
  import type { Snippet } from "svelte";
  import { type ArtifactSource, embeddedArtifactSource } from "../../components/artifact-source";
  import ArtifactTree from "../../components/ArtifactTree.svelte";
  import DocumentTraceability from "../../components/document/DocumentTraceability.svelte";
  import ErrorCard from "../../components/ErrorCard.svelte";
  import MediaGalleryView from "../../components/MediaGalleryView.svelte";
  import OperatorNotes from "../../components/document/OperatorNotes.svelte";
  import TraceabilityJsonDialog from "../../components/traceability/TraceabilityJsonDialog.svelte";
  import { mediaArtifactKind } from "../../lib/media";
  import type { TestCyclePlan, TestExecution } from "../../lib/types";
  import { pageContentClass } from "../../shell/page-layout";
  import { cycleRowStatus, type CycleExecutionRow } from "./cycle-workspace-model";
  import { BUSY_NOTICE, type evidencePaneState } from "./document-query-model";
  import type { DocumentSurface } from "./document-surface.svelte";
  import { documentHasWindowedCards, documentWindowElapsedUnit } from "./document-workspace";
  import DocumentWorkspacePresentation from "../../components/document/DocumentWorkspacePresentation.svelte";
  import ExecutionParameters from "./ExecutionParameters.svelte";
  import ExecutionSectionCard from "./ExecutionSectionCard.svelte";
  import ExecutionStepsCriteria from "./ExecutionStepsCriteria.svelte";
  import { executionDocumentSections, executionParameterRows } from "./execution-sections-model";
  import NodeSummary from "./NodeSummary.svelte";
  import type { PlotWindow } from "./plot-window-state";
  import PlotWindowControl from "./PlotWindowControl.svelte";
  import PromptHistory from "./PromptHistory.svelte";
  import RecordsSection from "./RecordsSection.svelte";

  type Props = {
    plan: TestCyclePlan | null;
    row: CycleExecutionRow;
    live: boolean;
    titlePrefix: string;
    label: string;
    onRename: ((label: string) => Promise<unknown>) | null;
    started: TestExecution | null;
    surface: DocumentSurface;
    pane: ReturnType<typeof evidencePaneState>;
    plotWindow?: PlotWindow;
    onRetry?: (cardId?: string) => void;
    control?: Snippet;
    promptQueue?: Snippet;
    notesContent?: Snippet;
    /** Where files are read; a report reads the bytes it embeds. */
    artifactSource?: ArtifactSource;
    artifactsAction?: Snippet;
    documentView?: Snippet;
    traceabilitySave?: ((json: string, filename: string) => Promise<void>) | null;
  };

  let {
    plan,
    row,
    live,
    titlePrefix,
    label,
    onRename,
    started,
    surface,
    pane,
    plotWindow,
    onRetry,
    control,
    promptQueue,
    notesContent,
    artifactSource = embeddedArtifactSource,
    artifactsAction,
    documentView,
    traceabilitySave,
  }: Props = $props();

  const present = $derived.by(() => {
    const cards = surface.sections.flatMap((section) => section.cards).filter(isDocumentSurfaceCard);
    const sections = new Set(executionDocumentSections(cards));
    if (surface.sections.some((section) => section.loading || section.unavailable)) {
      sections.add("report");
    }
    return sections;
  });
  const reportSections = $derived(surface.sections.map((section) => ({ ...section, cards: section.cards.filter(isExecutionReportCard) })));
  const template = $derived(plan?.templates.find((item) => item.template_id === row.case.templateId));
  const parameterRows = $derived(executionParameterRows(row.case.testCase?.parameters, template?.parameters ?? []));
  const mediaCount = $derived(surface.artifacts.filter((artifact) => mediaArtifactKind(artifact)).length);
  let artifactPanel = $state("files");
  const hasSteps = $derived(surface.stepRecords.length > 0 || surface.criterionRecords.length > 0);
  const hasTraceability = $derived(Boolean(surface.traceability?.groups.length || surface.traceability?.warnings.length));

  const unstartedNotice = "This case has not run yet. These are the parameters the next attempt will use.";
</script>

{#snippet emptyPanel(message: string)}
  <p class="rounded-lg border border-dashed px-3 py-4 text-center text-sm text-muted-foreground">{message}</p>
{/snippet}

{#snippet plotAction()}
  {#if plotWindow}
    <PlotWindowControl elapsedUnit={documentWindowElapsedUnit(reportSections)} {live} window={plotWindow} />
  {/if}
{/snippet}

<div class="grid min-h-0">
  <div class={[pageContentClass, "min-h-0 overflow-y-auto"]}>
    <NodeSummary
      description={template?.description}
      markdown
      {live}
      {onRename}
      prefix={titlePrefix}
      executionProgress={{ execution: started, steps: surface.stepRecords }}
      status={cycleRowStatus({ ...row, execution: started ?? row.execution })}
      subject="Execution"
      title={label}
    />

    {@render control?.()}
    {#if promptQueue}
      {@render promptQueue()}
    {:else}
      <PromptHistory records={surface.records} />
    {/if}

    <ExecutionSectionCard
      description={started ? null : unstartedNotice}
      empty={parameterRows.length ? null : "This case has no parameters."}
      title="Parameters"
    >
      {#if parameterRows.length}
        <ExecutionParameters rows={parameterRows} />
      {/if}
    </ExecutionSectionCard>

    {#if started}
      {#if pane.kind === "failed"}
        <ErrorCard failure={pane.failure} {onRetry} />
      {:else if pane.kind === "busy" || pane.kind === "loading"}
        <ExecutionSectionCard empty={pane.kind === "busy" ? BUSY_NOTICE : "Reading the document for this execution."} title="Loading" />
      {:else}
        {#if pane.failure}
          <ErrorCard failure={pane.failure} {onRetry} />
        {/if}

        {#if present.has("steps-criteria")}
          <ExecutionSectionCard empty={hasSteps ? null : "No steps or criteria recorded yet."} title="Steps & Criteria">
            {#if hasSteps}
              <ExecutionStepsCriteria criteria={surface.criterionRecords} {live} steps={surface.stepRecords} />
            {/if}
          </ExecutionSectionCard>
        {/if}

        {#if present.has("notes")}
          <ExecutionSectionCard empty={notesContent || surface.notes.length ? null : "No operator notes recorded."} title="Operator Notes">
            {#if notesContent}
              {@render notesContent()}
            {:else if surface.notes.length}
              <OperatorNotes notes={surface.notes} />
            {/if}
          </ExecutionSectionCard>
        {/if}

        {#if live || surface.artifacts.length}
          <!-- One Viewer, Two Panels: Every File as a Tree, and the Media Among Them as a Preview Grid. -->
          <ExecutionSectionCard action={artifactsAction} title="Artifacts">
            <Tabs.Root bind:value={artifactPanel} class="grid min-w-0 gap-3">
              <Tabs.List aria-label="Artifact Panels" class="flex gap-1">
                {#each [
                  { id: "files", label: "Files", count: surface.artifacts.length },
                  { id: "media", label: "Media", count: mediaCount },
                ] as panel (panel.id)}
                  <Tabs.Trigger
                    value={panel.id}
                    class="h-(--control-height) rounded-lg px-3 text-sm font-medium text-muted-foreground outline-none hover:text-foreground data-[state=active]:bg-muted data-[state=active]:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                  >
                    {panel.label}
                    <span class="ml-1 tabular-nums text-muted-foreground">{panel.count}</span>
                  </Tabs.Trigger>
                {/each}
              </Tabs.List>
              <Tabs.Content value="files" class="min-w-0 outline-none">
                {#if !surface.artifacts.length}
                  {@render emptyPanel("No artifacts recorded.")}
                {:else}
                  <ArtifactTree artifacts={surface.artifacts} emptyMessage="" source={artifactSource} />
                {/if}
              </Tabs.Content>
              <Tabs.Content value="media" class="grid min-w-0 gap-3 outline-none">
                {#if mediaCount}
                  <MediaGalleryView artifacts={surface.artifacts} emptyMessage="" transfers={artifactSource.transfers} />
                {/if}
                {#if !mediaCount}
                  {@render emptyPanel("No media recorded.")}
                {/if}
              </Tabs.Content>
            </Tabs.Root>
          </ExecutionSectionCard>
        {/if}

        {#if present.has("report") || live}
          <ExecutionSectionCard
            action={documentHasWindowedCards(reportSections) ? plotAction : undefined}
            empty={present.has("report") ? null : "This execution's document authors no report content."}
            title="Report"
          >
            {#if present.has("report")}
              {#if documentView}
                {@render documentView()}
              {:else}
                <DocumentWorkspacePresentation
                  cardChrome={executionReportCardChrome}
                  cardFilter={isExecutionReportCard}
                  {surface}
                  {onRetry}
                />
              {/if}
            {/if}
          </ExecutionSectionCard>
        {/if}

        <RecordsSection records={surface.records} total={surface.recordTotal} failure={surface.recordsFailure} />

        {#if live || hasTraceability}
          <ExecutionSectionCard empty={hasTraceability ? null : "No traceability recorded."} title="Traceability">
            {#snippet action()}
              <TraceabilityJsonDialog
                exportName={surface.options.traceabilityExportName}
                traceability={surface.traceability}
                save={traceabilitySave}
              />
            {/snippet}
            {#if hasTraceability}
              <DocumentTraceability traceability={surface.traceability} />
            {/if}
          </ExecutionSectionCard>
        {/if}
      {/if}
    {/if}
  </div>
</div>
