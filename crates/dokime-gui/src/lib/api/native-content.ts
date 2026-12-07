/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Native content adapters for the original routed UI. */

/* === External Imports === */

/* === Local Imports === */

import { ARTIFACT_WINDOW_BYTES, type ReadArtifactWindow } from "@/lib/artifact-paging";
import * as rpc from "@/lib/host/client";
import { openNativeArtifactUpload } from "@/lib/rpc/artifact-upload";
import type { Wire } from "@/lib/rpc/canonical";
import { cutKey, required } from "@/lib/rpc/canonical";
import type { NativeStream, SessionIdentity } from "@/lib/rpc/transport";
import type { ArtifactFollowEvent, ArtifactIdentity, ArtifactRecord } from "@/lib/types";
import * as desktopProtocol from "@generated/typescript/desktop-protocol";
import * as hostModel from "@generated/host/model";
import { type ArtifactMetadata, type NativeArtifactUploadOptions, mapArtifactMetadata } from "@/lib/api/native-content-projection";
import { deliverNativeArtifact } from "./native-delivery";
import { NATIVE_MAX_PAGES, NativeApiLimitError, safeNumber, sha256Hex } from "@/lib/api/native-values";

const GUI_CONTENT_BYTES = 2_147_483_648;
const GUI_SMALL_PAGE_ITEMS = 100;

/* === Canonical Types === */

type ArtifactScope = NonNullable<ArtifactMetadata["scope"]>;

type ArtifactsCursor = NonNullable<Wire<Awaited<ReturnType<typeof rpc.contentArtifactsList>>>["resolvedAt"]>;

type FileWatch = Awaited<ReturnType<typeof rpc.filesWatch>>;

type FollowStart = Omit<Extract<ArtifactFollowEvent, { kind: "metadata" }>, "kind" | "offset">;

const NATIVE_CONTENT_BYTES = GUI_CONTENT_BYTES;
const NATIVE_UPLOAD_SLICE_BYTES = desktopProtocol.UPLOAD_SLICE_BYTES;

export interface NativeContentSession extends SessionIdentity {
  own(dispose: () => void): () => void;
}

/** Add generation ownership to a connected session for a content transfer. */
export function nativeContentSession(session: SessionIdentity, own: NativeContentSession["own"]): NativeContentSession {
  return { ...session, own };
}

/** Every artifact an execution holds, growing ones with their live size. */
export async function fetchNativeExecutionArtifacts(session: SessionIdentity, executionId: string): Promise<ArtifactRecord[]> {
  const artifacts: ArtifactMetadata[] = [];
  let pageToken = "";
  let at: ArtifactsCursor | undefined;
  const tokens = new Set<string>();
  for (let index = 0; index < NATIVE_MAX_PAGES; index++) {
    const reply = await rpc.contentArtifactsList(session, {
      scope: { executionId },
      at,
      page: { pageSize: GUI_SMALL_PAGE_ITEMS, pageToken },
    });
    at = required(reply.resolvedAt, "List Execution Artifacts Cut");
    artifacts.push(...reply.artifacts);
    if (!reply.nextPageToken) return artifacts.map((artifact) => mapArtifactMetadata(artifact));
    if (tokens.has(reply.nextPageToken)) throw new Error("List Execution Artifacts: Repeated Page Token");
    pageToken = reply.nextPageToken;
    tokens.add(pageToken);
  }
  throw new NativeApiLimitError("Artifacts.List", "Page Budget Reached");
}

/**
 * The bounded window reader of one complete artifact. Callers page with
 * `pageArtifact`, which keeps every request within the contract bound and
 * continues from the bytes the host's chunk bound returned.
 */
