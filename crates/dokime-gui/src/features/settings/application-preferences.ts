/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/**
 * Scoped Settings State
 */

/* === Imports === */

import type { ApplicationSettings, PreferencesSnapshot, SettingsScope } from "@generated/typescript/application-settings";
import type { QueryClient } from "@tanstack/svelte-query";
import type { ConnectedSession } from "@/app/native-session/session";
import { preferencesCommands } from "@/lib/desktop/settings";
import { uiStore } from "@/stores/ui-store";

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Re-Exports === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Public Functions === */

export function preferencesKey(scope: SettingsScope, generation?: string) {
  return ["settings", "preferences", scope, scope === "local" ? "local" : (generation ?? "offline")] as const;
}

export function preferencesQuery(scope: SettingsScope, session: ConnectedSession | null) {
  return {
    queryKey: preferencesKey(scope, session?.identity.generation),
    queryFn: () => preferencesCommands.desktopSettingsRead(scope),
    retry: false,
  };
}

export function preferencesMutation(scope: SettingsScope, session: ConnectedSession | null, client: QueryClient) {
  return {
    mutationFn: ({ previous, settings }: { previous: PreferencesSnapshot; settings: ApplicationSettings }) =>
      preferencesCommands.desktopSettingsUpdate(scope, { expected_revision: previous.revision, settings }),
    onSuccess: (snapshot: PreferencesSnapshot) => {
      client.setQueryData(preferencesKey(scope, session?.identity.generation), snapshot);
      if (scope === "local") {
        uiStore.getState().setUiState({ density: snapshot.settings.appearance.density });
      }
      void client.invalidateQueries({ queryKey: ["settings", "application"] });
      // A Local Backend Resolves Both Scopes To The Same Revision.
      void client.invalidateQueries({ queryKey: ["settings", "preferences"] });
    },
  };
}

/* === Private Functions === */

/* === Entry Point === */
