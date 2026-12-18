/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === External Imports === */

import type uPlot from "uplot";

/* === Local Imports === */

import type { DocumentAxisScale, DocumentReferenceBand, DocumentReferenceLine, PlotCartesianFrame, PlotSeries } from "../lib/types";
import { isNumber } from "../lib/utils";
import { xValue } from "./axis";
import type { HeldViewport } from "./viewport";

/* === Constants === */

const MAX_RENDERED_SERIES = 48;
const DATA_RANGE_PADDING = 0.08;
const REFERENCE_RANGE_PADDING = 0.15;

/* === Types === */

export type IntervalRange = {
  x: number;
  low: number;
  high: number;
};

type ChartFrame = {
  data: uPlot.AlignedData;
  mode: PlotCartesianFrame["mode"];
  pointCount: number;
  signature: string;
};

export type PlotViewportRange = {
  min: number;
  max: number;
};

/* === Functions === */

/** The frame for `seriesCount` declared series, cut to the same leading series `limitRenderedSeries` keeps. */
export function usableCartesianFrame(cartesian: PlotCartesianFrame | null | undefined, seriesCount: number): PlotCartesianFrame | null {
  if (!cartesian || !Array.isArray(cartesian.series)) {
    return null;
  }
  if (cartesian.series.length !== seriesCount || !cartesian.series.every((series) => series.x.length === series.y.length)) {
    return null;
  }
  return seriesCount > MAX_RENDERED_SERIES ? { ...cartesian, series: cartesian.series.slice(0, MAX_RENDERED_SERIES) } : cartesian;
}

export function chartFrameFromCartesian(cartesian: PlotCartesianFrame, xScale: DocumentAxisScale, yScale: DocumentAxisScale): ChartFrame {
  let pointCount = 0;
  for (const series of cartesian.series) {
    for (let index = 0; index < series.x.length; index += 1) {
      const x = series.x[index];
      const y = series.y[index];
      const finitePair = Number.isFinite(x) && isNumber(y);
      const withinScales = (xScale !== "log" || x > 0) && (yScale !== "log" || (y !== null && y > 0));
      if (finitePair && withinScales) {
        pointCount += 1;
      }
    }
  }
  return {
    data:
      cartesian.mode === "faceted"
        ? ([null, ...cartesian.series.map((series) => [series.x, series.y])] as unknown as uPlot.AlignedData)
        : ([cartesian.series[0]?.x ?? [], ...cartesian.series.map((series) => series.y)] as uPlot.AlignedData),
    mode: cartesian.mode,
    pointCount,
    signature: cartesian.signature,
  };
}

export function liveCartesianXRange(
  cartesian: PlotCartesianFrame | null | undefined,
  windowS: number | null | undefined,
): PlotViewportRange | null {
  // A loop, not a spread: a retained frame can exceed the engine's argument limit.
  let earliest = Number.POSITIVE_INFINITY;
  let latest = Number.NEGATIVE_INFINITY;
  for (const series of cartesian?.series ?? []) {
    // An Aligned Frame's Shared Time Column Ascends, So Its Ends Bound It Whatever Its Length.
    const values = cartesian?.mode === "aligned" && series.x.length > 2 ? [series.x[0], series.x[series.x.length - 1]] : series.x;
    for (const value of values) {
      if (!Number.isFinite(value)) {
        continue;
      }
      if (value < earliest) {
        earliest = value;
      }
      if (value > latest) {
        latest = value;
      }
    }
  }
  if (!Number.isFinite(latest) || !Number.isFinite(earliest)) {
    return null;
  }

  if (typeof windowS === "number" && Number.isFinite(windowS) && windowS > 0) {
    const fixedMax = earliest + windowS;
    if (latest <= fixedMax) {
      return { min: earliest, max: fixedMax };
    }
    return { min: latest - windowS, max: latest };
  }

  if (earliest === latest) {
    return null;
  }

  return { min: earliest, max: latest };
}

/**
 * The x window a live run follows, or `null` where the axis fits its data.
 *
 * Only a time axis follows: the live window is seconds, and applied to a
 * position axis it would pin an xy plot to a span its own data decides. The
 * span is also required to be wider than float noise around its bounds; an
 * explicit range one ulp wide gives uPlot an increment its tick loop cannot
 * advance by, and that loop pushes splits until the array overflows.
 */
