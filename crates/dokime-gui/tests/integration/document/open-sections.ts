/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Third Party Imports
import { tick } from "svelte";

/* === Public Functions === */

/** Opens every closed document section, nested ones included, as a reader clicking each heading would. */
export async function openDocumentSections(host: Element): Promise<void> {
  for (;;) {
    const closed = [...host.querySelectorAll<HTMLButtonElement>('[data-section-id] > header button[aria-expanded="false"]')];
    if (closed.length === 0) return;
    for (const toggle of closed) toggle.click();
    await tick();
  }
}
