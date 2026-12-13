<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  /* === External Imports === */

  import type { Snippet } from "svelte";

  /* === Local Imports === */

  import { seriesLegendColumns, seriesLegendRows, toggleTrace } from "../../lib/statistics";
  import type { PlotCartesianFrame } from "../../lib/types";
  import CartesianPlot from "../CartesianPlot.svelte";
  import { resolvePlotCssColor, sequentialColorScale } from "../colors";
  import { instantTime, orderedInstants } from "../instants";
  import PlotPlayback from "../PlotPlayback.svelte";
  import { plotPlayback } from "../playback.svelte";
  import Scene3D from "../Scene3D.svelte";
  import StatsSummaryTable from "../StatsSummaryTable.svelte";
  import { trajectoryTraces } from "../scene3d";
  import type { PlotCardSpec, PlotViewportMode } from "../types";

  let {
    actions,
    plot,
    resetKey,
    viewportMode = "fit",
  }: {
    actions?: Snippet;
    plot: PlotCardSpec;
    resetKey?: string;
    viewportMode?: PlotViewportMode;
  } = $props();
  const instants = $derived(
    orderedInstants(plot.series.flatMap((series) => series.points.flatMap((point) => (point.instant ? [point.instant] : [])))),
  );
  const playback = plotPlayback(
    () => plot.series,
    () => instants,
  );
  const time = $derived(playback.instant ? instantTime(playback.instant) : null);
  const series = $derived(
    playback.data.map((series) => ({
      ...series,
      points: series.points
        .filter((point) => {
          const stamp = point.instant ? instantTime(point.instant) : null;
          return time !== null && stamp !== null && stamp <= time;
        })
        .sort((a, b) => {
          const left = instantTime(a.instant ?? "") ?? 0n;
          const right = instantTime(b.instant ?? "") ?? 0n;
          return left < right ? -1 : left > right ? 1 : 0;
        }),
    })),
  );
  const frame: PlotCartesianFrame = $derived({
    mode: "faceted",
    series: series.map((item) => ({
      x: item.points.map((point) => Number(point.x)),
      y: item.points.map((point) => point.y),
      ...(item.points.some((point) => point.color !== undefined) ? { color: item.points.map((point) => point.color ?? null) } : {}),
    })),
    point_count: series.reduce((count, item) => count + item.points.length, 0),
    signature: JSON.stringify(series),
  });

  // A trace that plots depth draws the whole trajectory in 3D.
  let hiddenTraces = $state.raw<ReadonlySet<string>>(new Set());
  const axes = $derived({ x: plot.xLabel ?? "X", y: plot.series[0]?.label ?? "Y", z: plot.depthLabel ?? "Z" });
  const lineColors = $derived(plot.colors.map((color) => resolvePlotCssColor(color, globalThis.document?.documentElement)));
  const depthData = $derived(
    plot.depthLabel
      ? trajectoryTraces({
          series,
          colors: lineColors,
          colorScales: Object.fromEntries(
            Object.entries(plot.pointColors ?? {}).map(([key, coloring]) => [
              key,
              { label: coloring.label, color: sequentialColorScale([0, 1], coloring.scale).color },
            ]),
          ),
          hidden: hiddenTraces,
          axes,
        })
      : [],
  );
  const legendRows = $derived(
    seriesLegendRows({
      hidden: hiddenTraces,
      summaries: plot.summaries ?? [],
      traces: series.map((item, index) => ({ key: item.key, label: item.label, color: plot.colors[index] ?? "currentColor" })),
    }),
  );
</script>

<div class="min-w-0" data-trajectory-instant={playback.instant ?? ""}>
  {#if plot.depthLabel}
    <Scene3D
      plotId={plot.key}
      title={plot.title}
      unit={plot.unit}
      badge="Trajectory"
      pointCount={frame.point_count}
      data={depthData}
      axes={{ ...axes, xLog: plot.xScale === "log", yLog: plot.yScale === "log" }}
      {actions}
    >
      {#snippet controls()}
        <PlotPlayback title={plot.title} {playback} />
      {/snippet}
      {#snippet footer()}
        <StatsSummaryTable
          legend={{
            columns: seriesLegendColumns(plot.unit),
            rows: legendRows,
            pending: plot.summaryPending ?? false,
            editor: plot.traceEditor ?? null,
            onToggle: (key) => {
              hiddenTraces = toggleTrace(hiddenTraces, key);
            },
          }}
        />
      {/snippet}
    </Scene3D>
  {:else}
    <CartesianPlot
      plotId={plot.key}
      badge="Trajectory"
      cartesian={frame}
      currentPosition={true}
      localViewport={true}
      colors={plot.colors}
      pointColors={plot.pointColors}
      legend={{ summaries: plot.summaries ?? [], pending: plot.summaryPending ?? false, editor: plot.traceEditor }}
      referenceBands={plot.referenceBands}
      referenceLines={plot.referenceLines}
      {actions}
      {resetKey}
      {series}
      stateDetail={plot.stateDetail}
      stateLabel={plot.stateLabel}
      style="line_points"
      timeAxis={false}
      title={plot.title}
      unit={plot.unit}
      windowS={plot.windowS}
      {viewportMode}
      xScale={plot.xScale}
      yScale={plot.yScale}
      xFormat={plot.xFormat}
      yFormat={plot.yFormat}
    >
      {#snippet controls()}
        <PlotPlayback title={plot.title} {playback} />
      {/snippet}
    </CartesianPlot>
  {/if}
</div>
