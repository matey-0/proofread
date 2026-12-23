<script lang="ts">
  import { normalizeWord } from "$lib/analysis";
  import { app } from "$lib/stores/app.svelte";
  import type {
    Occurrence,
    RepeatedPhrase,
    RepeatedWord,
    RepetitionSeverity,
  } from "$lib/types";

  const SEVERITY_LABELS: Record<RepetitionSeverity, string> = {
    low: "Low",
    medium: "Medium",
    high: "High",
  };

  const repetition = $derived(app.analysis?.repetition ?? null);
  const words = $derived<RepeatedWord[]>(repetition?.words ?? []);
  const phrases = $derived<RepeatedPhrase[]>(repetition?.phrases ?? []);
  const total = $derived(words.length + phrases.length);

  const summary = $derived.by(() => {
    if (!repetition) {
      return "";
    }
    if (total === 0) {
      return "No repeated words or phrases found.";
    }
    const wordPart = `${words.length} repeated ${words.length === 1 ? "word" : "words"}`;
    const phrasePart = `${phrases.length} repeated ${phrases.length === 1 ? "phrase" : "phrases"}`;
    return `${wordPart} and ${phrasePart} found.`;
  });

  function isSelected(kind: "word" | "phrase", text: string): boolean {
    const selected = app.selectedRepetition;
    return selected !== null && selected.kind === kind && selected.text === text;
  }

  /** Show the first occurrence in its original casing, padded to the canonical key. */
  function displayText(
    fallback: string,
    occurrences: Occurrence[],
  ): string {
    const first = occurrences[0];
    if (!first) {
      return fallback;
    }
    const slice = app.output.text.slice(first.start, first.end);
    return slice.length > 0 ? slice : fallback;
  }

  /** A lemma group can contain inflected forms; highlight every surface form. */
  function selectWord(item: RepeatedWord): void {
    const variants: string[] = [];
    const seen = new Set<string>();
    for (const occurrence of item.occurrences) {
      const slice = app.output.text.slice(occurrence.start, occurrence.end);
      const key = normalizeWord(slice);
      if (key.length > 0 && !seen.has(key)) {
        seen.add(key);
        variants.push(key);
      }
    }
    app.selectRepetition(
      "word",
      item.word,
      variants.length > 0 ? variants : [item.word],
    );
  }

  function selectPhrase(item: RepeatedPhrase): void {
    app.selectRepetition("phrase", item.phrase, [item.phrase]);
  }
</script>

<div class="tab-body">
  {#if !repetition}
    {#if app.analysisLoading}
      <p class="muted" role="status">Analysing repetition…</p>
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
      <p class="muted">No repetition analysis yet.</p>
    {/if}
  {:else}
    <p class="summary" aria-live="polite">{summary}</p>
    {#if total > 0}
      <p class="hint">Select an item to highlight its occurrences in the output.</p>
    {/if}

    <section class="list-section" aria-label="Repeated words">
      <h3>Repeated Words</h3>
      {#if words.length === 0}
        <p class="empty">None found.</p>
      {:else}
        <div class="rep-list">
          {#each words as item (item.word)}
            <button
              type="button"
              class="rep-item {isSelected('word', item.word) ? 'selected' : ''}"
              aria-pressed={isSelected("word", item.word)}
              title={`${item.count} occurrences`}
              onclick={() => selectWord(item)}
            >
              <span class="rep-text">{displayText(item.word, item.occurrences)}</span>
              <span class="rep-meta">
                <span class="rep-count">×{item.count}</span>
                <span class="pill sev-{item.severity}">{SEVERITY_LABELS[item.severity]}</span>
              </span>
            </button>
          {/each}
        </div>
      {/if}
    </section>

    <section class="list-section" aria-label="Repeated phrases">
      <h3>Repeated Phrases</h3>
      {#if phrases.length === 0}
        <p class="empty">None found.</p>
      {:else}
        <div class="rep-list">
          {#each phrases as item (item.phrase)}
            <button
              type="button"
              class="rep-item {isSelected('phrase', item.phrase) ? 'selected' : ''}"
              aria-pressed={isSelected("phrase", item.phrase)}
              title={`${item.count} occurrences`}
              onclick={() => selectPhrase(item)}
            >
              <span class="rep-text">{displayText(item.phrase, item.occurrences)}</span>
              <span class="rep-meta">
                <span class="rep-count">×{item.count}</span>
                <span class="pill sev-{item.severity}">{SEVERITY_LABELS[item.severity]}</span>
              </span>
            </button>
          {/each}
        </div>
      {/if}
    </section>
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

  .list-section {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .list-section + .list-section {
    margin-top: 4px;
  }

  h3 {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .empty {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-faint);
  }

  .rep-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rep-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-left: 3px solid transparent;
    border-radius: 6px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    cursor: pointer;
  }

  .rep-item:hover {
    border-color: var(--text-faint);
  }

  .rep-item.selected {
    border-color: var(--accent);
    border-left-color: var(--accent);
    background: var(--selection);
  }

  .rep-text {
    min-width: 0;
    font-size: 13.5px;
    line-height: 1.45;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .rep-meta {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .rep-count {
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    height: 19px;
    padding: 0 6px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text-muted);
    font-size: 11px;
    line-height: 1;
    white-space: nowrap;
  }

  .pill.sev-medium {
    color: var(--lint-grammar);
  }

  .pill.sev-high {
    color: var(--diff-del);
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
    border-radius: 4px;
  }
</style>
