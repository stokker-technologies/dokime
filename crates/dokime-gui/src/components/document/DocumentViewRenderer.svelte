<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script module lang="ts">
  import type { Snippet } from "svelte";
  import type { DocumentViewCard, DocumentViewNode, DocumentViewPayload, DocumentViewSectionNode, Metadata } from "../../lib/types";

  export type DocumentBlockChrome = "normal" | "embedded" | "flat";
  export type DocumentSectionChrome = "plain" | "grouped";

  export type DocumentViewRendererProps = {
    document: DocumentViewPayload | null | undefined;
    renderCard: Snippet<[DocumentViewCard, Metadata | null]>;
    cardAction?: Snippet<[DocumentViewCard]>;
    hasCardAction?: (card: DocumentViewCard) => boolean;
    sectionAction?: Snippet<[string]>;
    hasSectionAction?: (sectionId: string) => boolean;
    cardFilter?: (card: DocumentViewCard) => boolean;
    cardChrome?: (card: DocumentViewCard) => DocumentBlockChrome;
    emptyMessage?: string;
    sectionChrome?: DocumentSectionChrome;
    onRetry?: (cardId?: string) => void;
  };

  function layoutNodeKey(node: DocumentViewNode): string {
    return node.type === "card" ? `card:${node.card_id}` : `${node.type}:${node.node_id}`;
  }

  function normalizedLabel(value: string): string {
    return value
      .toLowerCase()
      .replaceAll(/[\s_-]+/g, " ")
      .trim();
  }
</script>

<script lang="ts">
  import { ChevronRight } from "@lucide/svelte";
  import {
    documentCardForPlacement,
    documentCardLayoutAttributes,
    documentCardLayoutStyle,
    documentGridStyle,
    documentNodeHasCards,
  } from "../../lib/document-layout";
  import { failureOf } from "../../lib/notification-details";
  import { cn } from "../../lib/utils";
  import ErrorCard from "../ErrorCard.svelte";

  let {
    document,
    renderCard,
    cardAction,
    hasCardAction,
    sectionAction,
    hasSectionAction,
    cardFilter = () => true,
    cardChrome = (card) => (card.kind === "plots" ? "flat" : "normal"),
    emptyMessage = "This document does not currently expose any cards.",
    sectionChrome = "plain",
    onRetry,
  }: DocumentViewRendererProps = $props();

  const cardMap = $derived(new Map(document?.cards.map((card) => [card.card_id, card]) ?? []));
  const nodes = $derived(visibleNodes(document?.layout.nodes ?? []));
  const sectionHeading = "grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-2";
  const descriptionStyle = "text-sm text-muted-foreground [overflow-wrap:anywhere]";
  /** Sections the reader opened or closed, by node id; the rest keep the author's starting state. */
  let toggled = $state<Record<string, boolean>>({});

  function isOpen(node: DocumentViewSectionNode): boolean {
    return toggled[node.node_id] ?? !startsClosed(node);
  }

  /** Sections the author closed, and every section holding plots: a plot draws and reads only once its section opens. */
  function startsClosed(node: DocumentViewSectionNode): boolean {
    return Boolean(node.collapsed) || node.children.some(holdsPlots);
  }

  /** A plot placed directly or inside a layout grid, but not in a nested section, which opens on its own. */
  function holdsPlots(node: DocumentViewNode): boolean {
    if (node.type === "grid") return node.children.some(holdsPlots);
    return node.type === "card" && documentCardForPlacement(cardMap, node)?.kind === "plots";
  }

  function toggle(node: DocumentViewSectionNode): void {
    toggled[node.node_id] = !isOpen(node);
  }

  function visibleNodes(nodes: DocumentViewNode[]): DocumentViewNode[] {
    return nodes.filter((node) => documentNodeHasCards(node, cardMap, cardFilter));
  }

  function sameTitleCard(node: DocumentViewSectionNode): DocumentViewCard | null {
    const child = node.children[0];
    if (node.children.length !== 1 || child.type !== "card") {
      return null;
    }
    const card = documentCardForPlacement(cardMap, child);
    if (!card || normalizedLabel(node.metadata.label) !== normalizedLabel(card.title)) {
      return null;
    }
    // A Flat Card Has No Header to Toggle, So a Section That Starts Closed Keeps Its Own.
    return startsClosed(node) && cardChrome(card) === "flat" ? null : card;
  }
</script>

