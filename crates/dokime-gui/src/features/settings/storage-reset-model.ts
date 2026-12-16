/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Visibility of the Local Storage Back Up and Reset. */

/* === Local Imports === */

import type { BackendOwnership } from "@/lib/desktop/session";

/* === Types === */

export type StorageResetContext = {
  /** Whether this window runs inside the desktop shell. */
  desktop: boolean;
  ownership: BackendOwnership | null | undefined;
  /** The data directory the backend reports, which the dialog names. */
  directory: string | null | undefined;
};

/* === Public Functions === */

/** Whether Settings offers the Back Up and Reset at all. */
export function storageResetAvailable(context: StorageResetContext): boolean {
  return (
    context.desktop &&
    context.ownership === "owned_local" &&
    typeof context.directory === "string" &&
    context.directory.length > 0
  );
}
