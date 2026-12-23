<script lang="ts">
  import {
    DEFAULT_READING_WPM,
    formatCompactNumber,
    formatDecimal,
    formatPercent,
    formatReadTime,
    MAX_READING_WPM,
    MIN_READING_WPM,
  } from "$lib/analysis";
  import { app } from "$lib/stores/app.svelte";

  let wpmOpen = $state(false);
  let wpmDraft = $state(String(DEFAULT_READING_WPM));
  let wpmWrapEl: HTMLDivElement | undefined = $state();

  const stats = $derived(app.displayedStatistics);
  const readability = $derived(
    app.displayedReadability ?? {
      level: stats?.readabilityLabel ?? "",
      score: stats?.complexityScore ?? 0,
      estimated: true,
    },
  );
  const buckets = $derived(
    stats
      ? [
          { label: "Short", count: stats.shortSentences },
          { label: "Medium", count: stats.mediumSentences },
          { label: "Long", count: stats.longSentences },
        ]
      : [],
  );
  const maxBucket = $derived(
    buckets.reduce((max, bucket) => Math.max(max, bucket.count), 0) || 1,
  );

  function barHeight(count: number): string {
    return `${(count / maxBucket) * 100}%`;
  }

  function openWpm(): void {
    wpmDraft = String(app.analysisWpm);
    wpmOpen = true;
  }

  function commitWpm(): void {
    const value = Number(wpmDraft.trim());
    if (wpmDraft.trim().length === 0 || !Number.isFinite(value)) {
      wpmDraft = String(app.analysisWpm);
      return;
    }
    app.setAnalysisWpm(value);
    wpmDraft = String(app.analysisWpm);
  }

  function closeWpm(): void {
    commitWpm();
    wpmOpen = false;
  }

  function toggleWpm(): void {
    if (wpmOpen) {
      closeWpm();
    } else {
      openWpm();
    }
  }

  function onWpmInput(event: Event): void {
    wpmDraft = (event.currentTarget as HTMLInputElement).value;
  }

  function onWpmKeydown(event: KeyboardEvent): void {
    if (event.key === "Enter") {
      event.preventDefault();
      closeWpm();
    }
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!wpmOpen || !wpmWrapEl) {
      return;
    }
    const target = event.target as Node | null;
    if (target && !wpmWrapEl.contains(target)) {
      closeWpm();
    }
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (wpmOpen && event.key === "Escape") {
      event.preventDefault();
      closeWpm();
    }
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<div class="tab-body">
  {#if !stats}
    {#if app.analysisLoading}
      <p class="muted" role="status">Analysing statistics…</p>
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
      <p class="muted">No statistics yet.</p>
    {/if}
  {:else}
    <div class="source-bar">
      <span class="source-label">Statistics for</span>
      <div class="source-toggle" role="group" aria-label="Statistics source">
        <button
          type="button"
          class="source {!app.statsUseOriginal ? 'active' : ''}"
          aria-pressed={!app.statsUseOriginal}
          onclick={() => app.setStatsUseOriginal(false)}
        >
          Corrected
        </button>
        <button
          type="button"
          class="source {app.statsUseOriginal ? 'active' : ''}"
          aria-pressed={app.statsUseOriginal}
          onclick={() => app.setStatsUseOriginal(true)}
        >
          Original
        </button>
      </div>
      {#if app.analysisLoading}
        <span class="updating" role="status">Updating…</span>
      {/if}
    </div>

    <div class="hero-grid">
      <article class="card stat-card">
        <span class="stat-label">Words</span>
        <span class="stat-value">{stats.words}</span>
      </article>
      <article class="card stat-card">
        <span class="stat-label">Sentences</span>
        <span class="stat-value">{stats.sentences}</span>
      </article>
      <article class="card stat-card">
        <div class="stat-head">
          <span class="stat-label">Read time</span>
          <div class="wpm-wrap" bind:this={wpmWrapEl}>
            <button
              type="button"
              class="wpm-button {wpmOpen ? 'active' : ''}"
              aria-label="Reading speed settings"
              title="Reading speed"
              aria-haspopup="dialog"
              aria-expanded={wpmOpen}
              onclick={toggleWpm}
            >
              <svg
                viewBox="0 0 24 24"
                width="14"
                height="14"
                fill="none"
                stroke="currentColor"
                stroke-width="1.75"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <circle cx="12" cy="12" r="9" />
                <path d="M12 7v5l3 2" />
              </svg>
            </button>
            {#if wpmOpen}
              <div class="wpm-popover" role="dialog" aria-label="Reading speed">
                <label class="wpm-label" for="reading-wpm">Reading speed</label>
                <div class="wpm-row">
                  <input
                    id="reading-wpm"
                    type="number"
                    min={MIN_READING_WPM}
                    max={MAX_READING_WPM}
                    step="10"
                    value={wpmDraft}
                    oninput={onWpmInput}
                    onchange={commitWpm}
                    onkeydown={onWpmKeydown}
                  />
                  <span class="wpm-unit">wpm</span>
                </div>
              </div>
            {/if}
          </div>
        </div>
        <span
          class="stat-value"
          title={`${stats.readTimeSeconds} seconds at ${stats.readingWpm} wpm`}
        >{formatReadTime(stats.readTimeSeconds)}</span>
        <span class="stat-sub">{stats.readingWpm} wpm</span>
      </article>
      <article class="card stat-card">
        <div class="stat-head">
          <span class="stat-label">Flesch–Kincaid grade</span>
          {#if app.readabilityState.status === "loading" && app.settings?.activeMode !== "basic"}
            <span class="assessment-status" role="status">Assessing…</span>
          {/if}
        </div>
        <span class="stat-value">{formatDecimal(stats.fleschKincaidGrade, 1)}</span>
        <span class="stat-sub readability-row">
          <span class="readability-pill">{readability.level}</span>
          {#if readability.estimated}
            <span
              class="estimate-tag"
              title="Local estimate; the model assessment has not run"
            >estimate</span>
          {/if}
        </span>
      </article>
    </div>

    {#if app.readabilityState.status === "error" && app.settings?.activeMode !== "basic"}
      <div class="error-line readability-error" role="alert">
        <span>
          {app.readabilityState.error ?? "Readability assessment failed"}; showing
          estimate.
        </span>
        <button
          type="button"
          class="link-button"
          disabled={app.correctionsStale}
          onclick={() => app.retryReadabilityAnalysis()}
        >
          Retry
        </button>
      </div>
    {/if}

    <details class="more">
      <summary>More statistics</summary>
      <div class="more-body">
        <article class="card">
          <h3 class="card-title">Readability</h3>
          <div class="metric-grid">
            <div class="metric">
              <span class="metric-label">Characters</span>
              <span
                class="metric-value small"
                title={`${stats.characters} characters`}
              >{formatCompactNumber(stats.characters)}</span>
            </div>
            <div class="metric">
              <span class="metric-label">Flesch reading ease</span>
              <span class="metric-value small">{formatDecimal(stats.fleschReadingEase, 1)}</span>
              <span class="metric-sub">out of 100</span>
            </div>
            <div class="metric">
              <div class="metric-head">
                <span class="metric-label">Complexity score</span>
                {#if readability.estimated}
                  <span
                    class="estimate-tag"
                    title="Local estimate; the model assessment has not run"
                  >estimate</span>
                {/if}
              </div>
              <span class="metric-value small">
                {readability.score}<span class="metric-unit">/100</span>
              </span>
              <div
                class="meter"
                role="img"
                aria-label={`Complexity score ${readability.score} out of 100`}
              >
                <span class="meter-fill" style:width={`${readability.score}%`}></span>
              </div>
            </div>
          </div>
        </article>

        <article class="card">
          <h3 class="card-title">Sentence analysis</h3>
          <div class="inline-metric">
            <span class="metric-label">Average words per sentence</span>
            <span class="metric-value small">{formatDecimal(stats.averageWordsPerSentence, 1)}</span>
          </div>
          <div
            class="histogram"
            role="img"
            aria-label={`Sentence length histogram: ${stats.shortSentences} short, ${stats.mediumSentences} medium, ${stats.longSentences} long`}
          >
            {#each buckets as bucket (bucket.label)}
              <div class="bar-column">
                <span class="bar-count">{bucket.count}</span>
                <div class="bar-track">
                  <span class="bar-fill" style:height={barHeight(bucket.count)}></span>
                </div>
                <span class="bar-label">{bucket.label}</span>
              </div>
            {/each}
          </div>
          <p class="histogram-legend">
            Short: 1–10 words · Medium: 11–20 words · Long: 21+ words
          </p>
        </article>

        <div class="two-col">
          <article class="card">
            <h3 class="card-title">Vocabulary diversity</h3>
            <span class="metric-value">{formatPercent(stats.vocabularyDiversityPercent, 1)}</span>
            <p class="metric-note">
              {stats.uniqueWords} unique of {stats.words} words
            </p>
          </article>
          <article class="card">
            <h3 class="card-title">Average characters per word</h3>
            <div class="metric-grid two">
              <div class="metric">
                <span class="metric-label">With spaces</span>
                <span class="metric-value small">
                  {formatDecimal(stats.averageCharsPerWordWithSpaces, 2)}
                </span>
              </div>
              <div class="metric">
                <span class="metric-label">Without spaces</span>
                <span class="metric-value small">
                  {formatDecimal(stats.averageCharsPerWordWithoutSpaces, 2)}
                </span>
              </div>
            </div>
          </article>
        </div>

        <article class="card">
          <h3 class="card-title">Document structure</h3>
          <div class="metric-grid">
            <div class="metric">
              <span class="metric-label">Paragraphs</span>
              <span class="metric-value small">{stats.paragraphs}</span>
            </div>
            <div class="metric">
              <span class="metric-label">Words per paragraph</span>
              <span class="metric-value small">{formatDecimal(stats.wordsPerParagraph, 1)}</span>
            </div>
            <div class="metric">
              <span class="metric-label">Sentences per paragraph</span>
              <span class="metric-value small">{formatDecimal(stats.sentencesPerParagraph, 1)}</span>
            </div>
          </div>
        </article>
      </div>
    </details>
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

  .source-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .source-label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .source-toggle {
    display: inline-flex;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg);
  }

  .source {
    height: 24px;
    padding: 0 9px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .source:hover {
    color: var(--text);
  }

  .source.active {
    background: var(--selection);
    color: var(--text);
  }

  .updating {
    margin-left: auto;
    font-size: 11px;
    color: var(--text-muted);
  }

  .hero-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
    gap: 8px;
  }

  .more {
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
  }

  .more summary {
    padding: 10px 12px;
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
    cursor: pointer;
  }

  .more-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 0 12px 12px;
  }

  .more-body .card {
    border: none;
    padding: 0;
    background: transparent;
  }

  .card {
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    min-width: 0;
  }

  .stat-card {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .stat-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
  }

  .stat-label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .stat-value {
    font-size: 20px;
    font-weight: 600;
    line-height: 1.2;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .stat-sub {
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .card-title {
    margin: 0 0 10px;
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
  }

  .assessment-status {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .metric-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
    gap: 12px;
  }

  .metric-grid.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .metric {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .metric-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .metric-label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .metric-value {
    font-size: 19px;
    font-weight: 600;
    line-height: 1.2;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .metric-value.small {
    font-size: 16px;
  }

  .metric-unit {
    margin-left: 2px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .metric-sub {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .readability-row {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
  }

  .readability-pill {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
    color: var(--text-muted);
    font-size: 11px;
  }

  .estimate-tag {
    font-size: 11px;
    color: var(--text-faint);
  }

  .meter {
    height: 5px;
    max-width: 170px;
    margin-top: 3px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    overflow: hidden;
  }

  .meter-fill {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .inline-metric {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
  }

  .histogram {
    display: flex;
    align-items: flex-end;
    gap: 18px;
    margin-top: 12px;
    padding: 0 4px;
  }

  .bar-column {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    width: 54px;
    flex: 0 0 auto;
  }

  .bar-count {
    height: 14px;
    font-size: 11px;
    line-height: 14px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .bar-track {
    position: relative;
    width: 100%;
    height: 68px;
    border-bottom: 1px solid var(--border);
  }

  .bar-fill {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    display: block;
    background: var(--accent);
    border-radius: 3px 3px 0 0;
    opacity: 0.85;
  }

  .bar-label {
    font-size: 11px;
    color: var(--text-muted);
  }

  .histogram-legend {
    margin: 10px 0 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .two-col {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 10px;
  }

  .metric-note {
    margin: 6px 0 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .wpm-wrap {
    position: relative;
  }

  .wpm-button {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .wpm-button:hover,
  .wpm-button.active {
    background: var(--bg);
    color: var(--text);
  }

  .wpm-popover {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 20;
    width: 180px;
    padding: 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
  }

  .wpm-label {
    display: block;
    margin-bottom: 6px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .wpm-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .wpm-row input {
    width: 84px;
    height: 28px;
    padding: 0 7px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }

  .wpm-row input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .wpm-unit {
    font-size: 12px;
    color: var(--text-muted);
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

  .link-button:hover:not(:disabled) {
    text-decoration: underline;
  }

  .link-button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .readability-error {
    margin-top: 10px;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: 3px;
  }
</style>
