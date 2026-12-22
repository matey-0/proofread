<script lang="ts">
  import { CATEGORY_LABELS, SEVERITY_LABELS } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type { Correction, CorrectionState } from "$lib/types";

  let collapsed = $state(false);
  let listEl: HTMLDivElement | undefined = $state();

  interface CardItem {
    correction: Correction;
    state: CorrectionState;
    selected: boolean;
  }

  const count = $derived(app.output.corrections.length);
  const stale = $derived(app.correctionsStale);
  const cards = $derived.by<CardItem[]>(() =>
    app.output.corrections.map((correction) => ({
      correction,
      state: app.correctionState(correction.id),
      selected: app.output.selectedCorrectionId === correction.id,
    })),
  );

  $effect(() => {
    const id = app.output.selectedCorrectionId;
    if (!id || !listEl) {
      return;
    }
    const card = listEl.querySelector<HTMLElement>(
      `[data-correction-id="${id}"]`,
    );
    card?.scrollIntoView({ block: "nearest" });
  });

  function select(id: string): void {
    app.selectCorrection(id);
  }
</script>

{#if app.output.status === "done"}
  <section class="analysis-panel" aria-label="Corrections">
    <header class="panel-header">
      <div class="tab-strip">
        <span class="tab active">
          Corrections
          <span class="count">{count}</span>
        </span>
        <button
          type="button"
          class="collapse-button"
          aria-expanded={!collapsed}
          aria-label={collapsed ? "Expand corrections panel" : "Collapse corrections panel"}
          title={collapsed ? "Expand" : "Collapse"}
          onclick={() => (collapsed = !collapsed)}
        >
          <svg
            viewBox="0 0 16 16"
            width="14"
            height="14"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
            class={collapsed ? "chevron collapsed" : "chevron"}
            aria-hidden="true"
          >
            <path d="M4 6l4 4 4-4" />
          </svg>
        </button>
      </div>

      {#if !collapsed}
        <div class="toolbar">
          <button
            type="button"
            class="bulk-button"
            disabled={stale || count === 0}
            onclick={() => app.acceptAll()}
          >
            <span class="round-icon accept" aria-hidden="true">✓</span>
            Accept all
          </button>
          <button
            type="button"
            class="bulk-button"
            disabled={stale || count === 0}
            onclick={() => app.rejectAll()}
          >
            <span class="round-icon reject" aria-hidden="true">✕</span>
            Reject all
          </button>
          {#if stale}
            <span class="stale-note" role="status">Text changed: re-run</span>
          {/if}
        </div>
      {/if}
    </header>

    {#if !collapsed}
      <div
        class="cards {stale ? 'stale' : ''} {count === 0 ? 'empty' : ''}"
        bind:this={listEl}
      >
        {#if count === 0}
          <p class="no-corrections">No corrections.</p>
        {:else}
          {#each cards as item (item.correction.id)}
            <article
              class="card {item.selected ? 'selected' : ''} {item.state === 'accepted' ? 'accepted' : ''} {item.state === 'rejected' ? 'rejected' : ''}"
              data-correction-id={item.correction.id}
            >
              <button
                type="button"
                class="card-select"
                aria-pressed={item.selected}
                onclick={() => select(item.correction.id)}
              >
                <span class="card-top">
                  <span class="pill category cat-{item.correction.category}">
                    {CATEGORY_LABELS[item.correction.category]}
                  </span>
                  <span class="pill severity sev-{item.correction.severity}">
                    {SEVERITY_LABELS[item.correction.severity]}
                  </span>
                  {#if item.state === "accepted"}
                    <span class="state-label">Accepted</span>
                  {:else if item.state === "rejected"}
                    <span class="state-label">Rejected</span>
                  {/if}
                </span>
                <span class="change">
                  {#if item.correction.orig.length > 0}
                    <del class="before">{item.correction.orig}</del>
                  {:else}
                    <span class="empty-change" aria-label="nothing">∅</span>
                  {/if}
                  <span class="arrow" aria-hidden="true">→</span>
                  {#if item.correction.replacement.length > 0}
                    <ins class="after">{item.correction.replacement}</ins>
                  {:else}
                    <span class="empty-change" aria-label="nothing">∅</span>
                  {/if}
                </span>
              </button>

              <div class="card-actions">
                <button
                  type="button"
                  class="state-button accept {item.state === 'accepted' ? 'active' : ''}"
                  aria-label="Accept correction"
                  aria-pressed={item.state === "accepted"}
                  title="Accept"
                  disabled={stale}
                  onclick={() => app.acceptCorrection(item.correction.id)}
                >
                  ✓
                </button>
                <button
                  type="button"
                  class="state-button reject {item.state === 'rejected' ? 'active' : ''}"
                  aria-label="Reject correction"
                  aria-pressed={item.state === "rejected"}
                  title="Reject"
                  disabled={stale}
                  onclick={() => app.rejectCorrection(item.correction.id)}
                >
                  ✕
                </button>
                {#if item.state !== "pending"}
                  <button
                    type="button"
                    class="undo-button"
                    disabled={stale}
                    onclick={() => app.undoCorrection(item.correction.id)}
                  >
                    Undo
                  </button>
                {/if}
              </div>
            </article>
          {/each}
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .analysis-panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: 46%;
    border-top: 1px solid var(--border);
    background: var(--bg-raised);
  }

  .panel-header {
    flex-shrink: 0;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
  }

  .tab-strip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 34px;
  }

  .tab {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 34px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
    border-bottom: 2px solid var(--accent);
  }

  .count {
    display: inline-grid;
    place-items: center;
    min-width: 18px;
    height: 16px;
    padding: 0 5px;
    border-radius: 8px;
    background: var(--bg);
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .collapse-button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .collapse-button:hover {
    background: var(--bg);
    color: var(--text);
  }

  .chevron {
    transition: transform 120ms ease;
  }

  .chevron.collapsed {
    transform: rotate(-90deg);
  }

  @media (prefers-reduced-motion: reduce) {
    .chevron {
      transition: none;
    }
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 0;
  }

  .bulk-button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 9px 0 5px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .bulk-button:hover:not(:disabled) {
    border-color: var(--text-faint);
  }

  .bulk-button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .round-icon {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    font-size: 11px;
    font-weight: 700;
    line-height: 1;
  }

  .round-icon.accept {
    background: var(--diff-add-bg);
    color: var(--diff-add);
    border: 1px solid var(--diff-add);
  }

  .round-icon.reject {
    background: var(--diff-del-bg);
    color: var(--diff-del);
    border: 1px solid var(--diff-del);
  }

  .stale-note {
    margin-left: 4px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .cards {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 12px 16px 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .cards.stale {
    opacity: 0.5;
  }

  .cards.empty {
    justify-content: center;
  }

  .no-corrections {
    margin: 0;
    text-align: center;
    font-size: 13px;
    color: var(--text-muted);
  }

  .card {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 10px 10px 12px;
    border: 1px solid var(--border);
    border-left: 3px solid transparent;
    border-radius: 6px;
    background: var(--bg-output);
  }

  .card:hover {
    border-color: var(--text-faint);
  }

  .card.selected {
    border-color: var(--accent);
    border-left-color: var(--accent);
    background: var(--selection);
  }

  .card.accepted {
    border-left-color: var(--diff-add);
  }

  .card.rejected {
    border-left-color: var(--diff-del);
  }

  .card-select {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .card.accepted .card-select {
    opacity: 0.55;
  }

  .card-top {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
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

  .pill.category.cat-grammar {
    color: var(--lint-grammar);
  }

  .pill.category.cat-spelling {
    color: var(--lint-spelling);
  }

  .pill.category.cat-punctuation {
    color: var(--lint-punctuation);
  }

  .pill.category.cat-capitalisation {
    color: var(--accent);
  }

  .pill.category.cat-style {
    color: var(--lint-style);
  }

  .pill.severity.sev-medium {
    color: var(--lint-grammar);
  }

  .pill.severity.sev-high {
    color: var(--diff-del);
  }

  .state-label {
    font-size: 11px;
    color: var(--text-muted);
  }

  .change {
    font-size: 14px;
    line-height: 1.45;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    color: var(--text);
  }

  .before {
    color: var(--diff-del);
    background: var(--diff-del-bg);
    text-decoration: line-through;
    border-radius: 2px;
  }

  .after {
    color: var(--diff-add);
    background: var(--diff-add-bg);
    text-decoration: none;
    border-radius: 2px;
  }

  .card.rejected .after {
    color: var(--text-muted);
    text-decoration: line-through;
  }

  .arrow {
    margin: 0 5px;
    color: var(--text-muted);
  }

  .empty-change {
    color: var(--text-faint);
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    padding-top: 1px;
  }

  .state-button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border: 1px solid var(--border);
    border-radius: 50%;
    background: transparent;
    font: inherit;
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
  }

  .state-button.accept {
    color: var(--diff-add);
  }

  .state-button.reject {
    color: var(--diff-del);
  }

  .state-button:hover:not(:disabled) {
    background: var(--bg);
  }

  .state-button.accept.active {
    border-color: var(--diff-add);
    background: var(--diff-add-bg);
  }

  .state-button.reject.active {
    border-color: var(--diff-del);
    background: var(--diff-del-bg);
  }

  .undo-button {
    height: 26px;
    padding: 0 7px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }

  .undo-button:hover:not(:disabled) {
    color: var(--text);
    background: var(--bg);
  }

  .state-button:disabled,
  .undo-button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
