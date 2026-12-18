<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { ChevronRight } from "@lucide/svelte";
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";
  import { cn } from "../../lib/utils";

  let {
    title,
    description,
    actions,
    collapsed,
    class: style,
    children,
    ...rest
  }: Omit<HTMLAttributes<HTMLElement>, "title" | "children"> & {
    title?: string;
    description?: string;
    actions?: Snippet;
    /** Renders the section as a disclosure whose heading toggles its body; `true` starts it closed. */
    collapsed?: boolean;
    class?: string;
    /** At most one card or table: a section never stacks framed blocks. */
    children: Snippet;
  } = $props();
  const collapsible = $derived(collapsed !== undefined);
  const heading = $props.id();
</script>

<!-- A Page Section: a Large Title Over a Muted Subtitle, Then Its One Body. No Divider Lines. -->
<svelte:element
  this={collapsible ? "details" : "section"}
  {...rest}
  class={cn("group/section block min-w-0", style)}
  open={collapsible ? !collapsed : undefined}
  aria-labelledby={title && !collapsible ? heading : undefined}
>
  {#if title || description || actions}
    <svelte:element
      this={collapsible ? "summary" : "header"}
      class={cn("flex flex-wrap items-end gap-x-4 gap-y-2", collapsible && "cursor-pointer list-none [&::-webkit-details-marker]:hidden")}
    >
      <div class="min-w-48 flex-1">
        {#if title}
          <h2 id={heading} class="flex items-center gap-2 text-lg leading-tight font-semibold">
            {#if collapsible}
              <ChevronRight
                aria-hidden="true"
                class="size-4 shrink-0 text-muted-foreground transition-transform group-open/section:rotate-90"
              />
            {/if}
            {title}
          </h2>
        {/if}
        {#if description}
          <p class={cn("mt-1 text-sm text-pretty text-muted-foreground", collapsible && "pl-6")}>{description}</p>
        {/if}
      </div>
      {#if actions}
        <div class="flex shrink-0 flex-wrap items-center gap-2">{@render actions()}</div>
      {/if}
    </svelte:element>
  {/if}
  <div class={cn("min-w-0", (title || description || actions) && "mt-3", collapsible && "pl-6")}>{@render children()}</div>
</svelte:element>
