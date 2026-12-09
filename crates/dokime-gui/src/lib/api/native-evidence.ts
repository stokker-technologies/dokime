/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Native captured-record adapters for the original routed UI. */

/* === External Imports === */

import { executionSchemas } from "@/lib/host/schemas";
import { required } from "@/lib/rpc/canonical";
import type { EvidenceScope, ExecutionDetail } from "@generated/host/model";
import type { CapturedRecord, RecordPage } from "@/lib/api/native-record-projection";

/* === Local Imports === */

import { decodeFrozenRecords, mapNativeRecord } from "@/lib/api/native-record-projection";

import * as rpc from "@/lib/host/client";
import { nativeRecordScope } from "@/lib/host/values";
import type { Wire } from "@/lib/rpc/canonical";

type Cursor = NonNullable<RecordPage["resolvedAt"]>;

import type { NativeStream, SessionIdentity } from "@/lib/rpc/transport";
import type { HubRecord } from "@/lib/types";
import { mapBounded } from "@/lib/api/native-values";

/* === Canonical Types === */

/* === Constants === */

const GUI_RECORD_TAIL_ITEMS = 1_000;

/**
 * How many of a scope's latest records the GUI holds: the server's page
 * bound, so the tail arrives in one call and later records append from the
 * record stream instead of a fresh replay.
 */
export const RECORD_TAIL = GUI_RECORD_TAIL_ITEMS;

/** Each Connection's Execution Details, Read Once per Execution to Decode Its Records. */
const executionDetails = new Map<string, Map<string, Promise<Wire<ExecutionDetail>>>>();

/* === Public API === */

/** A scope's latest records, the cursor its live tail continues from, and how many records the scope holds. */
export type RecordTail = { records: HubRecord[]; cursor: Cursor | null; total: number };

/**
 * The latest `RECORD_TAIL` records of one scope, oldest first, in one call.
 *
 * The host reads the newest records itself and returns them with the cut it
 * read at and the scope's count there; `openNativeRecordStream` continues from
 * that cursor.
 */
export async function fetchNativeRecordTail(session: SessionIdentity, scope: Wire<EvidenceScope> | null): Promise<RecordTail> {
  const reply = await rpc.evidenceRecordsList(session, {
    scope: nativeRecordScope(scope),
    selection: { scope: scope ?? undefined, recordTypes: [], sources: [], severities: [] },
    latest: true,
    page: { pageSize: RECORD_TAIL, pageToken: "" },
  });
  const cursor = required(reply.resolvedAt, "Read Records Cut");
  return { cursor, records: await decodeRecords(session, reply.records), total: Number(reply.count) };
}

/**
 * The tail after `appended`, keeping only the latest `RECORD_TAIL` records and
 * counting each new one, and the `unseen` ones dropped before they arrived. A
 * record the tail already holds is not appended twice, so a stream that
 * overlaps a re-read tail never duplicates a row.
 */
export function appendRecordTail(tail: RecordTail, appended: readonly HubRecord[], cursor: Cursor | null, unseen = 0): RecordTail {
  const held = new Set(tail.records.map((record) => record.record_id));
  const fresh = appended.filter((record) => !held.has(record.record_id));
  const records = fresh.length ? [...tail.records, ...fresh].slice(-RECORD_TAIL) : tail.records;
  return { cursor: cursor ?? tail.cursor, records, total: tail.total + fresh.length + unseen };
}

/* === Streams === */

/** A record subscription owned by the connection that opened it. */
export interface NativeEvidenceSession extends SessionIdentity {
  own(dispose: () => void): () => void;
}

/**
 * A scope's live tail: `Evidence.Records.Watch` for one scope from `after`,
 * already projected. The frames arrive as pages, and each page is handed on
 * whole, with the cursor it was read through, so a holder appends once per
 * page rather than per record.
 */
export async function openNativeRecordStream(
  session: NativeEvidenceSession,
  scope: Wire<EvidenceScope> | null,
  after?: Cursor | null,
): Promise<NativeStream<{ records: HubRecord[]; cursor: Cursor | null }>> {
  const reader = await rpc.evidenceRecordsWatch(session, {
    scope: nativeRecordScope(scope),
    selection: { scope: scope ?? undefined, recordTypes: [], sources: [], severities: [] },
    at: after ?? undefined,
  });
  let settled = false;
  let cancelPromise: Promise<void> | undefined;
  const cancelReader = (): Promise<void> => {
    cancelPromise ??= reader.cancel();
    return cancelPromise;
  };
  const release = session.own(() => {
    if (!settled) void cancelReader().catch(() => undefined);
  });
  let released = false;
  const releaseOnce = () => {
    if (!released) {
      released = true;
      release();
    }
  };
  const forward = (async function* () {
    let exhausted = false;
    try {
      for await (const page of reader) {
        const records = await decodeRecords(session, page.records);
        if (page.resyncRequired) throw new Error(`Watch Records: ${page.resyncRequired.message}; Refresh the Record Tail`);
        yield { cursor: page.resolvedAt ?? null, records };
      }
      exhausted = true;
    } finally {
      if (!exhausted) await cancelReader().catch(() => undefined);
      settled = true;
      releaseOnce();
    }
  })();
  return {
    cancel: async () => {
      if (settled) return;
      await cancelReader();
      settled = true;
      releaseOnce();
    },
    [Symbol.asyncIterator]: () => forward,
  };
}

/* === Mapping === */

async function decodeRecords(session: SessionIdentity, records: CapturedRecord[]): Promise<HubRecord[]> {
  return mapBounded(records, async (record) => {
    if (!session.isCurrent()) throw new Error("Read Records: Owning Connection Changed");
    if (record.recordType === "dokime.log") {
      return decodeFrozenRecords([record])[0];
    }
    // A Record Whose Payload Cannot Be Decoded Still Shows, With Why, Instead of Emptying the Whole Tail.
    try {
      const detail = await executionDetail(session, required(record.scope?.executionId, "Read Record Execution Identity"));
      const registry = await executionSchemas(session).get(session, detail);
      return decodeFrozenRecords([record], registry, detail.schemas?.records)[0];
    } catch (error) {
      if (!session.isCurrent()) throw error;
      return mapNativeRecord(record, { decode_error: error instanceof Error ? error.message : String(error) });
    }
  });
}

/** An Execution's Frozen Schemas Never Change, So Its Detail Is Read Once per Connection. */
function executionDetail(session: SessionIdentity, name: string): Promise<Wire<ExecutionDetail>> {
  let details = executionDetails.get(session.generation);
  if (!details) {
    details = new Map();
    executionDetails.clear();
    executionDetails.set(session.generation, details);
  }
  const held = details;
  const existing = held.get(name);
  if (existing) return existing;
  const read = rpc.executionsGet(session, { name }).then((reply) => required(reply.execution, "Read Record Execution"));
  held.set(name, read);
  void read.catch(() => {
    if (held.get(name) === read) held.delete(name);
  });
  return read;
}
