// Dokime — SPDX-License-Identifier: Apache-2.0

// Access-Owned Listener Projection for Desktop Settings.
import * as rpc from "@/lib/host/client";
import type { Wire } from "@/lib/rpc/canonical";
import type { SessionIdentity } from "@/lib/rpc/transport";

export type ListenerSettings = {
  address: string;
  enabled: boolean;
  certificateNames: string[];
};
export type ListenerStatus = {
  settings: ListenerSettings;
  revision?: Uint8Array;
  listeningAddress?: string;
  certificatePem?: string;
  error?: string;
  keyConfigured?: boolean;
  endpoints: { address: string; adapterName?: string }[];
};

export async function readNativeListener(session: SessionIdentity): Promise<ListenerStatus> {
  return projectListener(await rpc.accessListenerGet(session, {}));
}
export async function updateNativeListener(
  session: SessionIdentity,
  status: ListenerStatus,
  settings: ListenerSettings,
): Promise<ListenerStatus> {
  if (!status.revision?.byteLength) throw new Error("Save Remote Access: Refresh Its Listener Revision Before Saving");
  return projectListener(
    await rpc.accessListenerSet(session, {
      expectedRevision: status.revision,
      value: { enabled: settings.enabled, endpoint: settings.address, certificateNames: settings.certificateNames },
    }),
  );
}
export async function regenerateNativeCertificate(session: SessionIdentity): Promise<ListenerStatus> {
  const certificate = await rpc.accessCertificatesCreate(session, {});
  return { ...(await readNativeListener(session)), certificatePem: certificate };
}

function projectListener(reply: Wire<Awaited<ReturnType<typeof rpc.accessListenerGet>>>): ListenerStatus {
  const value = reply.value;
  if (!value || !reply.revision.byteLength) throw new Error("Read Remote Access: Host Omitted Its Applied Listener or Revision");
  const address = reply.boundEndpoint || undefined;
  return {
    settings: {
      address: value.endpoint,
      enabled: value.enabled,
      certificateNames: value.certificateNames,
    },
    revision: reply.revision,
    listeningAddress: address,
    endpoints: address ? [{ address }] : [],
  };
}
