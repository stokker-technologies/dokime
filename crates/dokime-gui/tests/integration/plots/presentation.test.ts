// @vitest-environment happy-dom
/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { act, cleanup, fireEvent, render } from "@testing-library/svelte";
import { createRawSnippet, tick } from "svelte";
import type uPlot from "uplot";
import { onTestFinished, test, vi } from "vitest";

// Local Imports
import XyPlot from "@/plots/catalog/XyPlot.svelte";
import { xyTimeline } from "@/plots/catalog/xy-playback";
import { PLAYBACK_TICK_MS } from "@/plots/playback.svelte";
import TimeSeriesPlot from "@/plots/catalog/TimeSeriesPlot.svelte";
import PlotGroupGrid from "@/components/document/PlotGroupGrid.svelte";
import { documentPlotSpec } from "@/plots/grouping";
import type { DocumentReferenceLine, DocumentViewPlot, PlotCartesianFrame, PlotMarker, PlotPayload } from "@/lib/types";
import { failureOf } from "@/lib/notification-details";
import { NativeIntegerValue } from "@/lib/api/native-values";
import { emptyLivePlotState } from "@/plots/live-frames";
import PlotPlaceholder from "../../../src/plots/PlotPlaceholder.svelte";

/* === Re-Exports === */

/* === Constants === */

/*
 * uPlot draws once per microtask: `drawn` records the x range each draw shows,
 * "auto" for a fit to the data; `data` each frame it is given, `redraws` each
 * redraw's path and axis flags, `sizes` each resized width. `resizers` report
 * a new border-box width to each observed chart.
 */
const charts = vi.hoisted(() => ({
  options: [] as uPlot.Options[],
  instances: [] as uPlot[],
  drawn: [] as unknown[],
  data: [] as uPlot.AlignedData[],
  redraws: [] as [boolean, boolean][],
  sizes: [] as number[],
  resizers: new Map<Element, (width: number) => void>(),
}));

const descriptor = {
  plot_id: "position",
  title: "XY Position",
  stream: "readings",
  plot_type: "xy",
  x: "x",
  y: ["y"],
} as DocumentViewPlot;

const cartesian: PlotCartesianFrame = {
  mode: "faceted",
  series: [{ x: [1000, 1000.25, 1000.5], y: [1000, 1000.25, 1000.5] }],
  point_count: 3,
  signature: "position",
};

const payload: PlotPayload = {
  stream: "readings",
  x_key: "x",
  max_points: 100,
  generated_at: "2026-01-01T00:00:00Z",
  series: [{ key: "position", label: "Position", raw_points: 3, downsampled: false, points: [] }],
  cartesian,
};

/* === Types === */

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

function stubChartSize() {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ width: 600, height: 230 } as DOMRect);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      report: ResizeObserverCallback;
      constructor(report: ResizeObserverCallback) {
        this.report = report;
      }
      observe(target: Element) {
        const resize = (inlineSize: number) => {
          const entry = { target, borderBoxSize: [{ inlineSize, blockSize: 230 }] } as unknown as ResizeObserverEntry;
          this.report([entry], this as unknown as ResizeObserver);
        };
        charts.resizers.set(target, resize);
        queueMicrotask(() => resize(600));
      }
      unobserve() {}
      disconnect() {}
    },
  );
  onTestFinished(() => {
    cleanup();
    for (const list of [charts.options, charts.instances, charts.drawn, charts.data, charts.redraws, charts.sizes]) {
      list.length = 0;
    }
    charts.resizers.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
}

/* Animation frames run on fake timers, one every 16 ms. */
function useFrameTimers() {
  vi.useFakeTimers();
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => setTimeout(() => callback(0), 16) as unknown as number);
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation((handle) => clearTimeout(handle));
  onTestFinished(() => {
    vi.useRealTimers();
  });
}

const settingsAction = createRawSnippet(() => ({
  render: () => '<button type="button" aria-label="Plot Settings"></button>',
}));

