/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Drive Headless Chromium Over DevTools, Bounded Only By The Lane's Hang Guard.
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { addAbortListener, EventEmitter, on, once } from "node:events";
import { existsSync } from "node:fs";

// Third Party Imports

// Local Imports

/* === Re-Exports === */

/* === Constants === */

const browserPath =
  process.env.DOKIME_E2E_CHROME ??
  (process.platform === "win32" ? "C:/Program Files/Google/Chrome/Application/chrome.exe" : "google-chrome");

/* === Types === */

type Reply = {
  id?: number;
  result?: { result?: { value?: unknown }; exceptionDetails?: unknown; data?: string; loaderId?: string; errorText?: string };
  error?: unknown;
};

export type Browser = Awaited<ReturnType<typeof openBrowser>>;

/* === Classes === */

/* === Public Functions === */

/** Open A Page In Chromium On `profile`; Every Wait Ends Only When The Test's `signal` Aborts. */
export async function openBrowser(profile: string, signal: AbortSignal) {
  if (process.platform === "win32") {
    assert.ok(existsSync(browserPath), "Chromium is available for canvas proof");
  }
  const child = spawn(
    browserPath,
    [
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--no-first-run",
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      "about:blank",
    ],
    { windowsHide: true, stdio: ["ignore", "ignore", "pipe"] },
  );
  const closed = new Promise((accept) => child.once("close", accept));
  const kill = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill();
    }
    await closed;
  };
  let diagnostics = "";
  let socket: WebSocket;
  try {
    const endpoint = await new Promise<string>((accept, reject) => {
      // Vitest Reports Its Own Timeout And Drops Later Rejections, So The Hang Guard Logs What Chromium Said.
      addAbortListener(signal, () => {
        console.error(`Chromium stderr:\n${diagnostics}`);
        reject(new Error(`Browser startup aborted: ${diagnostics}`, { cause: signal.reason }));
      });
      child.once("error", reject);
      child.once("exit", (code) => reject(new Error(`Browser exited (${code}): ${diagnostics}`)));
      child.stderr?.on("data", (chunk) => {
        diagnostics += chunk.toString();
        const port = diagnostics.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)/)?.[1];
        if (port) {
          accept(`http://127.0.0.1:${port}`);
        }
      });
    });
    const target = await fetch(`${endpoint}/json/new?about:blank`, { method: "PUT", signal }).then((response) => response.json());
    socket = new WebSocket(target.webSocketDebuggerUrl);
    await once(socket, "open", { signal });
  } catch (error) {
    await kill();
    throw error;
  }
  const replies = new EventEmitter();
  socket.addEventListener("message", (event) => {
    const reply = JSON.parse(event.data) as Reply;
    if (reply.id) {
      replies.emit(`${reply.id}`, reply);
    }
  });
  let sequence = 0;
  const command = async (method: string, params: Record<string, unknown>) => {
    const id = ++sequence;
    socket.send(JSON.stringify({ id, method, params }));
    const [reply]: Reply[] = await once(replies, `${id}`, { signal }).catch((cause) => {
      throw new Error(`Unanswered browser command: ${method}`, { cause });
    });
    assert.ok(!reply.error && !reply.result?.exceptionDetails, JSON.stringify(reply));
    return reply.result;
  };
  return {
    command,
    evaluate: async (expression: string) =>
      (await command("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }))?.result?.value,
    navigate: async (url: string) => {
      // Attach Before Navigation And Await This Document's Loader.
      const events = on(socket, "message", { signal });
      await command("Page.enable", {});
      await command("Page.setLifecycleEventsEnabled", { enabled: true });
      const navigation = await command("Page.navigate", { url });
      assert.ok(navigation?.loaderId && !navigation.errorText, JSON.stringify(navigation));
      for await (const [event] of events) {
        const message = JSON.parse(event.data);
        if (message.method === "Page.lifecycleEvent" && message.params.name === "load" && message.params.loaderId === navigation.loaderId)
          break;
      }
    },
    close: async () => {
      await command("Browser.close", {}).catch(() => undefined);
      socket.close();
      await kill();
    },
  };
}

/* === Private Functions === */

/* === Entry Point === */
