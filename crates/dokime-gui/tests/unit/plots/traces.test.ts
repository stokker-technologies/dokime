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
import { Aggregate } from "@generated/host/model";
import { test } from "vitest";

// Local Imports
import type { DocumentDataExpression, DocumentTrace } from "@/lib/types";
import { addedTrace, retargetedTrace, sameTraces, traceField, withTraces } from "@/plots/traces";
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

test("Shown traces carry the colour expression the request reads", () => {
  const plot = documentPlot({ plot_id: "path", plot_type: "xy", y_expressions: [column("north")] });
  const shown = withTraces(plot, [{ y: column("north"), axis: "left", color: column("temperature"), color_scale: "inferno" }]);
  assert.deepEqual(shown.color_expression, column("temperature"));
  assert.equal(withTraces(plot, [{ y: column("north"), axis: "left" }]).color_expression, null);
});
