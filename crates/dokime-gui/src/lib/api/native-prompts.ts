/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Native prompt adapters for the original routed UI. */

/* === Local Imports === */

import { mapNativePrompts } from "@/lib/api/native-prompt-projection";
import { NATIVE_MAX_PAGES, NATIVE_PAGE_SIZE, NativeApiLimitError, nowIso, timestampIso } from "@/lib/api/native-values";
import * as rpc from "@/lib/host/client";
import { jsonToNativeValue } from "@/lib/host/values";
import { cutKey, required } from "@/lib/rpc/canonical";
import type { SessionIdentity } from "@/lib/rpc/transport";
import type { CommandReceipt, PromptRequest } from "@/lib/types";

/* === Public API === */

export async function fetchNativePendingPrompts(
  session: SessionIdentity,
  options: { cycleId?: string | null; executionId?: string | null } = {},
): Promise<PromptRequest[]> {
  const reply = await rpc.promptsList(session, {
    pendingOnly: true,
    ...(options.cycleId ? { cycleId: options.cycleId } : {}),
    ...(options.executionId ? { executionId: options.executionId } : {}),
  });
  return mapNativePrompts(reply.prompts);
}

/** A cycle's prompts, asked and answered, read page by page at one cut. */
export async function fetchNativePrompts(session: SessionIdentity, cycleId: string): Promise<PromptRequest[]> {
  const prompts: PromptRequest[] = [];
  let pageToken = "";
  let at: Parameters<typeof rpc.promptsList>[1]["at"];
  const tokens = new Set<string>();
  for (let index = 0; index < NATIVE_MAX_PAGES; index++) {
    const reply = await rpc.promptsList(session, { cycleId, pendingOnly: false, at, page: { pageSize: NATIVE_PAGE_SIZE, pageToken } });
    const cut = required(reply.resolvedAt, "Read Prompts Cut");
    if (at && cutKey(at) !== cutKey(cut)) throw new Error("Read Prompts: Retained Cut Changed");
    at = cut;
    prompts.push(...mapNativePrompts(reply.prompts));
    if (!reply.nextPageToken) return prompts;
    if (tokens.has(reply.nextPageToken)) throw new NativeApiLimitError("Read Prompts", "Repeated Page Token");
    pageToken = reply.nextPageToken;
    tokens.add(pageToken);
  }
  throw new NativeApiLimitError("Read Prompts", "Page Budget Reached");
}

export async function respondNativePrompt(
  session: SessionIdentity,
  correlationId: string,
  action: string,
  values: Record<string, unknown>,
): Promise<CommandReceipt> {
  const reply = await rpc.promptsAnswersCreate(session, {
    parent: correlationId,
    action,
    values: { values: Object.fromEntries(Object.entries(values).map(([key, value]) => [key, jsonToNativeValue(value)])) },
    accepted: !["abort", "cancel"].includes(action),
    requestId: crypto.randomUUID(),
  });
  const answer = required(reply.answer, "Answer Prompt");
  const receipt = required(reply.receipt, "Answer Prompt Receipt");
  const acceptedAt = timestampIso(answer.submittedAt) ?? nowIso();
  return {
    command_id: receipt.requestId,
    kind: "prompt.response",
    target_id: correlationId,
    status: "applied",
    accepted_at: acceptedAt,
    updated_at: acceptedAt,
    result: { accepted: receipt.completed },
  };
}
