<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { Settings, SettingValues } from "./installed-plugin-contracts";
  import PluginSettingField from "./PluginSettingField.svelte";

  let {
    schema,
    values,
    only,
    onSubmit,
  }: {
    schema: Settings;
    values: SettingValues;
    /** Show only these settings, in this order, such as the ones a plugin page's section names. */
    only?: string[];
    onSubmit: (values: SettingValues) => Promise<void>;
  } = $props();
  const declared = $derived((schema.contributions ?? []).filter((entry) => entry.kind === "setting"));
  const fields = $derived(only ? only.flatMap((name) => declared.filter((entry) => entry.declaration.name === name)) : declared);
  let writing = Promise.resolve();

  function submit(name: string, value: SettingValues[string]) {
    const save = writing.then(() => onSubmit({ [name]: value }));
    writing = save.catch(() => undefined);
    return save;
  }
</script>

{#each fields as { declaration } (declaration.name)}
  <PluginSettingField field={declaration} value={values[declaration.name]} onSave={(value) => submit(declaration.name, value)} />
{:else}
  <p class="px-4 py-3 text-sm text-muted-foreground">This program has no configurable settings.</p>
{/each}
