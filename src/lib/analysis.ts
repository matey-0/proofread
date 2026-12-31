export const DEFAULT_READING_WPM = 238;
export const MIN_READING_WPM = 50;
export const MAX_READING_WPM = 1000;

/** FNV-1a hash of the UTF-16 text, used to cache Style-tab responses. */
export function hashText(text: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, "0");
}

export function readabilityLevelLabel(level: string): string {
  switch (level.trim().toLowerCase()) {
    case "elementary":
      return "Elementary";
    case "middle":
      return "Middle school";
    case "high":
      return "High school";
    case "college":
      return "College";
    case "graduate":
      return "Graduate";
    default:
      return level;
  }
}

export function clampReadingWpm(value: number): number {
  if (!Number.isFinite(value)) {
    return DEFAULT_READING_WPM;
  }
  return Math.min(MAX_READING_WPM, Math.max(MIN_READING_WPM, Math.round(value)));
}

/** Compact count formatting for cards such as Characters (1.1k). */
export function formatCompactNumber(value: number): string {
  const rounded = Math.max(0, Math.round(value));
  if (rounded < 1000) {
    return String(rounded);
  }
  if (rounded < 1_000_000) {
    const compact = (rounded / 1000).toFixed(1).replace(/\.0$/, "");
    return `${compact}k`;
  }
  const compact = (rounded / 1_000_000).toFixed(1).replace(/\.0$/, "");
  return `${compact}M`;
}

export function formatReadTime(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  if (total === 0) {
    return "0s";
  }
  if (total < 60) {
    return `${total}s`;
  }
  const minutes = Math.floor(total / 60);
  const remainder = total % 60;
  if (minutes >= 60) {
    const hours = Math.floor(minutes / 60);
    const restMinutes = minutes % 60;
    return restMinutes > 0 ? `${hours}h ${restMinutes}m` : `${hours}h`;
  }
  return remainder > 0 ? `${minutes}m ${remainder}s` : `${minutes}m`;
}

export function formatDecimal(value: number, digits = 1): string {
  return Number.isFinite(value) ? value.toFixed(digits) : (0).toFixed(digits);
}

export function formatPercent(value: number, digits = 1): string {
  return `${formatDecimal(value, digits)}%`;
}

export function normalizeWord(token: string): string {
  return token.toLowerCase().replace(/[’‘]/g, "'");
}

const WORD_CHAR = /[\p{L}\p{N}\p{M}]/u;

function isWordChar(char: string): boolean {
  return WORD_CHAR.test(char);
}

function isJoinChar(char: string): boolean {
  return char === "'" || char === "’" || char === "‘" || char === "-";
}

export interface WordToken {
  /** UTF-16 start offset in the scanned text. */
  start: number;
  /** UTF-16 exclusive end offset in the scanned text. */
  end: number;
  key: string;
}

/**
 * Split text into word tokens using the same joining rules as the Rust
 * analysis: apostrophes and hyphens join neighbouring word characters.
 */
export function tokenizeWords(text: string): WordToken[] {
  const chars: { char: string; index: number }[] = [];
  for (let index = 0; index < text.length; ) {
    const codePoint = text.codePointAt(index);
    if (codePoint === undefined) {
      break;
    }
    const char = String.fromCodePoint(codePoint);
    chars.push({ char, index });
    index += char.length;
  }

  const tokens: WordToken[] = [];
  let cursor = 0;
  while (cursor < chars.length) {
    if (!isWordChar(chars[cursor].char)) {
      cursor += 1;
      continue;
    }
    const start = chars[cursor].index;
    cursor += 1;
    while (cursor < chars.length) {
      if (isWordChar(chars[cursor].char)) {
        cursor += 1;
        continue;
      }
      if (
        isJoinChar(chars[cursor].char) &&
        cursor + 1 < chars.length &&
        isWordChar(chars[cursor - 1].char) &&
        isWordChar(chars[cursor + 1].char)
      ) {
        cursor += 1;
        continue;
      }
      break;
    }
    const end = cursor < chars.length ? chars[cursor].index : text.length;
    const raw = text.slice(start, end);
    if ([...raw].some((char) => isWordChar(char))) {
      tokens.push({ start, end, key: normalizeWord(raw) });
    }
  }
  return tokens;
}

export interface TextRange {
  start: number;
  end: number;
}

/**
 * Find case-insensitive occurrences of one or more words/phrases in `text`.
 * Matching is token-based so repeated phrases still match across newlines and
 * curly apostrophes match straight ones.
 */
export function highlightRanges(
  text: string,
  queries: string | string[],
): TextRange[] {
  const queryLists: string[][] = [];
  const seenQueries = new Set<string>();
  for (const query of Array.isArray(queries) ? queries : [queries]) {
    const tokens = tokenizeWords(query).map((token) => token.key);
    if (tokens.length === 0) {
      continue;
    }
    const key = tokens.join("\u0000");
    if (!seenQueries.has(key)) {
      seenQueries.add(key);
      queryLists.push(tokens);
    }
  }
  if (queryLists.length === 0) {
    return [];
  }

  const tokens = tokenizeWords(text);
  const ranges: TextRange[] = [];
  for (const queryTokens of queryLists) {
    let index = 0;
    while (index + queryTokens.length <= tokens.length) {
      let matches = true;
      for (let offset = 0; offset < queryTokens.length; offset += 1) {
        if (tokens[index + offset].key !== queryTokens[offset]) {
          matches = false;
          break;
        }
      }
      if (matches) {
        ranges.push({
          start: tokens[index].start,
          end: tokens[index + queryTokens.length - 1].end,
        });
        index += queryTokens.length;
      } else {
        index += 1;
      }
    }
  }

  ranges.sort((a, b) => a.start - b.start || b.end - a.end);
  const merged: TextRange[] = [];
  for (const range of ranges) {
    const last = merged[merged.length - 1];
    if (last && range.start < last.end) {
      last.end = Math.max(last.end, range.end);
    } else {
      merged.push({ ...range });
    }
  }
  return merged;
}

export interface HighlightPart {
  text: string;
  match: boolean;
}

/** Split text into plain and highlighted slices for rendering. */
export function splitHighlights(
  text: string,
  queries: string | string[],
): HighlightPart[] {
  if (!text) {
    return [];
  }
  const ranges = highlightRanges(text, queries);
  if (ranges.length === 0) {
    return [{ text, match: false }];
  }
  const parts: HighlightPart[] = [];
  let cursor = 0;
  for (const range of ranges) {
    if (range.start > cursor) {
      parts.push({ text: text.slice(cursor, range.start), match: false });
    }
    if (range.end > range.start) {
      parts.push({ text: text.slice(range.start, range.end), match: true });
    }
    cursor = Math.max(cursor, range.end);
  }
  if (cursor < text.length) {
    parts.push({ text: text.slice(cursor), match: false });
  }
  return parts;
}

/** Wrap a highlight match index cleanly within `[0, total - 1]`. */
export function stepHighlightIndex(
  current: number,
  delta: number,
  total: number,
): number {
  if (total <= 0) {
    return 0;
  }
  return (((current + delta) % total) + total) % total;
}
