// Dokime — SPDX-License-Identifier: Apache-2.0

import { fromBinary } from "@bufbuild/protobuf";
import type { ConnectionError } from "@/lib/contracts/connection";
import type { ArtifactDeliveryError, DeliveryStage } from "@/lib/contracts/delivery";
import type { RpcError } from "@/lib/contracts/rpc";
import { rpcFailureDetails } from "./failure-details";
import { FailureSchema } from "./generated/errors";

/** The failure code a host watch ends with at its deadline, asking the client to reopen it. */
export const HOST_REOPEN = "watch_reopen";

const connectionErrorMessages: Record<Exclude<ConnectionError["kind"], "invalid_target" | "execution_rejected">, string> = {
  registry: "The pairing files could not be read or updated.",
  authentication_required: "The backend requires a valid pairing file.",
  unauthenticated: "The backend requires a valid pairing file.",
  permission_denied: "The backend refused this operation.",
  transport: "The endpoint could not be reached or its TLS certificate could not be verified.",
  incompatible_api: "The backend API is incompatible with this desktop version.",
  identity_changed: "The backend identity does not match the expected identity.",
  backend_unavailable: "The backend could not be reached.",
  wait_timed_out: "The request wait deadline elapsed. Execution may still be running.",
  superseded: "The connection request was replaced.",
  not_connected: "The backend is not connected.",
  generation_exhausted: "The connection session has expired.",
};

/** Canonical gRPC status names, indexed by numeric code. */
const grpcCodeNames = [
  "OK",
  "CANCELLED",
  "UNKNOWN",
  "INVALID_ARGUMENT",
  "DEADLINE_EXCEEDED",
  "NOT_FOUND",
  "ALREADY_EXISTS",
  "PERMISSION_DENIED",
  "RESOURCE_EXHAUSTED",
  "FAILED_PRECONDITION",
  "ABORTED",
  "OUT_OF_RANGE",
  "UNIMPLEMENTED",
  "INTERNAL",
  "UNAVAILABLE",
  "DATA_LOSS",
  "UNAUTHENTICATED",
] as const;

const deliveryStageLabels: Record<DeliveryStage, string> = {
  prepare: "Preparing the download",
  request: "Requesting the download",
  stream: "Receiving the download",
  write: "Writing the download",
  rename: "Saving the download",
  open: "Opening the download",
};

function connectionMessage(error: ConnectionError): string {
  return "message" in error ? error.message : connectionErrorMessages[error.kind];
}

function rpcMessage(error: RpcError): string {
  switch (error.kind) {
    case "session":
      return connectionMessage(error.detail);
    case "grpc":
      return error.detail.message.trim() || `The native backend returned gRPC status ${error.detail.code}.`;
    case "local":
      return error.detail.message;
    case "invalid_request":
      return "The native RPC request was invalid.";
    case "incompatible_descriptor":
      return "The desktop interface bindings do not match this application.";
    case "limit_exceeded":
      return "The native RPC request exceeded its size limit.";
    case "busy":
      return "Another native RPC stream operation is already in progress.";
    case "unknown_stream":
      return "The native RPC stream is no longer available.";
    case "invalid_ack":
      return "The native RPC stream returned an invalid acknowledgement.";
    case "cancelled":
      return "The native RPC request was cancelled.";
  }
}

function deliveryMessage(error: ArtifactDeliveryError): string {
  const stage = deliveryStageLabels[error.stage];
  if (error.failure.kind === "local") return `${stage} failed: ${error.failure.detail}`;
  const rpc = error.failure.detail;
  if (rpc.kind !== "grpc") return `${stage} failed: ${rpcMessage(rpc)}`;
  const code = grpcCodeNames[rpc.detail.code] ?? `status ${rpc.detail.code}`;
  return `${stage} failed with ${code}: ${rpcMessage(rpc)}`;
}

function isConnectionError(error: unknown): error is ConnectionError {
  if (!error || typeof error !== "object" || !("kind" in error)) return false;
  const kind = (error as { kind?: unknown }).kind;
  if (kind === "execution_rejected") {
    return (
      "code" in error &&
      typeof error.code === "string" &&
      "message" in error &&
      typeof error.message === "string" &&
      "issues" in error &&
      Array.isArray(error.issues) &&
      error.issues.every(
        (issue: unknown) =>
          !!issue &&
          typeof issue === "object" &&
          "path" in issue &&
          typeof issue.path === "string" &&
          "message" in issue &&
          typeof issue.message === "string" &&
          "expected" in issue &&
          (issue.expected === null || typeof issue.expected === "string"),
      )
    );
  }
  if (kind === "invalid_target") {
    return "message" in error && typeof error.message === "string";
  }
  return typeof kind === "string" && Object.hasOwn(connectionErrorMessages, kind);
}