export async function openNativeArtifactWindows(session: SessionIdentity, artifactId: string): Promise<ReadArtifactWindow> {
  const file = required((await rpc.contentArtifactsGet(session, { name: artifactId })).file, "Read Artifact File");
  const chunkBytes = safeNumber((await rpc.filesGet(session, { file })).chunkBytes, "Read File Chunk Bound");
  return async (offset, maxBytes) => {
    if (!Number.isSafeInteger(maxBytes) || maxBytes < 1 || maxBytes > ARTIFACT_WINDOW_BYTES) {
      throw new NativeApiLimitError("Files.Read", `max_bytes must be between 1 and ${ARTIFACT_WINDOW_BYTES}`);
    }
    if (!Number.isSafeInteger(offset) || offset < 0) {
      throw new NativeApiLimitError("Files.Read", "offset is invalid");
    }
    const bound = Math.min(maxBytes, chunkBytes);
    const window = await rpc.filesRead(session, { file, offset: BigInt(offset), maxBytes: BigInt(bound) });
    if (window.totalLength !== file.length || cutKey(window.sha256) !== cutKey(file.sha256) || window.data.length > bound)
      throw new Error("Read Artifact: Invalid Range or Digest");
    return { offset, observedSizeBytes: safeNumber(window.totalLength, "Read File Length"), data: window.data };
  };
}

/**
 * Follow a registry artifact from `offset`: a growing one through its live
 * upload, a complete one through its published file. A nonzero offset resumes
 * the content `identity` names, which a growing artifact keeps once it closes.
 */
export async function followNativeArtifact(
  session: SessionIdentity,
  artifactId: string,
  { identity, offset = 0 }: { identity?: ArtifactIdentity | null; offset?: number } = {},
): Promise<NativeStream<ArtifactFollowEvent>> {
  if (!Number.isSafeInteger(offset) || offset < 0 || (offset > 0 && !identity)) {
    throw new NativeApiLimitError("Artifacts.Get", "a resume offset requires the original identity");
  }
  const item = await rpc.contentArtifactsGet(session, { name: artifactId });
  const metadata = required(item.metadata, "Follow Artifact Metadata");
  const upload = item.upload;
  const file = upload ? undefined : required(item.file, "Follow Artifact File");
  const history = required(upload ? upload.history : file?.position?.history, "Follow Artifact History");
  const start: FollowStart = {
    identity: {
      store: history.store,
      epoch: history.epoch,
      fileId: upload ? upload.id : required(file?.metadata, "Follow Artifact File Metadata").id,
      executionId: metadata.scope?.executionId ?? "",
      filename: metadata.filename,
    },
    phase: upload ? "producing" : "finished",
    // A Growing Artifact Is Followed Through Its Durable Bytes.
    availableLength: safeNumber(upload ? upload.durableLength : (file?.length ?? 0n), "Follow Artifact Length"),
  };
  if (identity && (identity.store !== history.store || identity.epoch !== history.epoch || identity.fileId !== start.identity.fileId))
    throw new Error("Follow Artifact: Original Identity Changed");
  const stream = await rpc.filesWatch(session, {
    target: upload ? { case: "upload", value: upload } : { case: "file", value: required(file, "Follow Artifact File") },
    offset: BigInt(offset),
  });
  return followFrames(stream, start, offset, async () =>
    file ? hex(file.sha256) : closedDigest(session, artifactId, start.identity.executionId),
  );
}

/**
 * The live size of one growing artifact, followed through its own upload from
 * its durable length, so following it costs only its new bytes; the stream
 * ends once the artifact closes.
 */
export async function followNativeArtifactSize(session: SessionIdentity, artifactId: string): Promise<NativeStream<number>> {
  const upload = required((await rpc.contentArtifactsGet(session, { name: artifactId })).upload, "Follow Growing Artifact Upload");
  const stream = await rpc.filesWatch(session, { target: { case: "upload", value: upload }, offset: upload.durableLength });
  return {
    cancel: () => stream.cancel(),
    async *[Symbol.asyncIterator]() {
      let size = safeNumber(upload.durableLength, "Follow Artifact Length");
      for await (const frame of stream) {
        if (!frame.data) continue;
        size += frame.data.bytes.length;
        yield size;
      }
    },
  };
}

/** The digest of the complete record that supersedes a growing artifact once its upload is published. */
async function closedDigest(session: SessionIdentity, artifactId: string, executionId: string): Promise<string> {
  const watch = await rpc.contentArtifactsWatch(session, { scope: { executionId } });
  try {
    for await (const frame of watch) {
      const closed = frame.artifacts.find(
        (artifact) => artifact.artifactId === artifactId && artifact.state === hostModel.ArtifactState.COMPLETE,
      );
      if (closed) return closed.sha256;
    }
  } finally {
    await watch.cancel();
  }
  throw new Error("Follow Artifact: Watch Ended Before Its Complete Record");
}

