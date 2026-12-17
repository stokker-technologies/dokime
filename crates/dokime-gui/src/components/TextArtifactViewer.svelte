<!-- Dokime — SPDX-License-Identifier: Apache-2.0 -->
<script lang="ts">
  import { Dialog } from "bits-ui";
  import { CaseSensitive, ChevronDown, ChevronUp, Clipboard, Download, FileText, RefreshCw, Search } from "lucide-svelte";
  import { tick, untrack } from "svelte";
  import { followNativeArtifact, openNativeArtifactWindows } from "@/lib/api/native-content";
  import {
    type ArtifactFollowCursor,
    advanceFollowCursor,
    connectingFollowCursor,
    followTailOffset,
    pageArtifact,
  } from "@/lib/artifact-paging";
  import {
    appendBoundedText,
    detectTextArtifactLanguage,
    findTextMatches,
    formatTextArtifactContent,
    highlightTextLine,
    markTextTokens,
    shouldFollowArtifact,
    TEXT_ENCODINGS,
    TEXT_FILE_BUFFER_MAX_CHARS,
    TEXT_FILE_FOLLOW_TAIL_BYTES,
    TEXT_FILE_PREVIEW_BUDGET_BYTES,
    type TextFindMark,
    type TextEncoding,
    type TextFindRange,
    type TextHighlightKind,
    type TextMarkedToken,
  } from "@/lib/artifact-text";
  import { formatArtifactSize } from "@/lib/artifact-tree";
  import { artifactLabel } from "@/lib/dashboard";
  import type { NativeStream } from "@/lib/rpc/transport";
  import type { ArtifactFollowEvent, ArtifactIdentity, ArtifactRecord } from "@/lib/types";
  import { cn, occurrenceKeys } from "@/lib/utils";
  import type { ConnectedSession } from "../app/native-session/session";
  import { failureOf } from "../lib/notification-details";
  import { isHostReopen } from "../lib/rpc/errors";
  import ErrorCard from "./ErrorCard.svelte";
  import Button from "./ui/Button.svelte";
  import { buttonVariants } from "./ui/button-variants";
  import DialogContent from "./ui/DialogContent.svelte";
  import { inputClass } from "./ui/input-style";
  import SelectField from "./ui/SelectField.svelte";
  import Switch from "./ui/Switch.svelte";

  type TextViewerArtifact = Pick<
    ArtifactRecord,
    "artifact_id" | "downloadHref" | "href" | "label" | "path" | "size_bytes" | "stream_state"
  >;

  type Props = {
    session: ConnectedSession | null;
    artifact: TextViewerArtifact | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
  };

  /** What the status line says; every read ends in one of the settled states. */
  type ViewerStatus =
    | { kind: "loading" }
    | { kind: "live"; bytes: number }
    | { kind: "paused"; bytes: number }
    | { kind: "snapshot"; bytes: number; observed: number }
    | { kind: "finished"; bytes: number }
    | { kind: "error"; message: string; failure?: unknown };

  function requireSession(session: ConnectedSession | null) {
    if (!session) {
      throw new Error("Connect to a backend before opening the file.");
    }
    return session;
  }

  function describeStatus(status: ViewerStatus): string {
    switch (status.kind) {
      case "loading":
        return "Loading";
      case "live":
        return `Live · ${formatArtifactSize(status.bytes)}`;
      case "paused":
        return `Paused · ${formatArtifactSize(status.bytes)}`;
      case "snapshot":
        return `${formatArtifactSize(status.bytes)} of ${formatArtifactSize(status.observed)}`;
      case "finished":
        return `Finished · ${formatArtifactSize(status.bytes)}`;
      case "error":
        return status.message;
    }
  }

  /** A resumable follow is one that knows its identity and has not settled. */
  function resumable(cursor: ArtifactFollowCursor | null): cursor is ArtifactFollowCursor {
    return cursor?.identity != null && cursor.phase === "producing";
  }

  function tokenSignature(token: TextMarkedToken): string {
    return `${token.kind}:${token.mark}:${token.text}`;
  }

  function markClassName(mark: TextFindMark): string {
    switch (mark) {
      case "active":
        return "rounded-xs bg-orange-400 text-black outline outline-orange-600 dark:bg-orange-500";
      case "match":
        return "rounded-xs bg-amber-200 dark:bg-amber-500/40";
      default:
        return "";
    }
  }

  function tokenClassName(kind: TextHighlightKind): string {
    switch (kind) {
      case "boolean":
      case "null":
        return "text-violet-700 dark:text-violet-300";
      case "key":
        return "text-sky-700 dark:text-sky-300";
      case "level":
        return "font-semibold text-amber-700 dark:text-amber-300";
      case "number":
        return "text-emerald-700 dark:text-emerald-300";
      case "punctuation":
        return "text-muted-foreground";
      case "string":
        return "text-rose-700 dark:text-rose-300";
      case "timestamp":
        return "text-cyan-700 dark:text-cyan-300";
      default:
        return "";
    }
  }

  let { artifact, open, onOpenChange, session }: Props = $props();
  const artifactId = $derived(artifact?.artifact_id ?? null);
  const streamed = $derived(shouldFollowArtifact(artifact));
  const fileKey = $derived(artifactId ?? "");
  let followChoice = $state<{ fileKey: string; follow: boolean } | null>(null);
  const follow = $derived(followChoice?.fileKey === fileKey ? followChoice.follow : streamed);
  let text = $state("");
  let truncated = $state(false);
  let status = $state<ViewerStatus>({ kind: "loading" });
  let generation = $state(0);
  let copyStatus = $state<"idle" | "copied" | "failed">("idle");
  let wrap = $state(true);
  // The Encoding Choice Carries Across Files, Since One Tool Tends To Write Them All.
  let encoding = $state<TextEncoding>("utf-8");
  let codePane: HTMLElement | undefined = $state();
  let findInput: HTMLInputElement | undefined = $state();
  let findQuery = $state("");
  let matchCase = $state(false);
  let findCursor = $state(0);
  // Keep The Accepted Follow Position Across Follow Toggles.
  let acceptedCursor: ArtifactFollowCursor | null = null;
  let previousRead: { fileKey: string; generation: number; session: ConnectedSession | null; encoding: TextEncoding } | undefined;

  $effect(() => {
    const key = fileKey;
    const revision = generation;
    const connection = session;
    const following = follow;
    const file = artifactId;
    const decoding = encoding;
    if (!open || !file) {
      previousRead = undefined;
      return;
    }
    const last = previousRead;
    // A New Encoding Rereads From Scratch, So No Text Mixes Two Decodings.
    if (last?.fileKey !== key || last.generation !== revision || last.session !== connection || last.encoding !== decoding) {
      acceptedCursor = null;
      text = "";
      truncated = false;
      status = { kind: "loading" };
      copyStatus = "idle";
    }
    previousRead = { fileKey: key, generation: revision, session: connection, encoding: decoding };
    return untrack(() => readFile(connection, file, following, decoding));
  });

  function readFile(connection: ConnectedSession | null, artifactId: string, following: boolean, decoding: TextEncoding) {
    const controller = new AbortController();
    const signal = controller.signal;
    let stream: NativeStream<ArtifactFollowEvent> | null = null;

    const readPages = async () => {
      const connected = requireSession(connection);
      const read = await openNativeArtifactWindows(connected.identity, artifactId);
      const page = await pageArtifact(read, { budgetBytes: TEXT_FILE_PREVIEW_BUDGET_BYTES });
      if (signal.aborted) {
        return;
      }
      text = new TextDecoder(decoding).decode(page.data).slice(0, TEXT_FILE_BUFFER_MAX_CHARS);
      truncated = page.startOffset > 0 || page.stop !== "complete";
      if (page.stop === "stalled") {
        status = {
          kind: "error",
          message: `Read stalled at ${formatArtifactSize(page.nextOffset)} of ${formatArtifactSize(page.observedSizeBytes)}. Refresh to retry.`,
        };
      } else if (page.stop === "complete") {
        status = { kind: "finished", bytes: page.nextOffset };
      } else {
        status = { kind: "snapshot", bytes: page.nextOffset, observed: page.observedSizeBytes };
      }
    };

    const readFollowing = async (connected: ConnectedSession) => {
      const previous = acceptedCursor;
      let cursor = resumable(previous) ? connectingFollowCursor(previous.identity, previous.offset) : connectingFollowCursor();
      // A fresh follow may jump once to the tail; a resume continues its text.
      let tailJump = !resumable(previous);
      if (tailJump) {
        text = "";
        truncated = false;
      }
      const decoder = new TextDecoder(decoding);
      for (;;) {
        const subscription = await followNativeArtifact(connected.identity, artifactId, {
          identity: cursor.identity,
          offset: cursor.offset,
        });
        stream = subscription;
        if (signal.aborted) {
          await subscription.cancel();
          return;
        }
        // A Tail Jump Or A Host Deadline Reopens The Follow From Its Cursor.
        let reopen = false;
        try {
          for await (const event of subscription) {
            if (signal.aborted) {
              return;
            }
            cursor = advanceFollowCursor(cursor, event);
            if (event.kind === "metadata") {
              const tail = followTailOffset(event.availableLength, TEXT_FILE_FOLLOW_TAIL_BYTES);
              if (tailJump && tail > event.offset) {
                cursor = connectingFollowCursor(event.identity, tail);
                tailJump = false;
                reopen = true;
                truncated = true;
                break;
              }
              tailJump = false;
              status = cursor.phase === "producing" ? { kind: "live", bytes: cursor.offset } : { kind: "loading" };
            } else if (event.kind === "chunk") {
              const decoded = decoder.decode(event.data, { stream: true });
              text = appendBoundedText(text, decoded);
              if (cursor.phase === "producing") {
                status = { kind: "live", bytes: cursor.offset };
              }
            } else {
              const rest = decoder.decode();
              if (rest) {
                text = appendBoundedText(text, rest);
              }
              acceptedCursor = cursor;
              status = { kind: "finished", bytes: cursor.offset };
              return;
            }
            acceptedCursor = cursor;
          }
        } catch (caught) {
          if (!isHostReopen(caught)) {
            throw caught;
          }
          reopen = true;
        }
        if (signal.aborted) {
          return;
        }
        if (!reopen) {
          throw new Error("The file stream ended before completion. Refresh to retry.");
        }
        await subscription.cancel();
      }
    };

    const run = async () => {
      if (following) {
        await readFollowing(requireSession(connection));
      } else if (acceptedCursor) {
        // Pausing keeps what the follow delivered; resuming appends from there.
        status = { kind: acceptedCursor.phase === "producing" ? "paused" : "finished", bytes: acceptedCursor.offset };
      } else if (streamed) {
        // A Growing Artifact Has No Published Bytes Until It Closes; Following Reads Them.
        status = { kind: "paused", bytes: 0 };
      } else {
        await readPages();
      }
    };

    void run().catch((caught: unknown) => {
      if (!signal.aborted) {
        const failure = failureOf(caught, "Artifact Unavailable");
        status = { kind: "error", message: failure.message, failure };
      }
    });
    return () => {
      controller.abort();
      void stream?.cancel().catch(() => undefined);
    };
  }

  const title = $derived(artifact ? artifactLabel(artifact.label) : "File");
  const description = $derived(artifact ? [artifact.path, formatArtifactSize(artifact.size_bytes)].filter(Boolean).join(" · ") : "");
  const language = $derived(detectTextArtifactLanguage(artifact));
  const displayText = $derived(formatTextArtifactContent(text, artifact));
  const textLines = $derived(displayText.split("\n"));
  const lines = $derived(occurrenceKeys(textLines, (line) => line));
  const matches = $derived(findTextMatches(textLines, findQuery, matchCase));
  // A growing or refreshed buffer can shrink the match list under the cursor.
  const activeMatch = $derived(matches.length ? Math.min(findCursor, matches.length - 1) : -1);
  const findRanges = $derived.by(() => {
    const byLine = new Map<number, TextFindRange[]>();
    matches.forEach((match, index) => {
      const ranges = byLine.get(match.line) ?? [];
      ranges.push({ start: match.start, end: match.end, mark: index === activeMatch ? "active" : "match" });
      byLine.set(match.line, ranges);
    });
    return byLine;
  });
  const findSummary = $derived(!findQuery ? "" : matches.length ? `${activeMatch + 1} of ${matches.length}` : "No Matches");
  const downloadClass = buttonVariants({ size: "icon-sm", variant: "outline" });

  $effect(() => {
    // Stepping through matches holds the view; clearing the find resumes the tail.
    if (follow && codePane && displayText && !matches.length) {
      codePane.scrollTop = codePane.scrollHeight;
    }
  });

  async function revealActiveMatch() {
    await tick();
    codePane?.querySelector('[data-find-mark="active"]')?.scrollIntoView({ block: "center", inline: "nearest" });
  }

  function searchFor(query: string) {
    findQuery = query;
    findCursor = 0;
    void revealActiveMatch();
  }

  function stepMatch(direction: 1 | -1) {
    if (!matches.length) {
      return;
    }
    findCursor = (activeMatch + direction + matches.length) % matches.length;
    void revealActiveMatch();
  }

  function focusFind() {
    findInput?.focus();
    findInput?.select();
  }

  function handleViewerKeydown(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
      event.preventDefault();
      focusFind();
    } else if (event.key === "F3" || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "g")) {
      event.preventDefault();
      stepMatch(event.shiftKey ? -1 : 1);
    }
  }

  function handleFindKeydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      event.preventDefault();
      stepMatch(event.shiftKey ? -1 : 1);
    }
  }

  async function copyText() {
    try {
      await navigator.clipboard.writeText(displayText);
      copyStatus = "copied";
    } catch {
      copyStatus = "failed";
    }
  }
