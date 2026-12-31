export const MAX_DROPPED_FILE_BYTES = 2 * 1024 * 1024;

export function isAllowedTextFileName(name: string): boolean {
  const lower = name.trim().toLowerCase();
  return lower.endsWith(".txt") || lower.endsWith(".md");
}

/** Validate a dropped file's name and byte length before reading it as text. */
export function validateDroppedFile(name: string, sizeBytes: number): string | null {
  if (!isAllowedTextFileName(name)) {
    return "Only .txt and .md files can be pasted here.";
  }
  if (!Number.isFinite(sizeBytes) || sizeBytes > MAX_DROPPED_FILE_BYTES) {
    return "File is too large to paste (limit 2 MB).";
  }
  return null;
}