vi.mock("uplot", () => ({
  default: class {
    static paths = {};
    status = 1;
    over = Object.defineProperties(document.createElement("div"), { clientWidth: { value: 600 }, clientHeight: { value: 230 } });
    select = { left: 0, top: 0, width: 0, height: 0 };
    series: uPlot.Series[];
    width: number;
    data: uPlot.AlignedData;
    pendingX: unknown;
    root: HTMLElement;
    constructor(options: uPlot.Options, data: uPlot.AlignedData, root: HTMLElement) {
      charts.options.push(options);
      charts.instances.push(this as unknown as uPlot);
      this.root = root;
      charts.data.push(data);
      this.series = options.series;
      this.width = options.width;
      this.data = data;
      this.draw("auto");
    }
    draw(x: unknown) {
      if (this.pendingX === undefined) {
        queueMicrotask(() => {
          charts.drawn.push(this.pendingX);
          this.pendingX = undefined;
        });
      }
      this.pendingX = x;
    }
    setSize({ width }: { width: number }) {
      this.width = width;
      charts.sizes.push(width);
    }
    redraw(rebuildPaths: boolean, recalcAxes: boolean) {
      charts.redraws.push([rebuildPaths, recalcAxes]);
    }
    posToVal(position: number) {
      return 1000 + position * 10;
    }
    setSeries(index: number, options: uPlot.Series) {
      Object.assign(this.series[index], options);
    }
    setData(data: uPlot.AlignedData, resetScales?: boolean) {
      this.data = data;
      charts.data.push(data);
      if (resetScales !== false) {
        this.draw("auto");
      }
    }
    setScale(key: string, range: { min: number; max: number }) {
      if (key === "x") {
        this.draw(range);
      }
    }
    destroy() {}
  },
}));

/* === Entry Point === */

test("XY Axes Keep Numeric Tick Spacing and Share Number Formatting", async () => {
  stubChartSize();
  const plot = documentPlotSpec({ plot: descriptor, payload });
  render(XyPlot, { plot });
  await act(() => vi.dynamicImportSettled());
  assert.equal(charts.options.length, 1);
  const options = charts.options[0];
  assert.equal(options.scales?.x.time, false);
  const [x, y] = options.axes ?? [];
  assert.ok(!Object.hasOwn(x, "space") || (typeof x.space === "number" && Number.isFinite(x.space) && x.space > 0));
  assert.ok(typeof x.values === "function");
  assert.ok(typeof y.values === "function");
  const splits = [1000, 1000.25, 1000.5];
  const labels = x.values({} as uPlot, splits, 0, 50, 0.01);
  assert.deepEqual(labels, ["1000", "1000.25", "1000.5"]);
  assert.deepEqual(labels, y.values({} as uPlot, splits, 1, 50, 0.01));
});

test("XY Frames With No Drawable Pairs Show an Empty State and Recover", async () => {
  stubChartSize();
  const { container: host, rerender } = render(XyPlot, { plot: documentPlotSpec({ plot: descriptor, payload: null }) });
  for (const mode of ["aligned", "faceted"] as const) {
    for (const series of [
      { x: [0, 1, 2], y: [null, null, null] },
      { x: [Number.NaN, Number.POSITIVE_INFINITY, 2], y: [1, 2, null] },
    ]) {
      const plot = documentPlotSpec({
        plot: descriptor,
        payload: { ...payload, cartesian: { mode, series: [series], point_count: 91, signature: `missing:${mode}` } },
      });
      await rerender({ plot });
      assert.ok(host.querySelector('[data-testid="plot-placeholder"]'));
      assert.equal(host.querySelector(".plot-card strong")?.textContent, descriptor.title);
      assert.equal(charts.options.length, 0);
      assert.ok(!host.textContent?.includes("91"));
    }
  }
  const plot = documentPlotSpec({ plot: descriptor, payload });
  await rerender({ plot });
  await act(() => vi.dynamicImportSettled());
  assert.equal(host.querySelector('[data-testid="plot-placeholder"]'), null);
  assert.equal(charts.options.length, 1);
});

