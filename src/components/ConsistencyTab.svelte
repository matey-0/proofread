<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import type { ConsistencyKind, ConsistencyNote } from "$lib/types";

  const KIND_LABELS: Record<ConsistencyKind, string> = {
    capitalisation: "Capitalisation",
    hyphenation: "Hyphenation",
    spellingVariant: "Spelling",
    numeralStyle: "Numbers",
  };

  const notes = $derived<ConsistencyNote[]>(app.analysis?.consistency ?? []);

  const summary = $derived.by(() => {
    if (!app.analysis) {
      return "";
    }
    if (notes.length === 0) {
      return "No consistency issues found.";
    }
    const noun = notes.length === 1 ? "consistency note" : "consistency notes";
    return `${notes.length} ${noun} found. Notes never change your text.`;
  });

  function isSelected(note: ConsistencyNote): boolean {
    const selected = app.selectedRepetition;
    return (
      selected !== null &&
      selected.kind === "consistency" &&
      selected.text === note.id
    );
  }

  function selectNote(note: ConsistencyNote): void {
    app.selectConsistency(note.id, note.variants);
  }
</script>

<div class="tab-body">
  {#if !app.analysis}
    {#if app.analysisLoading}
      <p class="muted" role="status">Checking consistency…</p>
    {:else if app.analysisError}
      <div class="error-line" role="alert">
        <span>{app.analysisError}</span>
        <button
          type="button"
          class="link-button"
          onclick={() => void app.refreshLocalAnalysis()}
        >
          Retry
        </button>
      </div>
    {:else}
      <p class="muted">No consistency analysis yet.</p>
    {/if}
  {:else}
    <p class="summary" aria-live="polite">{summary}</p>
    {#if notes.length > 0}
      <p class="hint">Select a note to highlight its occurrences in the output.</p>
      <div class="note-list">
        {#each notes as note (note.id)}
          <button
            type="button"
            class="note-item {isSelected(note) ? 'selected' : ''}"
            aria-pressed={isSelected(note)}
            title={`${note.occurrences.length} occurrences`}
            onclick={() => selectNote(note)}
          >
            <span class="note-main">
              <span class="note-top">
                <span class="pill kind-{note.kind}">
                  {KIND_LABELS[note.kind]}
                </span>
                <span class="note-title">{note.title}</span>
              </span>
              <span class="note-detail">{note.detail}</span>
            </span>
            <span class="note-count">×{note.occurrences.length}</span>
          </button>
        {/each}
      </div>
    {/if}
  {/if}
</div>

<style>
  .tab-body {
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    gap: 10px;
    padding: 12px 16px 16px;
  }

  .muted {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .summary {
    margin: 0;
    font-size: 13px;
    color: var(--text);
  }

  .hint {
    margin: -4px 0 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .note-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .note-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: border-color 120ms ease, background-color 120ms ease;
  }

  .note-item:hover {
    border-color: var(--text-faint);
  }

  .note-item.selected {
    border-color: var(--accent);
    background: var(--selection);
  }

  .note-main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .note-top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .note-title {
    font-size: 13px;
    font-weight: 500;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .note-detail {
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .note-count {
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    height: 19px;
    padding: 0 6px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text-muted);
    font-size: 11px;
    line-height: 1;
    white-space: nowrap;
  }

  .pill.kind-capitalisation {
    color: var(--accent);
  }

  .pill.kind-hyphenation {
    color: var(--lint-punctuation);
  }

  .pill.kind-spellingVariant {
    color: var(--lint-spelling);
  }

  .pill.kind-numeralStyle {
    color: var(--lint-grammar);
  }

  .error-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--danger);
  }

  .link-button {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }

  .link-button:hover {
    text-decoration: underline;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: 3px;
  }

  @media (prefers-reduced-motion: reduce) {
    .note-item {
      transition: none;
    }
  }
</style>
