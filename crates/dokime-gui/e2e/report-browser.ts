/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Own Native Report Browser Tabs And Cleanup
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";
import { realpath } from "node:fs/promises";
import http from "node:http";
import { isAbsolute, join, relative, sep } from "node:path";
import { pathToFileURL } from "node:url";

// Third Party Imports

// Local Imports
import { type Browser, openBrowser } from "./browser.ts";

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/* === Classes === */

export class ReportBrowser {
  private accepting = true;
  private readonly page: Browser;
  private readonly server: http.Server;
  private readonly wait: number;
  readonly endpoint: string;

  private constructor(page: Browser, server: http.Server, endpoint: string, wait: number) {
    this.page = page;
    this.server = server;
    this.endpoint = endpoint;
    this.wait = wait;
  }

  /** `wait` bounds startup and each browser request in milliseconds. */
  static async start(root: string, wait: number): Promise<ReportBrowser> {
    const page = await openBrowser(join(root, "report-browser"), AbortSignal.timeout(wait));
    let browser: ReportBrowser | undefined;
    const server = http.createServer(async (request, response) => {
      try {
        assert.ok(browser?.accepting && request.method === "POST" && request.url === "/open");
        let body = "";
        for await (const chunk of request) {
          body += chunk;
          assert.ok(body.length <= 16 * 1024, "report opener request is bounded");
        }
        const requested = JSON.parse(body).path;
        assert.equal(typeof requested, "string");
        assert.ok(isAbsolute(requested));
        const path = await realpath(requested);
        const boundary = await realpath(root);
        const inside = relative(boundary, path);
        assert.ok(inside && inside !== ".." && !inside.startsWith(`..${sep}`) && !isAbsolute(inside));
        assert.ok(path.endsWith(".html"), "the report opener accepts owned HTML reports");
        const url = pathToFileURL(path).href;
        const signal = AbortSignal.timeout(wait);
        await page.navigate(url, signal);
        const reader = await page.evaluate(
          `(() => {
            if (location.href !== ${JSON.stringify(url)}) return false;
            return new Promise(resolve => {
              const ready = () => {
                // Host Reports Are Self-Contained HTML With Frozen Evidence.
                if (document.readyState !== 'complete') return false;
                const report = document.querySelector('[data-execution-section=Report]');
                if (!report) {
                  document.querySelector('li[data-level=case] button[data-tree-select]')?.click();
                  return false;
                }
                report.scrollIntoView({block:'start'});
                // Plot Sections Start Closed; Open Them Before Looking for Plots.
                report.querySelectorAll('[data-section-id] > header button[aria-expanded="false"]').forEach((toggle) => toggle.click());
                const plot = report.querySelector('[data-plot-id]:has(.uplot canvas)');
                if (!plot) return false;
                const columns = [...plot.querySelectorAll('thead th')];
                const count = columns.findIndex(node => node.textContent.trim() === 'Count');
                const points = Math.max(0, ...[...plot.querySelectorAll('tbody tr')].map(row =>
                  Number(row.children[count]?.textContent.replace(/[^0-9]/g, '') || 0)));
                if (points === 0) return false;
                const status = document.querySelector('[aria-label="Execution Status"]');
                if (!status) return false;
                resolve({
                  headings: [...document.querySelectorAll('h1,h2,h3')].map(node => node.textContent.trim()),
                  outcome: status.textContent.trim(),
                  points,
                });
                return true;
              };
              if (ready()) return;
              const observer = new MutationObserver(() => {if (ready()) observer.disconnect();});
              observer.observe(document, {childList: true, subtree: true});
            });
          })()`,
          signal,
        );
        assert.ok(reader, "the owned report tab stays on the requested report");
        response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(reader));
      } catch (error) {
        response.writeHead(400).end(`Owned report browser refused the request: ${String(error)}`);
      }
    });
    try {
      await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
      const listening = server.address();
      assert.ok(listening && typeof listening === "object");
      browser = new ReportBrowser(page, server, `http://127.0.0.1:${listening.port}/open`, wait);
      return browser;
    } catch (error) {
      await page.close(AbortSignal.timeout(wait));
      server.close();
      throw error;
    }
  }

  async closeTabs(): Promise<void> {
    // Return The Owned Tab To A Blank Document Before Proving No Report Survives.
    const signal = AbortSignal.timeout(this.wait);
    await this.page.navigate("about:blank", signal);
    const targets = (await this.page.command("Target.getTargets", {}, signal))?.targetInfos ?? [];
    assert.ok(!targets.some((target) => target.type === "page" && target.url.startsWith("file:")), "no owned report tab survives cleanup");
  }

  async close(): Promise<void> {
    this.accepting = false;
    try {
      await new Promise<void>((resolve, reject) => this.server.close((error) => (error ? reject(error) : resolve())));
      await this.closeTabs();
    } finally {
      // Release The Process Owning This Disposable Profile Even When Cleanup Fails.
      await this.page.close(AbortSignal.timeout(this.wait));
    }
  }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */
