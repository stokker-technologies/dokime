/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* Native File-Backed Delivery For Artifacts, Execution Files And Cycle Bundles. */

/* === Local Imports === */

import { commands } from "@/lib/desktop/commands";
import type { ArtifactSource, Delivered, DeliveryAction, DesktopSaveKind } from "@/lib/contracts/delivery";
import { isTauriDesktop } from "@/lib/surface-environment";
import { normalizeDeliveryError } from "@/lib/rpc/errors";
import type { SessionIdentity } from "@/lib/rpc/transport";
import { NativeApiUnsupportedError } from "@/lib/api/native-values";

/* === Types === */

export type NativeArtifactDeliveryRequest = {
  source: ArtifactSource;
  kind: DesktopSaveKind;
  filename: string;
  action: DeliveryAction;
};

/**
 * Stream one verified artifact, execution output, or sealed evidence bundle to a
 * native destination (the save dialog or the OS opener) without routing its
 * bytes through the webview. The native client verifies the server pull;
 * evidence follows the backend's declared archive limit. Inline document
 * byte limits do not apply to this file-backed transfer.
 */
export async function deliverNativeArtifact(session: SessionIdentity, request: NativeArtifactDeliveryRequest): Promise<boolean> {
  return (await deliverNativeContent(session, request)) !== null;
}

export async function deliverNativeContent(session: SessionIdentity, request: NativeArtifactDeliveryRequest): Promise<Delivered | null> {
  if (!isTauriDesktop()) {
    throw new NativeApiUnsupportedError("Deliver native artifact", "desktop_artifact_deliver (native verified content delivery)");
  }
  const filename = request.filename.trim();
  if (!filename) throw new Error("Native artifact delivery requires a filename.");
  assertCurrent(session);
  const delivered = await commands
    .desktopArtifactDeliver(session.generation, {
      source: request.source,
      kind: request.kind,
      filename,
      action: request.action,
    })
    .catch((error: unknown) => {
      throw normalizeDeliveryError(error);
    });
  assertCurrent(session);
  return delivered;
}

/** A Bounded PNG Thumbnail of One Verified Image Artifact; Audio and Video Open in the System Player. */
export async function nativeMediaThumbnail(session: SessionIdentity, source: ArtifactSource): Promise<Blob> {
  if (!isTauriDesktop()) {
    throw new NativeApiUnsupportedError("Preview native media", "desktop_media_thumbnail (native image thumbnail)");
  }
  assertCurrent(session);
  const bytes = await commands.desktopMediaThumbnail(session.generation, source);
  assertCurrent(session);
  return new Blob([bytes], { type: "image/png" });
}

/* === Private Functions === */

function assertCurrent(session: SessionIdentity): void {
  if (!session.isCurrent()) throw new Error("Native document delivery lost its owning connection.");
}
