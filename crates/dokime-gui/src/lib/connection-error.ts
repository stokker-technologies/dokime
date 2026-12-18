// Dokime — SPDX-License-Identifier: Apache-2.0

import type { ConnectionError } from "@/lib/contracts/connection";

/** The one sentence each connection and desktop session failure kind shows; a failure's own cause is shown beside it. */
export const connectionMessages: Record<string, string> = {
  registry: "The pairing files could not be read or updated.",
  backend_unavailable: "The backend is unavailable. Check that it is running and try again.",
  not_connected: "Connect to a backend to continue.",
  generation_exhausted: "Restart the desktop to establish a new connection.",
  local_backend_unavailable: "This desktop session attaches to a backend another process started. Import its pairing file below.",
  authentication_required: "The backend requires a valid pairing file.",
  unauthenticated: "The backend requires a valid pairing file.",
  permission_denied: "The backend refused this operation.",
  identity_changed: "The backend identity does not match the expected identity.",
  incompatible_api: "The backend API is incompatible with this desktop version.",
  wait_timed_out: "The request wait deadline elapsed. Execution may still be running.",
  shutting_down: "The desktop is shutting down.",
  transport: "The endpoint could not be reached or its TLS certificate could not be verified.",
  superseded: "The connection request was replaced.",
};

/** Never stringify arbitrary request objects: they may contain secrets. */
export function connectionError(error: unknown): string {
  if (typeof error === "string") {
    const kind = error.replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase();
    if (/^[a-z]+(?:_[a-z]+)+$/.test(kind)) return connectionError({ kind });
    return error;
  }
  if (error instanceof Error) return connectionError(error.message);
  if (!error || typeof error !== "object" || !("kind" in error)) return connectionMessages.backend_unavailable;
  if (error.kind === "connection" && "error" in error) return connectionError(error.error);
  if (error.kind === "archived" && "error" in error) return connectionError(error.error);
  if ("message" in error && typeof error.message === "string") return connectionError(error.message);
  return (
    (typeof error.kind === "string" && connectionMessages[error.kind]) ||
    "The backend could not be reached. Check the endpoint and secrets."
  );
}

/** Whether a value is a connection failure kind this desktop names. */
export function isConnectionKind(kind: unknown): kind is ConnectionError["kind"] {
  return typeof kind === "string" && Object.hasOwn(connectionMessages, kind);
}