</script>

<Dialog.Root {open} {onOpenChange}>
  <DialogContent
    class="max-h-[min(92vh,--spacing(232))] w-[min(96vw,--spacing(368))] max-w-none overflow-hidden p-0 sm:max-w-none"
    onkeydown={handleViewerKeydown}
    onEscapeKeydown={(event) => {
      // Escape in a filled find field clears the find before it closes the viewer.
      if (findQuery && document.activeElement === findInput) {
        event.preventDefault();
        searchFor("");
      }
    }}
  >
    <div data-slot="dialog-header" class="flex flex-col gap-2 border-b px-4 py-3 pr-12">
      <div class="flex min-w-0 items-start justify-between gap-3">
        <div class="min-w-0">
          <Dialog.Title data-slot="dialog-title" class="truncate font-sans text-base leading-none font-medium">{title}</Dialog.Title>
          <Dialog.Description data-slot="dialog-description" class="truncate text-sm text-muted-foreground"
            >{description}</Dialog.Description
          >
        </div>
        <div class="flex shrink-0 items-center gap-2">
          <search class="relative flex items-center">
            <Search aria-hidden="true" class="pointer-events-none absolute left-2 size-3.5 text-muted-foreground" />
            <input
              bind:this={findInput}
              aria-label="Find"
              class={cn(inputClass, "h-7 w-56 pr-16 pl-7 text-xs md:text-xs")}
              data-testid="text-artifact-find"
              placeholder="Find"
              spellcheck="false"
              type="search"
              value={findQuery}
              oninput={(event) => searchFor(event.currentTarget.value)}
              onkeydown={handleFindKeydown}
            >
            <span
              aria-live="polite"
              class="pointer-events-none absolute right-2 text-xs tabular-nums text-muted-foreground"
              data-testid="text-artifact-find-count"
              >{findSummary}</span
            >
          </search>
          <Button
            aria-label="Previous Match"
            disabled={!matches.length}
            size="icon-sm"
            title="Previous Match (Shift+Enter)"
            variant="outline"
            onclick={() => stepMatch(-1)}
            ><ChevronUp /></Button
          >
          <Button
            aria-label="Next Match"
            disabled={!matches.length}
            size="icon-sm"
            title="Next Match (Enter)"
            variant="outline"
            onclick={() => stepMatch(1)}
            ><ChevronDown /></Button
          >
          <Button
            aria-label="Match Case"
            aria-pressed={matchCase}
            size="icon-sm"
            title="Match Case"
            variant={matchCase ? "default" : "outline"}
            onclick={() => {
              matchCase = !matchCase;
              findCursor = 0;
              void revealActiveMatch();
            }}
            ><CaseSensitive /></Button
          >
          <SelectField
            label="Encoding"
            class="h-7 text-xs"
            size="sm"
            value={encoding}
            options={TEXT_ENCODINGS}
            onChange={(next) => {
              encoding = next;
            }}
          />
          {#if streamed}
            <div class="flex items-center gap-2">
              <Switch
                checked={follow}
                id="text-artifact-follow"
                size="sm"
                onCheckedChange={(checked) => {
                  followChoice = { fileKey, follow: checked };
                }}
              />
              <label class="text-xs text-muted-foreground" for="text-artifact-follow">Follow</label>
            </div>
          {/if}
          <Button
            aria-label={wrap ? "Disable Wrapping" : "Enable Wrapping"}
            aria-pressed={wrap}
            size="icon-sm"
            title={wrap ? "Disable Wrapping" : "Enable Wrapping"}
            variant={wrap ? "default" : "outline"}
            onclick={() => {
              wrap = !wrap;
            }}
            ><FileText /></Button
          >
          <Button aria-label="Copy" disabled={!displayText} size="icon-sm" title="Copy" variant="outline" onclick={copyText}>
            <Clipboard />
          </Button>
          <Button
            aria-label="Refresh"
            disabled={status.kind === "loading"}
            size="icon-sm"
            title="Refresh"
            variant="outline"
            onclick={() => {
              generation += 1;
            }}
            ><RefreshCw /></Button
          >
          {#if artifact?.downloadHref}
            <a
              aria-label="Download"
              class={downloadClass}
              data-slot="button"
              data-size="icon-sm"
              data-variant="outline"
              download
              href={artifact.downloadHref}
              title="Download"
            >
              <Download />
            </a>
          {/if}
        </div>
      </div>
    </div>
    <div class="grid min-h-0 gap-0">
      {#if status.kind === "error"}
        <ErrorCard
          failure={failureOf(status.failure ?? status.message, "Artifact Unavailable")}
          onRetry={() => {
            generation += 1;
          }}
        />
      {/if}
      <section
        bind:this={codePane}
        aria-label="Text File Contents"
        class="max-h-[min(74vh,--spacing(176))] min-h-120 overflow-auto bg-background font-mono text-xs leading-5 text-foreground"
        data-testid="text-artifact-code-pane"
        data-wrap={String(wrap)}
      >
        <div class={wrap ? "min-w-full" : "min-w-max"}>
          {#each lines as { key, value: line }, index (key)}
            <div
              class={wrap
                ? "grid grid-cols-(--layout-record-label) hover:bg-muted/25"
                : "grid grid-cols-(--layout-record-value) hover:bg-muted/25"}
            >
              <span
                aria-hidden="true"
                class="sticky left-0 z-10 select-none border-r bg-muted/45 px-3 text-right tabular-nums text-muted-foreground"
                data-testid="text-artifact-line-number"
              >
                {index + 1}
              </span>
              <code class={wrap ? "block min-h-5 whitespace-pre-wrap break-words px-3" : "block min-h-5 whitespace-pre px-3"}
                >{#each occurrenceKeys(
                  markTextTokens(highlightTextLine(line, language), findRanges.get(index) ?? []),
                  tokenSignature,
                ) as { key, value: token } (key)}
                  <span
                    class={cn(tokenClassName(token.kind), markClassName(token.mark))}
                    data-find-mark={token.mark === "none" ? undefined : token.mark}
                    >{token.text}</span
                  >
                {/each}</code
              >
            </div>
          {/each}
        </div>
      </section>
      <footer
        class="flex min-h-9 items-center justify-between gap-3 border-t px-4 py-2 text-xs text-muted-foreground"
        data-testid="text-artifact-status"
      >
        <span class="min-w-0 truncate" data-state={status.kind}>
          {status.kind === "error" ? describeStatus(status) : `${describeStatus(status)} · ${language.toUpperCase()}`}
        </span>
        <span>{copyStatus === "copied" ? "Copied" : copyStatus === "failed" ? "Copy Failed" : truncated ? "Truncated" : ""}</span>
      </footer>
    </div>
  </DialogContent>
</Dialog.Root>