test("XY Counts Only Finite Pairs Admitted by the Selected Scales", async () => {
  stubChartSize();
  const { container: host, rerender } = render(XyPlot, { plot: documentPlotSpec({ plot: descriptor, payload: null }) });
  for (const scale of ["linear", "log"] as const) {
    const plot = documentPlotSpec({
      plot: { ...descriptor, x_scale: scale, y_scale: scale },
      payload: {
        ...payload,
        cartesian: {
          mode: "faceted",
          series: [{ x: [-1, 0, 1, 2, 3, Number.NaN], y: [2, 1, -1, 1, null, 1] }],
          point_count: 91,
          signature: scale,
        },
      },
    });
    await rerender({ plot });
    const count = host.querySelector(".plot-card span.text-xs")?.textContent?.trim().split(" ")[0];
    assert.equal(Number(count), scale === "linear" ? 4 : 1);
  }
});

test("XY Playback Draws the Path up to the Selected Instant and Latest Follows Live Revisions", async () => {
  stubChartSize();
  vi.useFakeTimers();
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => setTimeout(() => callback(0), 16) as unknown as number);
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation((handle) => clearTimeout(handle));
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  onTestFinished(() => {
    vi.useRealTimers();
  });
  const instant = (second: number) => `2026-01-01T00:00:0${second}Z`;
  const revision = (count: number) => {
    const rows = Array.from({ length: count }, (_, row) => row + 1);
    return documentPlotSpec({
      plot: descriptor,
      payload: {
        ...payload,
        cartesian: {
          mode: "faceted",
          series: [{ x: rows, y: rows.map((row) => row * 10), instants: rows.map(instant) }],
          point_count: count,
          signature: `revision-${count}`,
        },
      },
    });
  };
  const { container: host, getAllByRole, getByRole, rerender } = render(XyPlot, { plot: revision(3) });
  await act(() => vi.dynamicImportSettled());
  const selected = () => host.querySelector("[data-playback-instant]")?.getAttribute("data-playback-instant");
  const drawn = () => (charts.data.at(-1) as unknown as [null, [number[], number[]]])[1][0];
  const wait = async (milliseconds: number) => {
    await vi.advanceTimersByTimeAsync(milliseconds);
    await tick();
  };

  // Latest Follows Each Live Revision to Its Newest Instant.
  await rerender({ plot: revision(4) });
  assert.equal(selected(), instant(4));
  assert.deepEqual(drawn(), [1, 2, 3, 4]);

  // The Slider Holds an Earlier Instant: the Path Ends There, at the Highlighted Point, While Revisions Arrive.
  await fireEvent.keyDown(getByRole("slider"), { key: "ArrowLeft" });
  await rerender({ plot: revision(5) });
  assert.equal(selected(), instant(3));
  assert.deepEqual(drawn(), [1, 2, 3]);
  vi.stubGlobal(
    "Path2D",
    class {
      moveTo() {}
      lineTo() {}
      arc() {}
    },
  );
  const canvas = { save() {}, restore() {}, beginPath() {}, rect() {}, clip() {}, fill() {}, stroke() {}, arc(_x: number, _y: number) {} };
  const highlight = vi.spyOn(canvas, "arc");
  const paths = charts.options[0].series[1].paths as (plot: uPlot, seriesIdx: number) => null;
  paths(
    {
      data: charts.data.at(-1),
      ctx: canvas,
      bbox: { left: 0, top: 0, width: 100, height: 100 },
      valToPos: (value: number) => value,
    } as unknown as uPlot,
    1,
  );
  assert.deepEqual(
    highlight.mock.calls.map(([x, y]) => [x, y]),
    [[3, 30]],
  );

  // At the Default 1× Play Moves One Second of Samples per Second and Stops at the Held Frame's End.
  await fireEvent.click(getByRole("button", { name: "Play" }));
  await wait(1_000 - PLAYBACK_TICK_MS);
  assert.equal(selected(), instant(3));
  await wait(PLAYBACK_TICK_MS);
  assert.equal(selected(), instant(4));
  assert.equal((getByRole("button", { name: "Pause" }) as HTMLButtonElement).disabled, true);

  // At 10× Replay Restarts From the First Instant and Moves One Second of Samples per Tick.
  const speed = getByRole("combobox", { name: "XY Position Playback Speed" });
  assert.equal(speed.textContent?.trim(), "1×");
  await fireEvent.keyDown(speed, { key: "ArrowDown" });
  await tick();
  assert.deepEqual(
    getAllByRole("option").map((option) => option.textContent?.trim()),
    ["1×", "2×", "5×", "10×", "60×", "600×"],
  );
  await fireEvent.pointerUp(getByRole("option", { name: "10×" }));
  assert.equal(speed.textContent?.trim(), "10×");
  await fireEvent.click(getByRole("button", { name: "Replay" }));
  assert.equal(selected(), instant(1));
  assert.deepEqual(drawn(), [1]);
  await wait(PLAYBACK_TICK_MS);
  assert.equal(selected(), instant(2));
  assert.deepEqual(drawn(), [1, 2]);
  await wait(PLAYBACK_TICK_MS);
  assert.equal(selected(), instant(3));

  await fireEvent.click(getByRole("button", { name: "Latest" }));
  assert.equal(selected(), instant(5));
  assert.deepEqual(drawn(), [1, 2, 3, 4, 5]);
  assert.equal(charts.options.length, 1);
  assert.equal(fetch.mock.calls.length, 0);

  // Rows Out of Source-Time Order Still End at the Selected Instant's Sample.
  const unordered = xyTimeline({ ...cartesian, series: [{ ...cartesian.series[0], instants: [instant(1), instant(3), instant(2)] }] });
  assert.deepEqual(unordered.instants, [1, 2, 3].map(instant));
  assert.deepEqual(unordered.until(instant(2))?.series[0].x, [1000, 1000.5]);

  // A Cut Keeps Each Point's Colour Value Beside Its Coordinates.
  const colored = xyTimeline({
    ...cartesian,
    series: [{ ...cartesian.series[0], instants: [instant(1), instant(3), instant(2)], color: [10, 30, 20] }],
  });
  assert.deepEqual(colored.until(instant(2))?.series[0].color, [10, 20]);
});

