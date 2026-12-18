/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Plot Traces
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { Aggregate, ArithmeticOperator } from "@generated/host/model";
import { test } from "vitest";

// Local Imports
import type { DocumentDataExpression, DocumentTrace } from "@/lib/types";
import { addedTrace, deepenedTrace, recoloredTrace, retargetedTrace, sameTraces, traceField, withTraces } from "@/plots/traces";
import { documentPlot } from "@/lib/document-presentation";

/* === Constants === */

const column = (field: string): DocumentDataExpression => ({ label: "", kind: { case: "stream", value: { identifier: "power", field } } });

/* === Tests === */

test("Add Trace copies the last trace onto the next column no trace plots", () => {
  const mean: DocumentTrace = {
    y: {
      label: "Mean Voltage",
      kind: { case: "aggregate", value: { input: column("voltage"), kind: Aggregate.MEAN, percentile: 0 } },
    },
    axis: "right",
  };
  const added = addedTrace([mean], [column("voltage"), column("current"), column("power")]);
  assert.ok(added);
  assert.equal(traceField(added.y), "current");
  assert.equal(added.axis, "right");
  assert.equal(added.y.label, "");
  assert.equal(added.y.kind.case, "aggregate");
  assert.equal(addedTrace([mean, retargetedTrace(mean, "current")], [column("voltage"), column("current")]), null);
});

test("Shown traces drive the plotted columns and compare by column and axis", () => {
  const plot = documentPlot({ plot_id: "power", plot_type: "time_series", y_expressions: [column("voltage")] });
  const traces: DocumentTrace[] = [
    { y: column("voltage"), axis: "left" },
    { y: column("current"), axis: "right" },
  ];
  const shown = withTraces(plot, traces);
  assert.deepEqual(shown.y, ["voltage", "current"]);
  assert.deepEqual(shown.y_expressions, [column("voltage"), column("current")]);
  assert.ok(
    sameTraces(traces, [
      { y: column("voltage"), axis: "left" },
      { y: { ...column("current"), label: "Amps" }, axis: "right" },
    ]),
  );
  assert.ok(
    !sameTraces(traces, [
      { y: column("voltage"), axis: "left" },
      { y: column("current"), axis: "left" },
    ]),
  );
});

test("Shown traces carry each trace's colour expression the request reads", () => {
  const plot = documentPlot({ plot_id: "path", plot_type: "xy", y_expressions: [column("north")] });
  const north: DocumentTrace = { y: column("north"), axis: "left" };
  const shown = withTraces(plot, [north, { y: column("east"), axis: "left", color: column("temperature"), color_scale: "inferno" }]);
  assert.deepEqual(shown.color_expressions, [null, column("temperature")]);
  assert.deepEqual(withTraces(plot, [north]).color_expressions, []);
});

test("Recolouring reads a column of the trace's own stream and counts as a change", () => {
  const north: DocumentTrace = { y: column("north"), axis: "left" };
  const colored = recoloredTrace(north, "temperature");
  assert.deepEqual(colored.color, column("temperature"));
  assert.equal(recoloredTrace(colored, null).color, null);
  assert.ok(!sameTraces([north], [colored]));
  assert.ok(!sameTraces([colored], [{ ...colored, color_scale: "viridis" }]));
  assert.ok(sameTraces([colored], [{ ...colored, color_scale: "thermal" }]));
});

test("Depth Reads a Column of the Trace's Own Stream and Drawing Flat Clears It", () => {
  const trace: DocumentTrace = { y: column("north"), axis: "left" };
  const deep = deepenedTrace(trace, "altitude");
  assert.equal(deep.z ? traceField(deep.z) : null, "altitude");
  assert.equal(deepenedTrace(deep, null).z, null);
  assert.ok(!sameTraces([trace], [deep]));
});

test("Scaled record traces add, colour and deepen from their own record", () => {
  const reading = (field: string): DocumentDataExpression => ({
    label: "",
    kind: { case: "record", value: { identifier: "move", field } },
  });
  const scaled: DocumentTrace = {
    y: {
      label: "",
      kind: {
        case: "arithmetic",
        value: {
          left: reading("z"),
          operator: ArithmeticOperator.MULTIPLY,
          right: { label: "", kind: { case: "literal", value: { kind: { case: "number", value: 1000 } } } },
        },
      },
    },
    axis: "left",
  } as DocumentTrace;
  const added = addedTrace([scaled], [reading("z"), reading("x")]);
  assert.ok(added);
  assert.equal(traceField(added.y), "x");
  assert.equal(added.y.kind.case, "arithmetic");
  assert.deepEqual(recoloredTrace(scaled, "x").color, reading("x"));
  assert.deepEqual(deepenedTrace(scaled, "x").z, reading("x"));
});