function isRpcError(error: unknown): error is RpcError {
  if (!error || typeof error !== "object" || !("kind" in error)) return false;
  const kind = (error as { kind?: unknown }).kind;
  switch (kind) {
    case "session":
      return isConnectionError((error as { detail?: unknown }).detail);
    case "local": {
      const detail = (error as { detail?: unknown }).detail;
      return !!detail && typeof detail === "object" && "message" in detail && typeof detail.message === "string";
    }
    case "grpc": {
      const detail = (error as { detail?: unknown }).detail;
      return (
        !!detail &&
        typeof detail === "object" &&
        "code" in detail &&
        typeof detail.code === "number" &&
        "message" in detail &&
        typeof detail.message === "string" &&
        "details" in detail &&
        Array.isArray(detail.details)
      );
    }
    case "invalid_request":
    case "incompatible_descriptor":
    case "limit_exceeded":
    case "busy":
    case "unknown_stream":
    case "invalid_ack":
    case "cancelled":
      return true;
    default:
      return false;
  }
}

function isDeliveryError(error: unknown): error is ArtifactDeliveryError {
  if (!error || typeof error !== "object" || !("stage" in error) || !("failure" in error)) {
    return false;
  }
  const { stage, failure } = error as { stage: unknown; failure: unknown };
  if (typeof stage !== "string" || !Object.hasOwn(deliveryStageLabels, stage)) return false;
  if (!failure || typeof failure !== "object" || !("kind" in failure)) return false;
  const { kind, detail } = failure as { kind: unknown; detail?: unknown };
  return kind === "local" ? typeof detail === "string" : kind === "rpc" && isRpcError(detail);
}

/**
 * Keep native delivery failures usable by UI code that displays Error.message.
 *
 * The message names the stage that failed and, when the backend answered, its
 * gRPC status name and own words; `stage` and `failure` stay on the error.
 */
export function normalizeDeliveryError(error: unknown): unknown {
  if (error instanceof Error || !isDeliveryError(error)) return error;
  const normalized = new Error(deliveryMessage(error));
  normalized.name = "NativeDeliveryError";
  Object.assign(normalized, { stage: error.stage, failure: error.failure });
  Object.assign(normalized, {
    notificationFailure:
      error.failure.kind === "rpc"
        ? { ...rpcFailureDetails(error.failure.detail, error.failure.detail.kind), operation: deliveryStageLabels[error.stage] }
        : { reason: "local", operation: deliveryStageLabels[error.stage], causes: [error.failure.detail] },
  });
  return normalized;
}

/**
 * The client ended the call itself: a teardown, an unsubscribe or a page
 * reload. It is expected, never a failure; a host's own cancellation arrives
 * as a gRPC status instead.
 */
export function isClientCancellation(error: unknown): boolean {
  return (error as { kind?: unknown } | null)?.kind === "cancelled";
}

/**
 * The host ended a long-lived watch at its deadline and asks for it to be
 * reopened: the routine end of a stream, never a failure. A call that itself
 * ran out of time carries no such request and stays a failure.
 */
/** Whether the host refused a read because the resource it names does not exist. */
export function isNotFound(error: unknown): boolean {
  const failure = error as { kind?: unknown; detail?: { code?: unknown } } | null;
  return failure?.kind === "grpc" && failure.detail?.code === 5;
}

export function isHostReopen(error: unknown): boolean {
  if (!isHostDeadline(error)) return false;
  const details = (error as { detail?: { details?: unknown } }).detail?.details;
  if (!Array.isArray(details) || !details.length) return false;
  try {
    return fromBinary(FailureSchema, Uint8Array.from(details)).code === HOST_REOPEN;
  } catch {
    return false;
  }
}

/** A host read that outlasted its deadline: slowness the caller retries, never a failure to report. */
export function isHostDeadline(error: unknown): boolean {
  const failure = error as { kind?: unknown; detail?: { code?: unknown } } | null;
  return failure?.kind === "grpc" && failure.detail?.code === 4;
}

/** Keep native RPC failures usable by UI code that displays Error.message. */
export function normalizeRpcError(error: unknown, operation?: string): unknown {
  if (error instanceof Error || !isRpcError(error)) return error;
  const normalized = new Error(rpcMessage(error));
  normalized.name = "NativeRpcError";
  Object.assign(normalized, {
    kind: error.kind,
    notificationFailure: {
      ...rpcFailureDetails(error, error.kind === "grpc" ? (grpcCodeNames[error.detail.code] ?? `Status ${error.detail.code}`) : error.kind),
      operation,
    },
    ...("detail" in error ? { detail: error.detail } : {}),
  });
  return normalized;
}