{#snippet sectionControl(sectionId: string)}
  {#if sectionAction && (hasSectionAction?.(sectionId) ?? true)}
    <div class="flex min-w-0 items-center">{@render sectionAction(sectionId)}</div>
  {/if}
{/snippet}

<!-- The Heading Itself Toggles Its Section; the Title Text Inherits the Heading's Scale. -->
{#snippet disclosure(node: DocumentViewSectionNode, bodyId: string)}
  <button
    type="button"
    class="flex w-fit max-w-full min-w-0 cursor-pointer items-center gap-2 text-left"
    aria-expanded={isOpen(node)}
    aria-controls={bodyId}
    onclick={() => toggle(node)}
  >
    <ChevronRight
      aria-hidden="true"
      class={cn("size-4 shrink-0 text-muted-foreground transition-transform", isOpen(node) && "rotate-90")}
    />
    <span class="min-w-0 truncate">{node.metadata.label}</span>
  </button>
{/snippet}

{#snippet cardBlock(card: DocumentViewCard, parent: Metadata | null, folded?: DocumentViewSectionNode, tracks?: number)}
  {@const chrome = cardChrome(card)}
  {@const foldedSectionId = folded?.metadata.identifier}
  {@const open = !folded || isOpen(folded)}
  {@const bodyId = `document-card-body-${card.card_id}`}
  {@const useCardAction = cardAction && (hasCardAction?.(card) ?? true)}
  {@const spans = documentCardLayoutAttributes(card.layout)}
  <section
    class={cn(
      "document-card grid min-w-0",
      chrome === "normal" && "gap-3 rounded-lg border bg-background/60 p-3",
      chrome === "embedded" && "gap-3",
      chrome === "flat" && "gap-2",
    )}
    {...spans}
    data-density={card.layout.density}
    style={documentCardLayoutStyle(card.layout, spans, tracks)}
  >
    {#if chrome !== "flat"}
      <header class={cn("grid min-w-0 gap-1", chrome === "embedded" && "px-1")}>
        {#if useCardAction || foldedSectionId !== undefined}
          <div class={sectionHeading}>
            {#if folded}
              <h5 class="min-w-0 text-sm font-semibold">{@render disclosure(folded, bodyId)}</h5>
            {:else}
              <h5 class="truncate text-sm font-semibold">{card.title}</h5>
            {/if}
            <div class="-my-0.5 flex items-center">
              {#if useCardAction && cardAction}
                {@render cardAction(card)}
              {:else if foldedSectionId !== undefined}
                {@render sectionControl(foldedSectionId)}
              {/if}
            </div>
          </div>
        {:else}
          <h5 class="truncate text-sm font-semibold">{card.title}</h5>
        {/if}
        {#if card.metadata?.description}
          <p class={cn(descriptionStyle, folded && "pl-6")}>{card.metadata.description}</p>
        {/if}
      </header>
    {/if}
    <!-- A Closed Section Mounts None of Its Content, So Large Documents Only Read What Is Open. -->
    {#if open}
      <div id={bodyId} class="grid min-w-0 gap-3">
        {#if card.refreshing}
          <p role="status" class="text-xs text-muted-foreground">Refreshing…</p>
        {/if}
        {@render renderCard(card, parent)}
      </div>
    {/if}
  </section>
{/snippet}

{#snippet layoutNode(node: DocumentViewNode, parent: Metadata | null, tracks?: number)}
  {#if node.type === "card"}
    {@const card = documentCardForPlacement(cardMap, node)}
    {#if card && cardFilter(card)}
      {@render cardBlock(card, parent, undefined, tracks)}
    {/if}
  {:else if node.type === "grid"}
    <!-- A Layout Is Borderless: It Only Arranges Its Cards, So a Section Keeps One Level of Card Chrome. -->
    {@const children = visibleNodes(node.children)}
    {@const spans = documentCardLayoutAttributes(node.layout)}
    {#if children.length}
      <div
        class="document-card document-layout grid min-w-0 gap-3"
        {...spans}
        data-layout-id={node.node_id}
        style={`${documentCardLayoutStyle(node.layout, spans, tracks)};${documentGridStyle(node.widths)}`}
      >
        {#each children as child (layoutNodeKey(child))}
          {@render layoutNode(child, parent, Math.max(1, node.widths.length))}
        {/each}
      </div>
    {/if}
  {:else}
    {@const folded = sameTitleCard(node)}
    {#if folded}
      {#if cardFilter(folded)}
        {@render cardBlock(folded, node.metadata, node)}
      {/if}
    {:else}
      {@const children = visibleNodes(node.children)}
      {@const chrome = sectionChrome === "plain" && node.metadata.tags?.includes("chrome:grouped") ? "grouped" : sectionChrome}
      {@const open = isOpen(node)}
      {@const bodyId = `document-section-body-${node.node_id}`}
      {#if children.length || node.unavailable || node.loading}
        <section
          class={cn(
            "col-span-full grid min-w-0",
            chrome === "grouped"
              ? "gap-4 rounded-lg border border-border/70 border-l-4 border-l-primary/70 bg-muted/15 px-4 py-3"
              : "gap-3",
          )}
          data-section-id={node.metadata.identifier}
        >
          <header class="grid min-w-0 gap-1">
            <div class={sectionHeading}>
              <h4 class="document-section-title min-w-0">{@render disclosure(node, bodyId)}</h4>
              {@render sectionControl(node.metadata.identifier)}
            </div>
            {#if node.metadata.description}
              <p class={cn(descriptionStyle, "pl-6")}>{node.metadata.description}</p>
            {/if}
          </header>
          {#if !open}
            <!-- Closed: Nothing Below the Header Mounts. -->
          {:else if node.unavailable}
            <ErrorCard failure={failureOf(node.unavailable, node.metadata.label)} {onRetry} />
          {:else if node.loading}
            <p role="status" class="text-sm text-muted-foreground">Loading…</p>
          {:else}
            {#if node.refreshing}
              <p role="status" class="text-xs text-muted-foreground">Refreshing…</p>
            {/if}
            <div id={bodyId} class="document-grid grid min-w-0 grid-cols-1 gap-3 md:grid-cols-12">
              {#each children as child (layoutNodeKey(child))}
                {@render layoutNode(child, node.metadata)}
              {/each}
            </div>
          {/if}
        </section>
      {/if}
    {/if}
  {/if}
{/snippet}

{#if document}
  <div class="grid min-w-0 gap-6">
    {#each nodes as node (layoutNodeKey(node))}
      {@render layoutNode(node, null)}
    {:else}
      <div class="grid min-h-48 place-items-center gap-2 rounded-lg border border-dashed bg-muted/15 px-6 py-8 text-center">
        <strong class="text-base font-semibold">No Content In This Document Yet</strong>
        <p class="max-w-2xl text-sm text-muted-foreground">{emptyMessage}</p>
      </div>
    {/each}
  </div>
{:else}
  <p class="text-sm text-muted-foreground">No document has been resolved for the selected scope yet.</p>
{/if}
