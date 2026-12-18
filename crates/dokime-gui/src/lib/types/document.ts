/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

import type { DataExpression, PlotReferenceBand, PlotReferenceLine, ValueFormat } from "@generated/host/model";
import type { NotificationFailure } from "../notification-details";
import type { Wire } from "../rpc/canonical";
import type { DocumentStatistic, JsonObject, Metadata, MetricPresentation, MetricState } from "../types";

import type {
  DocumentAxisScale,
  DocumentDownsampleTechnique,
  DocumentFftOptions,
  DocumentHistogramOptions,
  DocumentPlotAxisKind,
  DocumentPlotStyle,
  DocumentPlotType,
  DocumentSigmaInterval,
} from "./plot";

/* === Document Presentation Types === */

export type DocumentDataExpression = Wire<DataExpression>;

export type DocumentFilterOperator = "eq" | "ne" | "gt" | "gte" | "lt" | "lte" | "contains" | "exists";

export type DocumentFilter = {
  expression: DocumentDataExpression;
  operator: DocumentFilterOperator;
  value?: unknown;
};

export type DocumentCardRail = "main" | "right" | "left";

export type DocumentCardDensity = "compact" | "normal" | "spacious";

export type DocumentCardLayout = {
  col_span: {
    base: number;
    sm?: number | null;
    md?: number | null;
    lg?: number | null;
    xl?: number | null;
  };
  row_span: number;
  order: number;
  density: DocumentCardDensity;
  rail: DocumentCardRail;
};

export type DocumentViewMetric = {
  metric_id: string;
  label: string;
  value?: unknown;
  unit?: string | null;
  formatted: string;
  /** The complete value when `formatted` abbreviates it, for its title and copy. */
  exact?: string | null;
  presentation: MetricPresentation;
  state?: MetricState | null;
  aggregation?: DocumentStatistic | null;
  detail?: string | null;
};

export type DocumentViewMetricGroup = {
  group_id: string;
  title: string;
  metrics: DocumentViewMetric[];
};

export type DocumentColorScale = "thermal" | "viridis" | "cividis" | "inferno";

/** One plotted value; the plot owns x, the axes and the window. */
/** How a contour plot draws its bins: flat cells or bands, or a 3D surface or waterfall. */
export type DocumentContourRender = "cells" | "bands" | "surface" | "waterfall";

export type DocumentTrace = {
  y: DocumentDataExpression;
  /** Depth: a trajectory whose trace plots z draws in 3D. */
  z?: DocumentDataExpression | null;
  axis: "left" | "right";
  /** The value that colours each point, on `color_scale`. */
  color?: DocumentDataExpression | null;
  color_scale?: DocumentColorScale;
};

export type DocumentViewPlot = {
  arrangement?: "grouped" | "stacked" | null;
  pareto?: boolean;
  hole?: number | null;
  xy_interval?: "sigma" | null;
  plot_id: string;
  title: string;
  stream: string;
  plot_type: DocumentPlotType;
  reduction?: "mean" | "min" | "max" | "last" | "count" | null;
  render?: DocumentContourRender;
  grid?: import("./plot").GridDefinition | null;
  style: DocumentPlotStyle;
  x_scale: DocumentAxisScale;
  y_scale: DocumentAxisScale;
  fft: DocumentFftOptions;
  interval?: DocumentSigmaInterval | null;
  histogram?: DocumentHistogramOptions | null;
  y: string[];
  x_expression?: DocumentDataExpression | null;
  y_expressions?: DocumentDataExpression[];
  series_by_expression?: DocumentDataExpression | null;
  cell_expression?: DocumentDataExpression | null;
  facet_expression?: DocumentDataExpression | null;
  z_expression?: DocumentDataExpression | null;
  /** What colours each XY or trajectory point, by y expression; `null` leaves that trace uncoloured. */
  color_expressions?: (DocumentDataExpression | null)[];
  z_stream?: string | null;
  z_field?: string | null;
  x?: string | null;
  series_by?: string | null;
  unit?: string | null;
  description?: string | null;
  scale?: number | null;
  marker_record_types?: string[];
  filters?: DocumentFilter[];
  reference_lines?: Wire<PlotReferenceLine>[];
  reference_bands?: Wire<PlotReferenceBand>[];
  x_format?: Wire<ValueFormat> | null;
  y_format?: Wire<ValueFormat> | null;
  /** Absent for a payload written before the axis was declared on the wire. */
  x_axis?: DocumentPlotAxisKind | null;
  /** Displayed points; absent or `null` is the host default, `0` keeps every sample. */
  display_points?: number | null;
  /** Reduction technique; absent is the host default (`auto`). */
  downsample?: DocumentDownsampleTechnique | null;
  /** The traces shown: the viewer's saved traces, else the document's. */
  traces?: DocumentTrace[];
  /** The document's own traces, which Reset restores. */
  document_traces?: DocumentTrace[];
  /** The numeric values a viewer can add as traces; empty where the traces are fixed. */
  trace_choices?: DocumentDataExpression[];
};

/** Presentation-ready table row: cells are already formatted for display, so no
    renderer needs to know whether the row came off the wire or out of a report. */
export type DocumentViewTableRow = {
  row_id: string;
  cells: Record<string, string>;
};

export type DocumentViewCard = {
  loading?: boolean;
  refreshing?: boolean;
  failure?: NotificationFailure;
  card_id: string;
  kind:
    | "result"
    | "overview"
    | "table"
    | "traceability"
    | "telemetry_context"
    | "criteria"
    | "steps"
    | "plots"
    | "notes"
    | "records"
    | "health"
    | "artifacts"
    | "media";
  title: string;
  metadata?: {
    uuid?: string | null;
    created_at?: string | null;
    id?: string | null;
    identifier: string;
    label: string;
    description?: string | null;
    tags?: string[];
  };
  layout: DocumentCardLayout;
  region: "main" | "sidebar";
  groups: DocumentViewMetricGroup[];
  plots: DocumentViewPlot[];
  rows: DocumentViewTableRow[];
  show_report_outcome: boolean;
  max_items?: number | null;
  config: JsonObject;
};

export type DocumentViewCardPlacement = {
  type: "card";
  card_id: string;
  layout: DocumentCardLayout;
};

export type DocumentViewSectionNode = {
  type: "section";
  node_id: string;
  metadata: Metadata;
  /** The author starts this section closed; readers open and close every section. */
  collapsed?: boolean;
  unavailable?: string;
  loading?: boolean;
  refreshing?: boolean;
  children: DocumentViewNode[];
};

/** A borderless grid inside a section: its children fill columns of relative widths, then wrap. */
export type DocumentViewGridNode = {
  type: "grid";
  node_id: string;
  /** Relative column widths; empty stacks the children in one column. */
  widths: number[];
  /** The grid's own span in its section or parent grid. */
  layout: DocumentCardLayout;
  children: DocumentViewNode[];
};

export type DocumentViewNode = DocumentViewSectionNode | DocumentViewCardPlacement | DocumentViewGridNode;

export type DocumentViewLayout = {
  nodes: DocumentViewNode[];
};

export type DocumentViewSection = {
  loading?: boolean;
  metadata: Metadata;
  unavailable?: string;
  cards: DocumentViewCard[];
};

export type DocumentViewPayload = {
  document_id: string;
  metadata: Metadata;
  title: string;
  subtitle?: string | null;
  desktop_sidebar_min_px: number;
  desktop_sidebar_max_px: number;
  cards: DocumentViewCard[];
  layout: DocumentViewLayout;
};
