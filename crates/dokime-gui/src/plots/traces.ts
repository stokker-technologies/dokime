// Dokime — SPDX-License-Identifier: Apache-2.0
import type { DocumentDataExpression, DocumentTrace, DocumentViewPlot } from "../lib/types";
import { expressionSource } from "./expression";

/** What a trace table needs to let a viewer choose the plotted values. */
export type TraceEditor = {
  traces: DocumentTrace[];
  /** The stream columns a trace can plot, by column name. */
  choices: { value: string; label: string }[];
  /** Whether the shown traces differ from the document's own. */
  resettable: boolean;
  /** Saves the viewer's traces; `null` restores the document's. */
  onChange: (traces: DocumentTrace[] | null) => Promise<void>;
  /** Builds the trace that Add Trace appends, or `null` when every column is shown. */
  added: () => DocumentTrace | null;
};

/** The stream column a trace plots, through any aggregate or transform. */
export function traceField(expression: DocumentDataExpression): string | null {
  const source = expressionSource(expression).kind;
  return source.case === "stream" ? source.value.field : null;
}

/** The plot as it reads with `traces` shown in place of its own. */
export function withTraces(plot: DocumentViewPlot, traces: DocumentTrace[]): DocumentViewPlot {
  return {
    ...plot,
    traces,
    y: traces.map((trace) => traceField(trace.y)).filter((field) => field !== null),
    y_expressions: traces.map((trace) => trace.y),
    color_expression: traces.find((trace) => trace.color)?.color ?? null,
  };
}

/** `trace` reading `field` instead, keeping its aggregate, transforms and axis. */
export function retargetedTrace(trace: DocumentTrace, field: string): DocumentTrace {
  return { ...trace, y: retargeted(trace.y, field) };
}

/** A copy of the last trace on the first choice no trace plots yet, or `null` when every choice is shown. */
export function addedTrace(traces: readonly DocumentTrace[], choices: readonly DocumentDataExpression[]): DocumentTrace | null {
  const shown = new Set(traces.map((trace) => traceField(trace.y)));
  const field = choices.map(traceField).find((choice) => choice !== null && !shown.has(choice));
  const last = traces.at(-1);
  if (!field) {
    return null;
  }
  return last
    ? retargetedTrace(last, field)
    : { y: choices.find((choice) => traceField(choice) === field) as DocumentDataExpression, axis: "left" };
}

/** Whether two trace lists plot the same values on the same axes. */
export function sameTraces(left: readonly DocumentTrace[], right: readonly DocumentTrace[]): boolean {
  return (
    left.length === right.length &&
    left.every((trace, index) => trace.axis === right[index].axis && traceField(trace.y) === traceField(right[index].y))
  );
}

function retargeted(expression: DocumentDataExpression, field: string): DocumentDataExpression {
  const kind = expression.kind;
  if (kind.case === "stream") {
    return { ...expression, label: "", kind: { case: "stream", value: { ...kind.value, field } } };
  }
  if ((kind.case === "aggregate" || kind.case === "transform") && kind.value.input) {
    const value = { ...kind.value, input: retargeted(kind.value.input, field) };
    return { ...expression, label: "", kind: { ...kind, value } } as DocumentDataExpression;
  }
  return expression;
}
