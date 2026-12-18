/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/*
 * How pending prompts are ranked and coloured wherever they are counted, and
 * how a node's prompt queue reads.
 *
 * The queue answers in the order the run asked: oldest first, the first one
 * open, the rest waiting read-only below it, and the answered ones collapsed
 * into one row each beneath the queue, read back from the host's prompt list.
 *
 * The banner, the cycle header and the navigation entry read the same order
 * and the same tone, so the most urgent question is the first one an operator
 * meets everywhere. The level scale is the record severity scale, and the tone
 * follows the contract's own `tone_for`: Info is the info tone, not the muted
 * neutral a record row falls back to, because a prompt always wants an answer.
 */

/* === Local Imports === */

import type { EvidenceScope } from "@generated/host/model";
import { NativeNumberValue } from "@/lib/api/native-values";
import { formatRecordValue } from "@/lib/record-display";
import type { Wire } from "@/lib/rpc/canonical";
import type { PromptRequest, PromptResponse, Severity } from "@/lib/types";

/* === Types === */

/** The fields a prompt needs to be ranked; `PromptRequest` satisfies it. */
export type RankedPrompt = {
  correlation_id: string;
  created_at: string;
  level: Severity;
};

/** The owner fields that decide whether a prompt can still be answered. */
export type ScopedPrompt = {
  scope?: Wire<EvidenceScope> | null;
};

/** What the workspace knows about the prompt owners it shows. */
export type PromptOwners = {
  /** Whether the cycle has ended: completed, failed, stopped or interrupted. */
  cycleUnavailable: boolean;
  /** Whether the named execution still runs; unknown executions do not. */
  executionActive: (executionId: string) => boolean;
};

/** One answered prompt, as the queue's history row prints it. */
export type AnsweredPrompt = {
  promptId: string;
  question: string;
  answer: string;
  at: string;
};

/* === Constants === */

const LEVEL_RANK: Record<Severity, number> = {
  error: 3,
  warning: 2,
  info: 1,
  debug: 0,
};

/* === Public Functions === */

/**
 * Most urgent first; within a level the oldest first, because it has waited
 * longest; then by id, so two prompts asked in the same instant never swap.
 */
export function orderPendingPrompts<T extends RankedPrompt>(prompts: readonly T[]): T[] {
  return [...prompts].sort(
    (left, right) =>
      LEVEL_RANK[right.level] - LEVEL_RANK[left.level] ||
      createdAtMs(left) - createdAtMs(right) ||
      left.correlation_id.localeCompare(right.correlation_id),
  );
}

/** The level that colours a count of these prompts, or `null` for none. */
export function highestPromptLevel(prompts: readonly RankedPrompt[]): Severity | null {
  return orderPendingPrompts(prompts)[0]?.level ?? null;
}

/**
 * The prompts an operator can still answer here.
 *
 * The runtime settles a prompt in the transaction that seals its owner, so the
 * pending list already omits it; this is the same rule held at the edge, so a
 * list read a moment before the owner sealed never offers Respond. An
 * execution's prompt lives while that execution runs, a cycle's until the
 * cycle becomes unavailable.
 */
export function answerablePrompts<T extends ScopedPrompt>(prompts: readonly T[], owners: PromptOwners): T[] {
  return prompts.filter((prompt) => {
    const executionId = prompt.scope?.executionId;
    return executionId ? owners.executionActive(executionId) : !owners.cycleUnavailable;
  });
}

/** The queue's order: the run asked the oldest first, so it is answered first. */
export function queuePrompts<T extends RankedPrompt>(prompts: readonly T[]): T[] {
  return [...prompts].sort(
    (left, right) => createdAtMs(left) - createdAtMs(right) || left.correlation_id.localeCompare(right.correlation_id),
  );
}

/** The answered prompts among a host's prompt list, oldest first, each read back from its own response. */
export function answeredPrompts(prompts: readonly PromptRequest[]): AnsweredPrompt[] {
  return prompts
    .flatMap((prompt) =>
      prompt.response
        ? [
            {
              answer: answerText(prompt.response, prompt),
              at: prompt.response.responded_at,
              promptId: prompt.correlation_id,
              question: prompt.title,
            },
          ]
        : [],
    )
    .sort((left, right) => Date.parse(left.at) - Date.parse(right.at));
}

export function pendingPromptCountLabel(count: number): string {
  return `${count} ${count === 1 ? "prompt" : "prompts"} waiting`;
}

/* === Private Functions === */

/** An unreadable timestamp sorts last within its level rather than first. */
function createdAtMs(prompt: RankedPrompt): number {
  const parsed = Date.parse(prompt.created_at);
  return Number.isFinite(parsed) ? parsed : Number.POSITIVE_INFINITY;
}

/** A response's values under their field labels or, without any, the label of the action it took. */
function answerText({ action, values }: PromptResponse, { actions, fields }: PromptRequest): string {
  const entries = Object.entries(values);
  if (entries.length) {
    return entries
      .map(([name, value]) => `${fields.find((field) => field.name === name)?.label || name}: ${answerValue(value)}`)
      .join(" · ");
  }
  const label = actions.find((item) => item.id === action)?.label;
  return label || (action ? action.charAt(0).toUpperCase() + action.slice(1).replaceAll(/[_-]+/g, " ") : "Answered");
}

function answerValue(value: unknown): string {
  if (typeof value === "boolean") {
    return value ? "Yes" : "No";
  }
  if (value === null || value === undefined) {
    return "-";
  }
  // A Number Reads as It Was Typed, Not Rounded for Display.
  return typeof value === "object" && !(value instanceof NativeNumberValue) ? formatRecordValue(value) : String(value);
}
