<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Section from "../../components/ui/Section.svelte";

  let {
    title,
    description,
    actions,
    children,
    footer,
    class: style,
  }: {
    title?: string;
    description?: string;
    actions?: Snippet;
    children: Snippet;
    footer?: Snippet;
    class?: string;
  } = $props();
</script>

<!-- One Settings Section: Its Title Above, Its Rows in One Card. -->
<Section {title} {description} {actions} class={style}>
  <div class="flex min-w-0 flex-col overflow-hidden rounded-lg border bg-card text-card-foreground">
    <div class="flex-1 divide-y">{@render children()}</div>
    {#if footer}
      <footer class="border-t px-4 py-3">{@render footer()}</footer>
    {/if}
  </div>
</Section>
