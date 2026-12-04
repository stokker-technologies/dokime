/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Drive Headless Chromium Over DevTools; Callers Own Every Deadline.
 */

/* === Imports === */

// Standard Library Imports
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { EventEmitter, on, once } from "node:events";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// Third Party Imports

// Local Imports

/* === Re-Exports === */

/* === Constants === */

const windows = process.platform === "win32";
const prepared = fileURLToPath(new URL("../../../target/tooling/desktop/chrome-linux64/chrome", import.meta.url));

/* === Types === */

type Message = {
  id?: number;
  method?: string;
  params?: { name?: string; loaderId?: string };
  result?: {
    result?: { value?: unknown };
    exceptionDetails?: unknown;
    data?: string;
    loaderId?: string;
    errorText?: string;
    targetInfos?: { type: string; url: string }[];
  };
  error?: unknown;
};

export type Browser = Awaited<ReturnType<typeof openBrowser>>;

/* === Classes === */

/* === Public Functions === */

/** Open A Page In Chromium On `profile`; `signal` Bounds Startup And Every Later Wait That Passes No Signal Of Its Own. */
export async function openBrowser(profile: string, signal: AbortSignal) {
  // The Executable Resolves Per Launch, After Callers Such As Screenshots Set `DOKIME_E2E_CHROME`.
  const child = spawn(
    process.env.DOKIME_E2E_CHROME ??
      (windows
        ? join(process.env["ProgramFiles(x86)"] ?? process.env.ProgramFiles ?? "", "Microsoft/Edge/Application/msedge.exe")
        : existsSync(prepared)
          ? prepared
          : "google-chrome"),
    [
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--no-first-run",
      ...(windows ? ["--edge-skip-compat-layer-relaunch"] : []),
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      "about:blank",
    ],
    { windowsHide: true, stdio: ["ignore", "ignore", "pipe"] },
  );
  const closed = new Promise((accept) => child.once("close", accept));
  const kill = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill("SIGKILL");
    }
    await closed;
  };
  // Losing The Page Or The Process Ends Every Pending And Later Wait At Once.
  const lost = new AbortController();
  const until = (call: AbortSignal) => AbortSignal.any([call, lost.signal]);
  const messages = new EventEmitter();
  let diagnostics = "";
  let port: string | undefined;
  child.on("error", (error) => lost.abort(error));
  child.once("exit", (code, ended) => lost.abort(new Error(`Browser exited (${code ?? ended}): ${diagnostics}`)));
  child.stderr?.on("data", (chunk) => {
    diagnostics += chunk.toString();
    if (!port) {
      port = diagnostics.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)/)?.[1];
      if (port) messages.emit("listening");
    }
    diagnostics = diagnostics.slice(-16 * 1024);
  });
  let socket: WebSocket;
  try {
    await once(messages, "listening", { signal: until(signal) });
    const target = await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT", signal: until(signal) }).then((response) =>
      response.json(),
    );
    socket = new WebSocket(target.webSocketDebuggerUrl);
    socket.addEventListener("close", () => lost.abort(new Error(`Browser page closed: ${diagnostics}`)));
    await once(socket, "open", { signal: until(signal) });
  } catch (error) {
    // Vitest Reports Its Own Timeout And Drops Later Rejections, So An Aborted Startup Logs What Chromium Said.
    if (signal.aborted) {
      console.error(`Chromium stderr:\n${diagnostics}`);
    }
    await kill();
    throw failure("startup", error);
  }
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data) as Message;
    messages.emit(message.id ? `${message.id}` : `${message.method}`, message);
  });
  let sequence = 0;
  const command = async (method: string, params: Record<string, unknown>, call = signal) => {
    const id = ++sequence;
    socket.send(JSON.stringify({ id, method, params }));
    const [reply]: Message[] = await once(messages, `${id}`, { signal: until(call) }).catch((error) => {
      throw failure(`command ${method}`, error);
    });
    assert.ok(!reply.error && !reply.result?.exceptionDetails, JSON.stringify(reply));
    return reply.result;
  };
  return {
    command,
    evaluate: async (expression: string, call = signal) =>
      (await command("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, call))?.result?.value,
    navigate: async (url: string, call = signal) => {
      // Attach Before Navigation And Await This Document's Loader.
      const events = on(messages, "Page.lifecycleEvent", { signal: until(call) });
      await command("Page.enable", {}, call);
      await command("Page.setLifecycleEventsEnabled", { enabled: true }, call);
      const navigation = await command("Page.navigate", { url }, call);
      assert.ok(navigation?.loaderId && !navigation.errorText, JSON.stringify(navigation));
      try {
        for await (const [event] of events) {
          if (event.params.name === "load" && event.params.loaderId === navigation.loaderId) break;
        }
      } catch (error) {
        throw failure(`navigation to ${url}`, error);
      }
    },
    close: async (call = signal) => {
      await command("Browser.close", {}, call).catch(() => undefined);
      await kill();
    },
  };
}

/* === Private Functions === */

/** Name The Wait That Ended And The Lost Page, Exited Process Or Aborted Signal That Ended It. */
function failure(wait: string, error: unknown) {
  const reason = error instanceof Error && error.cause ? error.cause : error;
  return new Error(`Browser ${wait} failed: ${String(reason)}`, { cause: error });
}

/* === Entry Point === */
