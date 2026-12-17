/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Local Imports === */

import type { ArtifactRecord } from "@/lib/types";

/* === Constants === */

const GUI_FILE_BUFFER_CHARS = 1_000_000;
const GUI_FILE_PREVIEW_BYTES = 262_144;
const GUI_FILE_TAIL_BYTES = 65_536;

/** Total bytes a non-following preview retains, read in contract-bounded pages. */
export const TEXT_FILE_PREVIEW_BUDGET_BYTES = GUI_FILE_PREVIEW_BYTES;
/** How far back from the live end a follow starts when the file is larger. */
export const TEXT_FILE_FOLLOW_TAIL_BYTES = GUI_FILE_TAIL_BYTES;
export const TEXT_FILE_BUFFER_MAX_CHARS = GUI_FILE_BUFFER_CHARS;

/* === Types === */

export type TextArtifactLanguage = "json" | "log" | "text";

/** Encodings the viewer decodes with; every artifact opens as text, so a wrong pick or a binary file simply reads as noise. */
export const TEXT_ENCODINGS = [
  { value: "utf-8", label: "UTF-8" },
  { value: "utf-16le", label: "UTF-16 LE" },
  { value: "utf-16be", label: "UTF-16 BE" },
  { value: "windows-1252", label: "Western (Windows-1252)" },
  { value: "iso-8859-2", label: "Central European (ISO-8859-2)" },
  { value: "shift_jis", label: "Japanese (Shift JIS)" },
  { value: "gbk", label: "Chinese (GBK)" },
] as const;

export type TextEncoding = (typeof TEXT_ENCODINGS)[number]["value"];

export type TextHighlightKind = "boolean" | "key" | "level" | "null" | "number" | "plain" | "punctuation" | "string" | "timestamp";

export type TextHighlightToken = {
  kind: TextHighlightKind;
  text: string;
};

/** One find hit: a half-open character range on a zero-based line. */
export type TextFindMatch = {
  line: number;
  start: number;
  end: number;
};

export type TextFindMark = "active" | "match" | "none";

export type TextFindRange = {
  start: number;
  end: number;
  mark: Exclude<TextFindMark, "none">;
};

export type TextMarkedToken = TextHighlightToken & { mark: TextFindMark };

/* === Public Functions === */

/** Append decoded text, keeping only the newest `TEXT_FILE_BUFFER_MAX_CHARS`. */
export function appendBoundedText(current: string, addition: string): string {
  const text = `${current}${addition}`;
  return text.length > TEXT_FILE_BUFFER_MAX_CHARS ? text.slice(text.length - TEXT_FILE_BUFFER_MAX_CHARS) : text;
}

export function shouldFollowArtifact(artifact: Pick<ArtifactRecord, "stream_state"> | null | undefined): boolean {
  return artifact?.stream_state === "streaming";
}

export function detectTextArtifactLanguage(artifact: Pick<ArtifactRecord, "media_type" | "path"> | null | undefined): TextArtifactLanguage {
  const mediaType = artifact?.media_type?.toLowerCase() ?? "";
  const path = artifact?.path.toLowerCase() ?? "";
  if (mediaType === "application/json" || /\.json$/u.test(path)) {
    return "json";
  }
  if (mediaType === "application/x-ndjson" || /\.(jsonl|log)$/u.test(path)) {
    return "log";
  }
  return "text";
}

export function formatTextArtifactContent(text: string, artifact: Pick<ArtifactRecord, "media_type" | "path"> | null | undefined): string {
  const normalized = text.replace(/\r\n?/gu, "\n");
  if (detectTextArtifactLanguage(artifact) !== "json") {
    return normalized;
  }
  try {
    return `${JSON.stringify(JSON.parse(normalized), null, 2)}\n`;
  } catch {
    return normalized;
  }
}

export function highlightTextLine(line: string, language: TextArtifactLanguage): TextHighlightToken[] {
  if (language === "json") {
    return highlightJsonLine(line);
  }
  if (language === "log") {
    return highlightLogLine(line);
  }
  return [{ kind: "plain", text: line }];
}

/** Every non-overlapping occurrence of `query` in `lines`, in reading order. */
export function findTextMatches(lines: readonly string[], query: string, matchCase: boolean): TextFindMatch[] {
  if (!query) {
    return [];
  }
  const pattern = new RegExp(query.replace(/[\\^$.*+?()[\]{}|]/gu, "\\$&"), matchCase ? "gu" : "giu");
  const matches: TextFindMatch[] = [];
  lines.forEach((line, index) => {
    for (const match of line.matchAll(pattern)) {
      const start = match.index ?? 0;
      matches.push({ line: index, start, end: start + match[0].length });
    }
  });
  return matches;
}