test("Document Plot Titles Remain in Their Cards Through Loading, Empty and Failure States", () => {
  onTestFinished(cleanup);
  for (const plot_type of ["xy", "time_series"] as const) {
    const plot = { ...descriptor, plot_type };
    for (const status of ["loading", "live", "error"] as const) {
      const state = {
        ...emptyLivePlotState(),
        status,
        ...(status === "live"
          ? {
              payload: {
                ...payload,
                cartesian: { mode: "faceted" as const, signature: "empty", point_count: 0, series: [{ x: [], y: [] }] },
              },
            }
          : {}),
        ...(status === "error" ? { failure: failureOf(new Error("Reload the plot."), "Plot Refresh Failed") } : {}),
      };
      const { container: host } = render(PlotGroupGrid, {
        documentPlots: [plot],
        liveStates: new Map([["position", state]]),
        showGroupHeaders: false,
        title: plot.title,
        viewportMode: "fit",
      });
      const title = host.querySelector(".plot-card strong");
      assert.equal(title?.textContent, plot.title);
      assert.ok(!title?.classList.contains("sr-only"));
      assert.ok(status === "error" ? host.querySelector('[role="alert"]') : host.querySelector('[data-testid="plot-placeholder"]'));
    }
  }
});

test("Plot Placeholder Failures Retain Their Title and Settings Action", () => {
  onTestFinished(cleanup);
  const { container: host } = render(PlotPlaceholder, {
    title: descriptor.title,
    label: "Stream Error",
    detail: "Reload the plot.",
    tone: "error",
    actions: settingsAction,
  });
  assert.equal(host.querySelector(".plot-card strong")?.textContent, descriptor.title);
  assert.ok(host.querySelector(".plot-card button[aria-label]"));
  assert.ok(host.querySelector('.plot-card [role="alert"]'));
});