export function liveXWindow(range: PlotViewportRange | null, xScale: DocumentAxisScale, timeAxis: boolean): PlotViewportRange | null {
  if (!timeAxis || !range || !isUsableSpan(range.min, range.max) || (xScale === "log" && range.min <= 0)) {
    return null;
  }
  return range;
}

/**
 * Applies a frame and its viewport in one uPlot commit, so no draw shows the
 * frame at its auto-fitted x range: a held axis stays pinned, an unheld x
 * follows the `live` window or else fits the data, and an unheld y keeps
 * ranging with the data.
 */
export function applyFrame(plot: uPlot, data: uPlot.AlignedData, held: HeldViewport | null, live: PlotViewportRange | null): void {
  const x = held?.x ?? live;
  plot.setData(data, !x);
  if (x) {
    plot.setScale("x", x);
  }
  if (held?.y) {
    plot.setScale("y", held.y);
  }
}

/** Whether `[min, max]` is finite and wider than float noise around its bounds. */
function isUsableSpan(min: number, max: number): boolean {
  if (!Number.isFinite(min) || !Number.isFinite(max)) {
    return false;
  }
  const scale = Math.max(Math.abs(min), Math.abs(max), Number.MIN_VALUE);
  return max - min > scale * 1e-9;
}

export function intervalRangeData(series: PlotSeries[], scales: { xScale: DocumentAxisScale; yScale: DocumentAxisScale }): IntervalRange[] {
  return series.flatMap((item) =>
    item.points
      .map((point, index) => {
        const x = xValue(point.x, index);
        if (
          !Number.isFinite(x) ||
          !isNumber(point.low) ||
          !isNumber(point.high) ||
          (scales.xScale === "log" && x <= 0) ||
          (scales.yScale === "log" && (point.low <= 0 || point.high <= 0))
        ) {
          return null;
        }
        return {
          x,
          low: Math.min(point.low, point.high),
          high: Math.max(point.low, point.high),
        };
      })
      .filter((range): range is IntervalRange => range !== null),
  );
}

/** The leading series in declared order, up to the render limit. */
export function limitRenderedSeries(series: PlotSeries[]): PlotSeries[] {
  return series.length > MAX_RENDERED_SERIES ? series.slice(0, MAX_RENDERED_SERIES) : series;
}

export function referenceYValues(lines: DocumentReferenceLine[], bands: DocumentReferenceBand[], yScale: DocumentAxisScale): number[] {
  const values = [...lines.map((line) => line.value), ...bands.flatMap((band) => [band.min, band.max])].filter(isNumber);
  return yScale === "log" ? values.filter((value) => value > 0) : values;
}

/** uPlot's Linear Faceted X Range Can Collapse To One Coordinate. */
export function linearXRange(min: number | null, max: number | null): [number | null, number | null] {
  if (min === null || max === null) {
    return [null, null];
  }
  const precision = Math.max(Math.abs(min), Math.abs(max)) * Number.EPSILON;
  if (max - min <= 8 * precision) {
    const padding = Math.max(32 * precision, 1);
    return finiteRange(min - padding, max + padding);
  }
  return finiteRange(min, max);
}

export function paddedYRange(
  dataMin: number,
  dataMax: number,
  referenceValues: number[],
  yScale: DocumentAxisScale,
): [number | null, number | null] {
  if (!Number.isFinite(dataMin) || !Number.isFinite(dataMax)) {
    return [null, null];
  }
  const values = [dataMin, dataMax, ...referenceValues].filter(isNumber);
  const usable = yScale === "log" ? values.filter((value) => value > 0) : values;
  if (!usable.length) {
    return [null, null];
  }
  let min = Math.min(...usable);
  let max = Math.max(...usable);
  if (!isUsableSpan(min, max)) {
    if (yScale === "log") {
      const low = Math.max(Number.MIN_VALUE, min / 1.1);
      const high = max * 1.1;
      return finiteRange(low, high);
    }
    const pad = Math.max(Math.abs(min) * 0.1, 1);
    return finiteRange(min - pad, max + pad);
  }
  if (yScale === "log") {
    return finiteRange(min, max);
  }
  const pad = (max - min) * (referenceValues.length ? REFERENCE_RANGE_PADDING : DATA_RANGE_PADDING);
  min -= pad;
  max += pad;
  return finiteRange(min, max);
}

function finiteRange(min: number, max: number): [number | null, number | null] {
  if (!Number.isFinite(min) || !Number.isFinite(max) || min >= max) {
    return [null, null];
  }
  return [min, max];
}
