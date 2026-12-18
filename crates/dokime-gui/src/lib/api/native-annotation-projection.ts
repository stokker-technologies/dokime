/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Shared Native Response Projection
 */

/* === Imports === */

import type * as hostModel from "@generated/host/model";

import type { Wire } from "@/lib/rpc/canonical";

import type { OperatorNote } from "@/lib/types";

import { Severity } from "@generated/host/model";

import { timestampIso } from "@/lib/api/native-values";

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

export type NativeOperatorNote = Wire<hostModel.NotesListResponse["notes"][number]>;

/* === Classes === */

/* === Public Functions === */

export function mapNativeNote(note: NativeOperatorNote): OperatorNote {
  const timestamp = timestampIso(note.createdAt);
  if (!timestamp) throw new Error(`Native note ${note.noteId} has no valid creation timestamp.`);
  return {
    note_id: note.noteId,
    author: note.author ?? null,
    text: note.message,
    timestamp,
    scope: note.scope ?? null,
  };
}

/* === Private Functions === */

/* === Entry Point === */