/** Split highlighted tokens at find ranges, so each piece carries its find mark. */
export function markTextTokens(tokens: readonly TextHighlightToken[], ranges: readonly TextFindRange[]): TextMarkedToken[] {
  if (!ranges.length) {
    return tokens.map((token) => ({ ...token, mark: "none" }));
  }
  const marked: TextMarkedToken[] = [];
  let offset = 0;
  for (const token of tokens) {
    const tokenEnd = offset + token.text.length;
    let cursor = offset;
    for (const range of ranges) {
      if (range.end <= cursor || range.start >= tokenEnd) {
        continue;
      }
      const start = Math.max(range.start, cursor);
      const end = Math.min(range.end, tokenEnd);
      if (start > cursor) {
        marked.push({ kind: token.kind, text: token.text.slice(cursor - offset, start - offset), mark: "none" });
      }
      marked.push({ kind: token.kind, text: token.text.slice(start - offset, end - offset), mark: range.mark });
      cursor = end;
    }
    if (cursor < tokenEnd) {
      marked.push({ kind: token.kind, text: token.text.slice(cursor - offset), mark: "none" });
    }
    offset = tokenEnd;
  }
  return marked;
}

/* === Private Functions === */

function highlightJsonLine(line: string): TextHighlightToken[] {
  const tokens: TextHighlightToken[] = [];
  const regex = /"(?:\\.|[^"\\])*"(?=\s*:)|"(?:\\.|[^"\\])*"|-?\d+(?:\.\d+)?(?:e[+-]?\d+)?|\btrue\b|\bfalse\b|\bnull\b|[{}[\],:]/giu;
  let cursor = 0;
  for (const match of line.matchAll(regex)) {
    const index = match.index ?? 0;
    pushPlain(tokens, line.slice(cursor, index));
    const text = match[0] ?? "";
    tokens.push({
      kind: jsonTokenKind(text, line.slice(index + text.length)),
      text,
    });
    cursor = index + text.length;
  }
  pushPlain(tokens, line.slice(cursor));
  return tokens.length ? tokens : [{ kind: "plain", text: line }];
}

function highlightLogLine(line: string): TextHighlightToken[] {
  const tokens: TextHighlightToken[] = [];
  const regex =
    /\b(?:TRACE|DEBUG|INFO|WARN|WARNING|ERROR|FAIL|FAILED|PASS|PASSED)\b|\b\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?\b|[A-Za-z_][\w.-]*=(?:"[^"]*"|'[^']*'|[^\s]*)/gu;
  let cursor = 0;
  for (const match of line.matchAll(regex)) {
    const index = match.index ?? 0;
    pushPlain(tokens, line.slice(cursor, index));
    const text = match[0] ?? "";
    if (text.includes("=")) {
      const equals = text.indexOf("=");
      tokens.push({ kind: "key", text: text.slice(0, equals) });
      tokens.push({ kind: "punctuation", text: "=" });
      tokens.push({ kind: valueTokenKind(text.slice(equals + 1)), text: text.slice(equals + 1) });
    } else if (/^\d{4}-/u.test(text)) {
      tokens.push({ kind: "timestamp", text });
    } else {
      tokens.push({ kind: "level", text });
    }
    cursor = index + text.length;
  }
  pushPlain(tokens, line.slice(cursor));
  return tokens.length ? tokens : [{ kind: "plain", text: line }];
}

function pushPlain(tokens: TextHighlightToken[], text: string): void {
  if (text) {
    tokens.push({ kind: "plain", text });
  }
}

function jsonTokenKind(text: string, after: string): TextHighlightKind {
  if (text.startsWith('"')) {
    if (!text.endsWith('"')) {
      return "plain";
    }
    return after.trimStart().startsWith(":") ? "key" : "string";
  }
  if (/^-?\d/u.test(text)) {
    return "number";
  }
  if (text === "true" || text === "false") {
    return "boolean";
  }
  if (text === "null") {
    return "null";
  }
  return "punctuation";
}

function valueTokenKind(text: string): TextHighlightKind {
  if (/^["']/u.test(text)) {
    return "string";
  }
  if (/^-?\d+(?:\.\d+)?$/u.test(text)) {
    return "number";
  }
  if (text === "true" || text === "false") {
    return "boolean";
  }
  if (text === "null") {
    return "null";
  }
  return "string";
}