/** One Files.Watch subscription as follow events: its metadata, contiguous chunks, then its terminal length and digest. */
function followFrames(
  stream: FileWatch,
  start: FollowStart,
  offset: number,
  digest: () => Promise<string>,
): NativeStream<ArtifactFollowEvent> {
  return {
    cancel: () => stream.cancel(),
    async *[Symbol.asyncIterator]() {
      let length = offset;
      let completed = false;
      yield { kind: "metadata", ...start, offset } as ArtifactFollowEvent;
      for await (const frame of stream) {
        const data = frame.data;
        if (data) {
          const position = safeNumber(data.offset, "Follow File Offset");
          if (position !== length) throw new Error("Follow File: Noncontiguous Range");
          yield { kind: "chunk", offset: position, data: data.bytes } as ArtifactFollowEvent;
          length += data.bytes.length;
        }
        if (frame.completion) completed = true;
        if (frame.completion && frame.completion.bytes !== BigInt(length)) throw new Error("Follow File: Invalid Terminal Length");
      }
      if (!completed) throw new Error("Follow File: Stream Closed Before Completion");
      yield { kind: "terminal", length, sha256: await digest() } as ArtifactFollowEvent;
    },
  };
}

function hex(bytes: Uint8Array): string {
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

type NativeContentArtifact = Pick<ArtifactRecord, "artifact_id" | "label" | "path">;

/**
 * Save one verified native content item through the native file picker.
 *
 * The content never crosses the webview: `desktop_artifact_deliver` pulls it
 * straight from the server into a verified cache file and hands that path to
 * the save dialog, so this scales past the 32 MiB `saveNativeDocument` bound.
 */
export async function downloadNativeArtifact(
  session: NativeContentSession,
  artifact: NativeContentArtifact,
  signal?: AbortSignal,
): Promise<boolean> {
  if (signal?.aborted) throw new Error("Artifact transfer cancelled.");
  return deliverNativeArtifact(session, {
    source: { kind: "artifact", artifactId: artifact.artifact_id },
    kind: "artifact",
    filename: nativeArtifactFilename(artifact),
    action: "save",
  });
}

/** Open one verified native content item through the native cache and OS opener. */
export async function openNativeArtifact(
  session: NativeContentSession,
  artifact: NativeContentArtifact,
  signal?: AbortSignal,
): Promise<boolean> {
  if (signal?.aborted) throw new Error("Artifact transfer cancelled.");
  return deliverNativeArtifact(session, {
    source: { kind: "artifact", artifactId: artifact.artifact_id },
    kind: "artifact",
    filename: nativeArtifactFilename(artifact),
    action: "open",
  });
}

export async function uploadNativeArtifact(session: NativeContentSession, options: NativeArtifactUploadOptions): Promise<ArtifactRecord> {
  const scope = uploadScope(options.scope);
  const filename = operatorUploadName(options.filename);
  if (!filename || new TextEncoder().encode(filename).byteLength > 255) {
    throw new Error("Native artifact filename must contain 1–255 bytes.");
  }
  const contentType = options.mediaType?.trim() || options.file.type || undefined;
  if (contentType && new TextEncoder().encode(contentType).byteLength > 255) {
    throw new Error("Native artifact content type must not exceed 255 bytes.");
  }
  const file = options.file;
  if (!Number.isSafeInteger(file.size) || file.size < 0 || file.size > NATIVE_CONTENT_BYTES) {
    throw new NativeApiLimitError("Artifacts.Create", `payload exceeds ${NATIVE_CONTENT_BYTES} bytes`);
  }
  let upload: Awaited<ReturnType<typeof openNativeArtifactUpload>> | undefined;
  let release: (() => void) | undefined;
  let cancelPromise: Promise<void> | undefined;
  const cancel = async (): Promise<void> => {
    if (!upload) return;
    cancelPromise ??= upload.cancel();
    await cancelPromise;
  };
  try {
    // The webview never hashes or buffers the whole file: it slices the Blob
    // and streams raw bytes through the native sink, which hashes
    // incrementally and hands the verified digest back in a trailing
    // completion frame. Peak webview heap is therefore one 1 MiB slice, not
    // the whole (up to 2 GiB) upload.
    upload = await openNativeArtifactUpload(session, {
      scope,
      filename,
      ...(contentType ? { contentType } : {}),
      requestId: crypto.randomUUID(),
    });
    release = session.own(() => void cancel().catch(() => undefined));
    for (let offset = 0; offset < file.size; offset += NATIVE_UPLOAD_SLICE_BYTES) {
      const slice = new Uint8Array(await file.slice(offset, offset + NATIVE_UPLOAD_SLICE_BYTES).arrayBuffer());
      await upload.write(slice);
    }
    return mapArtifactMetadata(await upload.finish(), options);
  } finally {
    await cancel().catch(() => undefined);
    release?.();
  }
}

/** Maps an artifact record scope to the native upload scope; refuses records without a cycle and execution. */
export function uploadScope(scope: ArtifactRecord["scope"]): ArtifactScope {
  const cycleId = scope?.cycleId?.trim();
  const executionId = scope?.executionId?.trim();
  if (!cycleId || !executionId) {
    throw new Error("Native artifact upload requires a cycle and execution scope.");
  }
  const caseId = scope?.caseId?.trim();
  return {
    cycleId,
    ...(caseId ? { caseId } : {}),
    executionId,
  };
}

/** A bare operator filename lands in the `upload/` folder; a relative path keeps its own. */
function operatorUploadName(filename: string): string {
  const name = filename.trim();
  return name.includes("/") ? name : `upload/${name}`;
}

function nativeArtifactFilename(artifact: Pick<ArtifactRecord, "artifact_id" | "label" | "path">): string {
  const path = artifact.path.trim().replaceAll("\\", "/");
  const filename = path.split("/").filter(Boolean).at(-1)?.trim();
  return filename || artifact.label.trim() || artifact.artifact_id.trim();
}

/** Bounded Library Range Reads, Pinned to One Returned Cut and Verified Digest. */
export async function readFileReference(
  session: SessionIdentity,
  file: NonNullable<Parameters<typeof rpc.filesRead>[1]["file"]>,
  signal?: AbortSignal,
  maxBytes = NATIVE_CONTENT_BYTES,
): Promise<Uint8Array> {
  const length = safeNumber(required(file.length, "Read File Length"), "Read File Length");
  if (length > maxBytes || required(file.sha256, "Read File Digest").length !== 32)
    throw new Error("Read File: Content Exceeds Its Budget or Has No Digest");
  const selected = await rpc.filesGet(session, { file });
  let at = required(selected.resolvedAt, "Read File Cut");
  const chunkBytes = safeNumber(selected.chunkBytes, "Read File Chunk Bound");
  const result = new Uint8Array(length);
  for (let offset = 0; offset < length; ) {
    if (!session.isCurrent() || signal?.aborted) throw new Error("Read File: Transfer Cancelled");
    const reply = await rpc.filesRead(session, {
      file,
      offset: BigInt(offset),
      maxBytes: BigInt(Math.min(ARTIFACT_WINDOW_BYTES, chunkBytes, length - offset)),
      at,
    });
    const cut = required(reply.resolvedAt, "Read File Cut");
    if (
      (at && cutKey(at) !== cutKey(cut)) ||
      reply.totalLength !== BigInt(length) ||
      cutKey(reply.sha256) !== cutKey(file.sha256) ||
      !reply.data.length ||
      reply.data.length > Math.min(ARTIFACT_WINDOW_BYTES, chunkBytes, length - offset)
    )
      throw new Error("Read File: Invalid Range, Digest or Retained Cut");
    at = cut;
    result.set(reply.data, offset);
    offset += reply.data.length;
  }
  if (
    (await sha256Hex(result)) !== [...required(file.sha256, "Read File Digest")].map((byte) => byte.toString(16).padStart(2, "0")).join("")
  )
    throw new Error("Read File: SHA-256 Mismatch");
  return result;
}
