/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Local Imports === */

import { commands } from "@/lib/desktop/commands";
import { isTauriDesktop } from "@/lib/surface-environment";

/* === Public Functions === */

export async function openLocalPath(path: string | null | undefined): Promise<boolean> {
  const trimmed = path?.trim();
  if (!trimmed || !isTauriDesktop()) {
    return false;
  }
  await commands.desktopOpenPath(trimmed);
  return true;
}

/** Open a web page a plugin named, such as a sign-in page; only https links, or http on this machine, open. */
export async function openWebLink(link: string): Promise<boolean> {
  let url: URL;
  try {
    url = new URL(link);
  } catch {
    return false;
  }
  const loopback = url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if ((url.protocol !== "https:" && !loopback) || url.username || url.password) {
    return false;
  }
  if (isTauriDesktop()) {
    await commands.desktopOpenTarget(url.href);
  } else {
    window.open(url.href, "_blank", "noopener,noreferrer");
  }
  return true;
}