test("Live and Frozen Plots Keep All Traces in One Card Below the Description", async () => {
  stubChartSize();
  const series = Array.from({ length: 12 }, (_, index) => ({
    key: `trace-${index}`,
    label: `Trace ${index + 1}`,
    raw_points: 3,
    downsampled: false,
    points: [],
  }));
  const plot = documentPlotSpec({
    plot: { ...descriptor, plot_type: "time_series", description: "Signal over the shown window." },
    payload: {
      ...payload,
      series,
      cartesian: { ...cartesian, point_count: 36, series: series.map(() => cartesian.series[0]) },
      summaries: series.map((trace) => ({ series_id: trace.key, count: 3, min: 1000, max: 1000.5, mean: 1000.25 })),
    },
  });
  for (const viewportMode of ["live", "fit"] as const) {
    const { container: host } = render(TimeSeriesPlot, { plot, viewportMode, actions: settingsAction });
    const card = host.querySelector("article.plot-card") as HTMLElement;
    assert.equal(host.querySelectorAll("article").length, 1);
    assert.ok(card.classList.contains("border"));
    const [header, chart, description, statistics] = Array.from(card.children);
    assert.ok(header.querySelector('button[aria-label="Plot Settings"]'));
    assert.ok(header.querySelector("button[aria-pressed]"));
    assert.ok(chart.querySelector(".min-h-60"));
    assert.equal(description.tagName, "P");
    assert.equal(description.textContent, plot.description);
    const table = statistics.querySelector('table[aria-label="Trace Statistics"]') as HTMLTableElement;
    assert.equal(table.querySelectorAll("tbody tr").length, 12);
    assert.equal(card.querySelectorAll('[data-slot="data-table"], input, select, tfoot').length, 0);
    assert.equal(statistics.querySelectorAll("h1, h2, h3, h4, h5, h6, .border").length, 0);
    const toggle = table.querySelector("tbody button") as HTMLButtonElement;
    await fireEvent.click(toggle);
    assert.equal(toggle.getAttribute("aria-pressed"), "false");
    assert.ok(toggle.querySelector('[data-trace-hidden="true"]'));
    await fireEvent.click(toggle);
    assert.equal(toggle.getAttribute("aria-pressed"), "true");
    assert.equal(table.querySelectorAll("tbody tr").length, 12);
  }
});

test("Live Revisions Redraw One Chart Only Inside the Selected Window", async () => {
  stubChartSize();
  useFrameTimers();
  const revision = (latest: number) =>
    documentPlotSpec({
      plot: { ...descriptor, plot_type: "time_series" },
      payload: {
        ...payload,
        window_s: 60,
        cartesian: {
          mode: "aligned",
          series: [{ x: [latest - 90, latest - 30, latest], y: [1, 2, 3] }],
          point_count: 3,
          signature: `${latest}`,
        },
      },
    });
  const { rerender } = render(TimeSeriesPlot, { plot: revision(1000), viewportMode: "live" });
  await act(() => vi.dynamicImportSettled());
  for (const latest of [1001, 1002]) {
    await rerender({ plot: revision(latest) });
    await vi.advanceTimersByTimeAsync(16);
  }
  assert.equal(charts.options.length, 1);
  assert.deepEqual(
    charts.drawn,
    [1000, 1001, 1002].map((latest) => ({ min: latest - 60, max: latest })),
  );
});

