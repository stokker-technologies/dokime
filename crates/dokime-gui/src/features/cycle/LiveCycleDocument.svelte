<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { ConnectedSession } from "../../app/native-session/session";
  import type { PlotSettingsPatch, ReportDefaults } from "../../plots/plot-settings";

  export type LiveCycleContext = {
    session: ConnectedSession;
    plotPalette: string[];
    reportDefaults: ReportDefaults;
    traceabilitySave?: ((json: string, filename: string) => Promise<void>) | null;
  };
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { isDocumentSurfaceCard } from "../../components/document/document-surface-policy";
  import DocumentWorkspacePresentation, {
    type DocumentWorkspaceProps,
  } from "../../components/document/DocumentWorkspacePresentation.svelte";
  import OperatorNotes from "../../components/document/OperatorNotes.svelte";
  import OperatorNotesContent from "../../components/document/OperatorNotesContent.svelte";
  import MediaGalleryView from "../../components/MediaGalleryView.svelte";
  import NativeArtifactTree from "../../components/NativeArtifactTree.svelte";
  import { nativeMediaTransfers } from "../../components/native-media-transfers";
  import { savedPlotPoints, updatePlotSettings } from "../../lib/api/native-document-session";
  import { orderedDocumentSections } from "../../lib/document-layout";
  import { failureOf } from "../../lib/notification-details";
  import { toast } from "../../lib/notifications";
  import type { DocumentViewSection } from "../../lib/types";
  import { livePlotDefinition, widthBudgeted } from "../../plots/live-data";
  import { createLivePlotPayloads } from "../../plots/live-data.svelte";
  import { withTraces } from "../../plots/traces";
  import { summaryWindowStore } from "../../stores/summary-window-store";
  import { isActiveExecutionStatus } from "./cycle-workspace-model";
  import { documentSectionWindow } from "./document-workspace";

  let {
    context,
    surface,
    windowControl = false,
    cardFilter = isDocumentSurfaceCard,
    cardChrome,
    onRetry,
  }: DocumentWorkspaceProps & { context: LiveCycleContext; windowControl?: boolean } = $props();
  const session = $derived(context.session);
  const reportDefaults = $derived(context.reportDefaults);
  const plotWindow = $derived(surface.options.plotWindow);
  const sectionWindow = $derived(windowControl && plotWindow ? documentSectionWindow(surface.sections, plotWindow) : undefined);
  const complete = $derived(surface.options.execution !== null && !isActiveExecutionStatus(surface.options.execution.status));
  const transfers = $derived(nativeMediaTransfers(session));
  const plotResetKey = $derived(plotWindow?.option().label ?? "");
  const scopeKey = $derived(`${surface.options.document?.document_id}/${plotResetKey}`);
  let overrides = $state.raw<{ key: string; settings: Record<string, PlotSettingsPatch> }>({ key: "", settings: {} });
  const document = $derived.by(() => {
    const source = surface.options.document;
    if (!source || overrides.key !== scopeKey) {
      return source;
    }
    return {
      ...source,
      cards: source.cards.map((card) => ({
        ...card,
        plots: card.plots.map((plot) => {
          if (!Object.hasOwn(overrides.settings, plot.plot_id)) {
            return plot;
          }
          const { traces, ...display } = overrides.settings[plot.plot_id];
          const shown = { ...plot, ...display };
          return traces ? withTraces(shown, traces.length ? traces : (plot.document_traces ?? [])) : shown;
        }),
      })),
    };
  });
  const sections = $derived(orderedDocumentSections(document));
  // The Host Merges A Saved Count Into The Definition, So Only A Plot Carrying A Count Can Have One.
  const pointsKey = $derived(`${surface.scope?.executionId}/${surface.options.document?.document_id}`);
  const countedPlotIds = $derived(
    visiblePlots(surface.sections)
      .filter((plot) => widthBudgeted(plot) && plot.display_points != null)
      .map((plot) => plot.plot_id)
      .join(";"),
  );
  let savedPoints = $state.raw<{ key: string; points: Record<string, number | null> }>({ key: "", points: {} });
  const saved = $derived(savedPoints.key === pointsKey ? savedPoints.points : {});
  // Unconfigured Plots Use The Backend Defaults Captured In The Report; Cartesian Plots Size From Their Width.
  const plots = $derived(visiblePlots(sections).map((plot) => livePlotDefinition(plot, saved[plot.plot_id], reportDefaults)));
  const live = createLivePlotPayloads(
    () => ({ complete, enabled: true, plots, scope: surface.scope, window: plotWindow }),
    () => session,
  );

  // Keyed By Execution And Document, So A Refreshed Scope Or Frame Does Not Read Again.
  $effect(() => {
    const current = session;
    const key = pointsKey;
    const plotIds = countedPlotIds ? countedPlotIds.split(";") : [];
    const scope = untrack(() => surface.scope);
    const executionId = scope?.executionId;
    const documentId = untrack(() => surface.options.document?.document_id);
    if (!executionId || !documentId || plotIds.length === 0) {
      return;
    }
    let active = true;
    savedPlotPoints(current.identity, { cycleId: scope?.cycleId ?? "", executionId, documentId }, plotIds).then(
      (points) => {
        if (active && current.identity.isCurrent()) {
          // A Count Saved In This Session Stays Over The Read.
          savedPoints = { key, points: { ...points, ...(savedPoints.key === key ? savedPoints.points : {}) } };
        }
      },
      (error: unknown) => {
        if (active && current.identity.isCurrent()) {
          toast.error(failureOf(error, "Read Plot Settings Failed"), { context: "background" });
        }
      },
    );
    return () => {
      active = false;
    };
  });

  async function onPlotSettingsChange(plotId: string, settings: PlotSettingsPatch) {
    const current = session;
    const cycleId = surface.scope?.cycleId;
    const executionId = surface.scope?.executionId;
    const documentId = surface.options.document?.document_id;
    const key = scopeKey;
    const savedKey = pointsKey;
    if (!cycleId || !executionId || !documentId) {
      throw new Error("Open a Running Execution on a Connected Backend Before Saving Plot Settings");
    }
    await updatePlotSettings(current.identity, {
      cycleId,
      executionId,
      documentId,
      plotId,
      displayPoints: settings.display_points,
      downsample: settings.downsample,
      traces: settings.traces,
    });
    if (!current.identity.isCurrent()) {
      return;
    }
    if (scopeKey === key) {
      const previous = overrides.key === key ? overrides.settings : {};
      overrides = { key, settings: { ...previous, [plotId]: { ...previous[plotId], ...settings } } };
    }
    if (pointsKey === savedKey && settings.display_points !== undefined) {
      const previous = savedPoints.key === savedKey ? savedPoints.points : {};
      savedPoints = { key: savedKey, points: { ...previous, [plotId]: settings.display_points } };
    }
  }

  function visiblePlots(shown: DocumentViewSection[]) {
    return shown.flatMap((section) =>
      section.cards.filter((card) => card.kind === "plots" && cardFilter(card)).flatMap((card) => card.plots),
    );
  }
</script>

<DocumentWorkspacePresentation
  {surface}
  {document}
  {cardChrome}
  {cardFilter}
  {onRetry}
  {sectionWindow}
  plotStates={live.states}
  plotPalette={context.plotPalette}
  {plotResetKey}
  measurements={summaryWindowStore.getInitialState()}
  {reportDefaults}
  onPlotSettingsChange={surface.scope.cycleId ? onPlotSettingsChange : undefined}
  traceabilitySave={context.traceabilitySave}
>
  {#snippet cardOverride(
    card,
  )}
    {#if card.kind === "media"}
      <MediaGalleryView artifacts={surface.mediaArtifacts} emptyMessage="No media recorded." {transfers} />
    {:else if card.kind === "artifacts"}
      <NativeArtifactTree artifacts={surface.artifacts} emptyMessage="No artifacts recorded." {session} />
    {:else if surface.scope.cycleId}
      <OperatorNotesContent notes={surface.notes} scope={surface.scope} {session} />
    {:else}
      <OperatorNotes notes={surface.notes} />
    {/if}
  {/snippet}
</DocumentWorkspacePresentation>
