/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * 3D Plot Camera, View Cube and Trajectories
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";

// Third Party Imports
import { test } from "vitest";

// Local Imports
import { easedEye, gridTraces, length, snappedEye, trajectoryTraces, turned, type Vector, viewCube } from "@/plots/scene3d";

/* === Tests === */

test("The View Cube Shows the Faces Turned Towards the Camera, Each Snapping Along Its Own Direction", () => {
  const { patches, labels } = viewCube([1.5, -1.5, 1]);
  // Front, right and top face the camera; each shows a 3 × 3 grid of face, edge and corner patches.
  assert.equal(patches.length, 27);
  assert.deepEqual(labels.map((label) => label.name).sort(), ["Front", "Right", "Top"]);
  const top = patches.find((patch) => patch.kind === "face" && patch.name === "Top");
  assert.deepEqual(top?.target, [0, 0, 1]);
  const corner = patches.find((patch) => patch.kind === "corner");
  assert.ok(corner?.target.every((value) => Math.abs(Math.abs(value) - 1 / Math.sqrt(3)) < 1e-9));
});

test("Snaps Keep the Camera Distance and Straight-Down Views Keep a Direction", () => {
  const eye = snappedEye([0, 0, 1], 2);
  assert.ok(Math.abs(length(eye) - 2) < 1e-3);
  assert.ok(eye[1] < 0 && eye[2] > 0);
  assert.deepEqual(snappedEye([1, 0, 0], 3), [3, 0, 0]);
});

test("A Quarter Turn Orbits the Camera Around the Vertical Axis at the Same Height", () => {
  const next = turned([1, 0, 0.5], 1);
  assert.ok(Math.abs(next[0]) < 1e-9 && Math.abs(next[1] - 1) < 1e-9 && next[2] === 0.5);
});

test("Camera Moves Start and End Where Asked", () => {
  const from: Vector = [1, -1, 1];
  const to: Vector = [0, -2, 0];
  assert.deepEqual(
    easedEye(from, to, 0).map((value) => Number(value.toFixed(9))),
    from,
  );
  assert.deepEqual(
    easedEye(from, to, 1).map((value) => Number(value.toFixed(9))),
    [0, -2, 0],
  );
});

test("Trajectories Draw Each Visible Series With Depth and Mark Its Newest Point", () => {
  const series = [
    {
      key: "path",
      label: "Path",
      points: [
        { x: 0, y: 1, z: 2, color: 5 },
        { x: 1, y: 2, z: null },
        { x: 2, y: 3, z: 4, color: 7 },
      ],
    },
    { key: "hidden", label: "Hidden", points: [{ x: 0, y: 0, z: 0 }] },
  ];
  const traces = trajectoryTraces({
    series,
    colors: ["#111111", "#222222"],
    colorScales: { path: { label: "Speed", color: () => "#000000" } },
    hidden: new Set(["hidden"]),
    axes: { x: "X", y: "Y", z: "Z" },
  });
  assert.equal(traces.length, 2);
  const [path, newest] = traces as { x: number[]; z: number[]; line?: { color: unknown } }[];
  // A point without depth leaves the path rather than drawing at zero.
  assert.deepEqual(path.x, [0, 2]);
  assert.deepEqual(path.line?.color, [5, 7]);
  assert.deepEqual(newest.z, [4]);
});

test("Grids Draw as a Surface With Holes, or as a Waterfall of One Line per Row", () => {
  const grid = { columns: 2, rows: 2, xEdges: [0, 2, 4], yEdges: [0, 10, 20], values: [1, 2, 3, 0], valid: [true, true, true, false] };
  const axes = { x: "X", y: "Y", z: "Z" };
  const [surface] = gridTraces({ grid, render: "surface", color: () => "#000000", axes }) as {
    x: number[];
    y: number[];
    z: (number | null)[][];
    cmax: number;
  }[];
  assert.deepEqual(surface.x, [1, 3]);
  assert.deepEqual(surface.y, [5, 15]);
  assert.deepEqual(surface.z, [
    [1, 2],
    [3, null],
  ]);
  assert.equal(surface.cmax, 3);
  const lines = gridTraces({ grid, render: "waterfall", color: () => "#000000", axes }) as { y: number[] }[];
  assert.deepEqual(
    lines.map((line) => line.y),
    [
      [5, 5],
      [15, 15],
    ],
  );
});
