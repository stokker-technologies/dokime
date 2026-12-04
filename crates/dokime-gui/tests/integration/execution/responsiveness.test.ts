/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Measure A Live Document In Chromium Without Wall-Clock Assertions.
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

// Third Party Imports
import { build } from "vite";
import { test } from "vitest";

// Local Imports
import { type Browser, openBrowser } from "../../../e2e/browser.ts";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

test("Live Document Responsiveness", async ({ signal }) => {
  const scratch = await mkdtemp(resolve("../../target/gui-responsiveness-"));
  let browser: Browser | undefined;
  try {
    await build({
      configFile: resolve("vite.config.ts"),
      mode: "report",
      logLevel: "error",
      plugins: [
        {
          name: "responsiveness-fixture",
          transformIndexHtml: {
            order: "pre",
            handler: () =>
              '<!doctype html><html><body><div id="root" style="width:1200px"></div><script type="module" src="/tests/integration/execution/responsiveness-fixture.ts"></script></body></html>',
          },
        },
      ],
      build: { outDir: join(scratch, "frozen") },
    });
    browser = await openBrowser(join(scratch, "profile"), signal);
    const { command, evaluate } = browser;
    const fixture = pathToFileURL(join(scratch, "frozen/report.html"));
    if (process.env.DOKIME_GUI_PERF_SYNC_RECORDS === "1") {
      fixture.searchParams.set("synchronous", "1");
    }
    await browser.navigate(fixture.href);
    await evaluate(
      `new Promise(resolve => { const ready = () => window.responsiveness && document.querySelector("input") ? resolve(true) : requestAnimationFrame(ready); ready(); })`,
    );
    await command("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    const motion = (await evaluate(`(() => {
      const spinner = document.querySelector('.animate-spin');
      if (!spinner) throw new Error('Running step spinner is missing');
      const reduced = getComputedStyle(spinner).animationName;
      spinner.classList.remove('motion-reduce:animate-none');
      const original = getComputedStyle(spinner).animationName;
      spinner.classList.add('motion-reduce:animate-none');
      return { original, reduced };
    })()`)) as { original: string; reduced: string };
    assert.notEqual(motion.original, "none");
    assert.equal(motion.reduced, "none", "reduced motion stops the running step animation");
    await command("Emulation.setEmulatedMedia", { features: [] });
    const modes = process.env.DOKIME_GUI_PERF_MODES?.split(",") ?? ["idle", "search", "modal", "ticks"];
    for (const mode of modes) {
      const result = await evaluate(`window.responsiveness.run(${JSON.stringify(mode)})`);
      console.log("RESPONSIVENESS", JSON.stringify(result));
      assert.ok(result);
      if (mode === "search") {
        const sample = result as { records: number; detailReads: number };
        assert.ok(sample.detailReads <= sample.records, "retained immutable records are not serialized again");
      }
      const plots = result as { canvases: number; plotCount: number };
      assert.ok(plots.canvases > 0 && plots.canvases < plots.plotCount, "only nearby live canvases mount");
    }
    const burst = (await evaluate(`window.responsiveness.burst()`)) as {
      updates: number;
      expected: string[];
      actual: string[];
      stableProjection: boolean;
    };
    console.log("RECORD_BURST", JSON.stringify({ pages: burst.expected.length, publications: burst.updates }));
    assert.equal(
      burst.updates,
      process.env.DOKIME_GUI_PERF_SYNC_RECORDS === "1" ? burst.expected.length : 1,
      "frame publication follows the selected workload",
    );
    assert.deepEqual(burst.actual, burst.expected, "every page in the burst is retained");
    assert.ok(burst.stableProjection, "record appends preserve other document projections");
    if (process.env.DOKIME_GUI_PERF_SYNC_RECORDS !== "1") {
      const overflow = (await evaluate(`window.responsiveness.burst(1200)`)) as {
        updates: number;
        expected: string[];
        actual: string[];
        through: string;
      };
      assert.equal(overflow.updates, 1, "a large burst still publishes once");
      assert.deepEqual(
        overflow.actual,
        overflow.expected.slice(-overflow.actual.length),
        "the bounded tail retains the latest queued records",
      );
      assert.equal(overflow.through, overflow.expected.at(-1)?.slice("record-".length), "the cursor advances through the last page");
    }
    const scroll = (await evaluate(`window.responsiveness.scroll()`)) as {
      mounted: boolean;
      top: number;
      nextTop: number;
      height: number;
      nextHeight: number;
    };
    assert.ok(scroll.mounted, "scrolling mounts the requested plot");
    assert.equal(scroll.top, scroll.nextTop, "payloads preserve the viewed plot's scroll offset");
    assert.equal(scroll.height, scroll.nextHeight, "off-screen payloads preserve layout height");
    if (process.env.DOKIME_GUI_PERF_SYNC_RECORDS !== "1")
      assert.equal(await evaluate(`window.responsiveness.cancelPending()`), true, "unmount cancels queued publication");
  } finally {
    await browser?.close();
    await rm(scratch, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
  }
});