test("Live Revisions Restyle One Chart as References, Point Density and Host Reduction Change", async () => {
  stubChartSize();
  useFrameTimers();
  const limit = (value: number): DocumentReferenceLine[] => [{ label: "Limit", color: "red", value }];
  const revision = (count: number, downsampled: boolean, referenceLines: DocumentReferenceLine[], markers: PlotMarker[] = []) => {
    const x = Array.from({ length: count }, (_, index) => 1000 + index);
    const plot = documentPlotSpec({
      plot: { ...descriptor, plot_type: "time_series", style: "line_points" },
      payload: {
        ...payload,
        series: [{ ...payload.series[0], downsampled }],
        cartesian: { mode: "aligned", series: [{ x, y: x.map((value) => value % 7) }], point_count: count, signature: `${count}` },
      },
    });
    return { ...plot, referenceLines, markers };
  };
  const { rerender } = render(TimeSeriesPlot, { plot: revision(3, false, limit(5)), viewportMode: "live" });
  await act(() => vi.dynamicImportSettled());
  await vi.advanceTimersByTimeAsync(16);
  const [options] = charts.options;
  const trace = options.series[1];
  const points = trace.points as uPlot.Series.Points;
  const showPoints = points.show as () => boolean;
  const sparseSize = points.size ?? 0;
  const yRange = options.scales?.y?.range as (plot: uPlot, min: number, max: number, key: string) => uPlot.Range.MinMax;
  assert.equal(trace.spanGaps, false);
  assert.equal(showPoints(), true);

  // Crossing 600 Points in a Reduced Frame With a New Limit Restyles the Same Chart in Its Own Commit
  await rerender({ plot: revision(700, true, limit(50)) });
  await vi.advanceTimersByTimeAsync(16);
  assert.equal(charts.options.length, 1);
  assert.equal(trace.spanGaps, true, "a reduced frame spans the holes its reduction left");
  assert.equal(showPoints(), false, "dense line points keep only isolated marks");
  assert.ok((points.size ?? 0) < sparseSize);
  assert.ok((yRange({} as uPlot, 0, 6, "y")[1] ?? 0) > 50, "the new limit widens the y range");
  assert.deepEqual(charts.redraws, [], "the revision's own commit re-ranges y and draws the overlays");

  // A Full Frame Draws Its Gaps Again
  await rerender({ plot: revision(701, false, limit(50)) });
  await vi.advanceTimersByTimeAsync(16);
  assert.equal(trace.spanGaps, false);

  // A Changed Limit Alone Re-Ranges y Over the Same Data
  const frames = charts.data.length;
  await rerender({ plot: revision(701, false, limit(80)) });
  await vi.advanceTimersByTimeAsync(16);
  assert.deepEqual(charts.redraws, [[true, false]]);

  // A Marker Alone Redraws Over the Drawn Paths
  const marker = { x: 1200, label: "Note", record_type: "note", color: "" } as PlotMarker;
  await rerender({ plot: revision(701, false, limit(80), [marker]) });
  await vi.advanceTimersByTimeAsync(16);
  assert.deepEqual(charts.redraws.at(-1), [false, false]);

  // Rebuilt Overlay Arrays With Equal Values Redraw Nothing
  await rerender({ plot: revision(701, false, limit(80), [{ ...marker }]) });
  await vi.advanceTimersByTimeAsync(16);
  assert.equal(charts.redraws.length, 2);
  assert.equal(charts.data.length, frames, "overlay changes never re-feed the data");
  assert.equal(charts.options.length, 1, "no revision recreates the chart");
});

test("A Zoom Held Through Live Revisions Keeps Every Retained Sample Until a Double Click Follows Again", async () => {
  stubChartSize();
  useFrameTimers();
  const revision = (count: number) => {
    const x = Array.from({ length: count }, (_, index) => 1000 + index);
    return documentPlotSpec({
      plot: { ...descriptor, plot_type: "time_series" },
      payload: {
        ...payload,
        series: [{ ...payload.series[0], downsampled: true }],
        cartesian: { mode: "aligned", series: [{ x, y: x.map((value) => Math.sin(value)) }], point_count: count, signature: `${count}` },
      },
    });
  };
  const { rerender } = render(TimeSeriesPlot, { plot: revision(10_000), viewportMode: "live" });
  await act(() => vi.dynamicImportSettled());
  await vi.advanceTimersByTimeAsync(16);
  const [options] = charts.options;
  const [plot] = charts.instances;

  // A Dragged Box Holds Its x Range
  Object.assign(plot.select, { left: 150, top: 0, width: 300, height: 230 });
  for (const hook of [options.hooks?.setSelect ?? []].flat()) {
    hook?.(plot);
  }
  const held = { min: 2500, max: 5500 };

  // A Live Revision Keeps the Zoom and Hands uPlot Every Retained Sample to Decimate Itself
  const next = revision(12_000);
  await rerender({ plot: next });
  await vi.advanceTimersByTimeAsync(16);
  assert.deepEqual(charts.drawn.at(-1), held);
  assert.deepEqual(charts.data.at(-1)?.[0], next.cartesian?.series[0].x);

  // A Resize Only Sizes the Chart: uPlot Redraws Its Paths at the New Width
  const frames = charts.data.length;
  charts.resizers.get((plot as unknown as { root: HTMLElement }).root)?.(900);
  await vi.advanceTimersByTimeAsync(16);
  assert.deepEqual(charts.sizes, [900]);
  assert.equal(charts.data.length, frames);

  // A Double Click Over the Plot Follows the Run Again
  const target = plot.over;
  const handler = vi.fn(() => null);
  const dblclick = options.cursor?.bind?.dblclick?.(plot, target, handler);
  dblclick?.({ button: 0, target } as unknown as MouseEvent);
  await vi.advanceTimersByTimeAsync(16);
  assert.equal(handler.mock.calls.length, 1);
  assert.deepEqual(charts.drawn.at(-1), { min: 1000, max: 12_999 });
  assert.equal(charts.options.length, 1);
});

