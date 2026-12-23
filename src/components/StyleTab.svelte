<script lang="ts">
  import { formatPercent } from "$lib/analysis";
  import { app } from "$lib/stores/app.svelte";

  const tone = $derived(app.styleState.data?.tone ?? null);
  const voiceNote = $derived(app.styleState.data?.voiceNote ?? "");
  const voice = $derived(app.analysis?.voice ?? null);
  const sentenceTotal = $derived(
    voice ? voice.activeSentences + voice.passiveSentences : 0,
  );
  const isBasic = $derived(app.settings?.activeMode === "basic");

  function capitalize(label: string): string {
    return label.length > 0 ? label[0].toUpperCase() + label.slice(1) : label;
  }

  function sentenceWord(count: number): string {
    return count === 1 ? "sentence" : "sentences";
  }

  function applyAdvice(suggestion: { replacement: string }): void {
    void app.copyText(suggestion.replacement);
  }
</script>

<div class="tab-body">
  <article class="card">
    <h3>Tone analysis</h3>
    {#if app.styleState.status === "loading"}
      <p class="muted" role="status">Analysing tone…</p>
    {:else if app.styleState.status === "done" && tone}
      <div class="tone-row">
        <span class="tone-pill">{capitalize(tone.label)}</span>
      </div>
      <p class="description">{tone.description}</p>
    {:else if app.styleState.status === "error"}
      <div class="error-line" role="alert">
        <span>{app.styleState.error ?? "Tone analysis failed."}</span>
        {#if app.settings?.activeMode !== "basic"}
          <button
            type="button"
            class="link-button"
            disabled={app.correctionsStale}
            onclick={() => app.retryStyleAnalysis()}
          >
            Retry
          </button>
        {/if}
      </div>
    {:else if app.correctionsStale}
      <p class="muted">Re-run proofread to analyse tone.</p>
    {:else if app.settings?.activeMode === "basic"}
      <p class="muted">Tone analysis needs Standard or Best mode.</p>
    {:else}
      <div class="tone-start">
        <p class="muted">Tone analysis hasn't run yet. It uses one extra model call.</p>
        <button
          type="button"
          class="secondary-button"
          onclick={() => app.retryStyleAnalysis()}
        >
          Analyse tone
        </button>
      </div>
    {/if}
  </article>

  <article class="card">
    <h3>Linter style advice</h3>
    {#if app.styleAdvice.length > 0}
      <ul class="advice-list">
        {#each app.styleAdvice as advice (advice.id)}
          <li class="advice-item">
            <span class="advice-explanation">{advice.explanation}</span>
            {#if advice.suggestions.length > 0}
              <span class="advice-suggestions">
                {#each advice.suggestions as suggestion, index (index)}
                  <button
                    type="button"
                    class="advice-suggestion"
                    onclick={() => applyAdvice(suggestion)}
                  >
                    {suggestion.label}
                  </button>
                {/each}
              </span>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted">
        {isBasic
          ? "The linters found no style advice."
          : "Style advice from the linters appears here in Basic mode."}
      </p>
    {/if}
  </article>

  <article class="card">
    <h3>Voice consistency</h3>
    {#if voice}
      <div class="voice-stats">
        <div class="voice-stat active">
          <span class="voice-value">{formatPercent(voice.activePercent, 1)}</span>
          <span class="voice-label">Active</span>
        </div>
        <div class="voice-stat passive">
          <span class="voice-value">{formatPercent(voice.passivePercent, 1)}</span>
          <span class="voice-label">Passive</span>
        </div>
      </div>
      <div
        class="voice-bar"
        role="img"
        aria-label={`${formatPercent(voice.activePercent, 1)} active voice, ${formatPercent(voice.passivePercent, 1)} passive voice`}
      >
        <span class="segment active" style:width={`${voice.activePercent}%`}></span>
        <span class="segment passive" style:width={`${voice.passivePercent}%`}></span>
      </div>
      <p class="voice-meta">
        {voice.activeSentences} of {sentenceTotal} {sentenceWord(sentenceTotal)} active
        {#if voice.passiveSentences > 0}
          · {voice.passiveSentences} passive
        {/if}
      </p>
      {#if voiceNote}
        <p class="voice-note">{voiceNote}</p>
      {:else if app.styleState.status === "loading"}
        <p class="muted voice-note">Writing voice note…</p>
      {/if}
    {:else if app.analysisLoading}
      <p class="muted" role="status">Analysing voice…</p>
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
      <p class="muted">No voice analysis yet.</p>
    {/if}
  </article>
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

  .card {
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
  }

  h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
  }

  .muted {
    margin: 8px 0 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .tone-row {
    margin-top: 10px;
  }

  .tone-start {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }

  .secondary-button {
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .secondary-button:hover {
    border-color: var(--accent);
  }

  .tone-pill {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg);
    color: var(--text);
    font-size: 12px;
    font-weight: 500;
    text-transform: capitalize;
  }

  .description {
    margin: 8px 0 0;
    font-size: 13.5px;
    line-height: 1.55;
    color: var(--text);
  }

  .voice-stats {
    display: flex;
    gap: 28px;
    margin-top: 10px;
  }

  .voice-stat {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .voice-value {
    font-size: 22px;
    font-weight: 600;
    line-height: 1.15;
    font-variant-numeric: tabular-nums;
  }

  .voice-stat.active .voice-value {
    color: var(--diff-add);
  }

  .voice-stat.passive .voice-value {
    color: var(--lint-style);
  }

  .voice-label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .voice-bar {
    display: flex;
    height: 6px;
    margin-top: 12px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    overflow: hidden;
  }

  .segment {
    display: block;
    height: 100%;
  }

  .segment.active {
    background: var(--diff-add);
  }

  .segment.passive {
    background: var(--lint-style);
  }

  .voice-meta {
    margin: 8px 0 0;
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .voice-note {
    margin: 10px 0 0;
    padding-top: 10px;
    border-top: 1px solid var(--border);
    font-size: 13px;
    line-height: 1.5;
    color: var(--text);
  }

  .voice-note.muted {
    color: var(--text-muted);
  }

  .error-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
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

  .link-button:hover:not(:disabled) {
    text-decoration: underline;
  }

  .link-button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .advice-list {
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .advice-item {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
  }

  .advice-explanation {
    flex: 1 1 auto;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--text);
  }

  .advice-suggestions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .advice-suggestion {
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }

  .advice-suggestion:hover {
    border-color: var(--accent);
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: 3px;
  }
</style>