test("Live and Frozen Histograms Keep Every Statistic in One Plain Table Inside Their Card", async () => {
  stubChartSize();
  vi.stubGlobal("IntersectionObserver", undefined);
  const exact = new NativeIntegerValue(1152921504606847975n, true);
  for (const count of [1, 12]) {
    const series = Array.from({ length: count }, (_, index) => ({
      key: `metric-${index + 1}`,
      label: `Metric ${index + 1}`,
      raw_points: 42,
      downsampled: false,
      points: [],
    }));
    const plot = { ...descriptor, plot_type: "histogram", unit: "V", description: "Recorded distribution." } as DocumentViewPlot;
    const state = {
      ...emptyLivePlotState(),
      status: "live" as const,
      payload: {
        ...payload,
        series,
        analysis: {
          kind: "histogram" as const,
          series: series.map((item, index) => ({
            key: item.key,
            count: 42,
            bins: [{ lower: 11, upper: 14, count: 42 }],
            statistics: index === count - 1 && count > 1 ? undefined : { mean: exact, median: 12, std: 0.25, rms: 12.6, min: 11, max: 14 },
          })),
        },
      },
    };
    for (const viewportMode of ["live", "fit"] as const) {
      const { container: host } = render(PlotGroupGrid, {
        title: "Distributions",
        documentPlots: [plot],
        liveStates: new Map([[plot.plot_id, state]]),
        viewportMode,
      });
      const card = host.querySelector("article.plot-card") as HTMLElement;
      assert.ok(card.classList.contains("border"));
      const table = card.querySelector('table[aria-label="Histogram Statistics"]') as HTMLTableElement;
      assert.equal(host.querySelectorAll("article").length, 1);
      assert.equal(host.querySelectorAll("table").length, 1);
      assert.equal(table.querySelectorAll("tbody tr").length, count);
      assert.equal(card.querySelectorAll('[data-slot="data-table"], input, select, tfoot, dl, section.rounded-lg').length, 0);
      assert.equal(card.children[card.children.length - 2].textContent, plot.description);
      assert.deepEqual(
        [...table.querySelectorAll("thead th")].map((cell) => cell.textContent),
        ["Metric", "Count", "Min [V]", "Max [V]", "Mean [V]", "Median [V]", "Std [V]", "Rms [V]"],
      );
      assert.deepEqual(
        [...table.querySelectorAll("tbody tr:first-child td")].map((cell) => cell.textContent),
        [count === 1 ? plot.title : "Metric 1", "42", "11.00", "14.00", "1.15292e+18", "12.00", "0.25", "12.60"],
      );
      assert.equal(table.querySelector('tbody [data-exact-value="1152921504606847975"]')?.getAttribute("title"), exact.decimal);
      if (count > 1) {
        assert.deepEqual(
          [...table.querySelectorAll("tbody tr:last-child td")].map((cell) => cell.textContent),
          ["Metric 12", "42", "-", "-", "-", "-", "-", "-"],
        );
      }
    }
    // A Histogram Whose Refresh Fails Keeps Its Last Frame With a Stale Marker While Its Watch Retries.
    const failure = failureOf(new Error("Operation Deadline Expired"), "Plot Stream Failed");
    const stale = { ...state, status: "reconnecting" as const, error: failure.message, failure };
    const { container: host } = render(PlotGroupGrid, {
      title: "Distributions",
      documentPlots: [plot],
      liveStates: new Map([[plot.plot_id, stale]]),
      viewportMode: "live",
    });
    assert.equal(host.querySelectorAll('table[aria-label="Histogram Statistics"] tbody tr').length, count);
    assert.equal(host.querySelector('[role="alert"]'), null);
    assert.equal(host.querySelector("[data-plot-stale]")?.textContent?.trim(), "Stale · Retrying");
  }
});
