<script lang="ts">
  import { CATEGORY_LABELS, SEVERITY_LABELS } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type {
    Category,
    Correction,
    CorrectionSeverity,
    CorrectionState,
  } from "$lib/types";

  type SortMode = "order" | "category" | "severity";
  type StateFilter = "all" | "pending" | "accepted" | "rejected";
  type OpenMenu = "categories" | "sort" | null;

  const CATEGORIES: Category[] = [
    "grammar",
    "spelling",
    "punctuation",
    "capitalisation",
    "style",
  ];
  const CATEGORY_ORDER: Record<Category, number> = {
    grammar: 0,
    spelling: 1,
    punctuation: 2,
    capitalisation: 3,
    style: 4,
  };
  const SEVERITY_ORDER: Record<CorrectionSeverity, number> = {
    high: 0,
    medium: 1,
    low: 2,
  };
  const SORT_OPTIONS: { value: SortMode; label: string }[] = [
    { value: "order", label: "Document order" },
    { value: "category", label: "Category" },
    { value: "severity", label: "Severity" },
  ];
  const FILTER_OPTIONS: { value: StateFilter; label: string }[] = [
    { value: "all", label: "All corrections" },
    { value: "pending", label: "Pending" },
    { value: "accepted", label: "Accepted" },
    { value: "rejected", label: "Rejected" },
  ];

  let visibleCategories = $state<Record<Category, boolean>>({
    grammar: true,
    spelling: true,
    punctuation: true,
    capitalisation: true,
    style: true,
  });
  let sortMode = $state<SortMode>("order");
  let stateFilter = $state<StateFilter>("all");
  let openMenu = $state<OpenMenu>(null);
  let menuWrapEl: HTMLDivElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();

  interface CardItem {
    correction: Correction;
    state: CorrectionState;
    selected: boolean;
    reason: string | null;
  }

  const count = $derived(app.output.corrections.length);
  const stale = $derived(app.correctionsStale);
  const filtersActive = $derived(
    stateFilter !== "all" || CATEGORIES.some((category) => !visibleCategories[category]),
  );
  const cards = $derived.by<CardItem[]>(() => {
    const items: CardItem[] = app.output.corrections.map((correction) => ({
      correction,
      state: app.correctionState(correction.id),
      selected: app.output.selectedCorrectionId === correction.id,
      reason: app.explanationReason(correction.id),
    }));
    const visible = items.filter(
      (item) =>
        visibleCategories[item.correction.category] &&
        (stateFilter === "all" || item.state === stateFilter),
    );
    if (sortMode === "category") {
      visible.sort(
        (a, b) =>
          CATEGORY_ORDER[a.correction.category] -
          CATEGORY_ORDER[b.correction.category],
      );
    } else if (sortMode === "severity") {
      visible.sort(
        (a, b) =>
          SEVERITY_ORDER[a.correction.severity] -
          SEVERITY_ORDER[b.correction.severity],
      );
    }
    return visible;
  });

  /** True when the card offers linter suggestions to pick from. */
  function hasAlternatives(correction: Correction): boolean {
    return (
      correction.suggestions.length > 1 ||
      (correction.needsReview && correction.suggestions.length > 0)
    );
  }

  /** Pick a different suggestion: swap the card's replacement. */
  function pickSuggestion(correction: Correction, replacement: string): void {
    app.pickCorrectionSuggestion(correction.id, replacement);
  }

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

  /** Bulk actions apply only to corrections visible under the current filters. */
  function acceptVisible(): void {
    app.acceptAll(cards.map((item) => item.correction.id));
  }

  function rejectVisible(): void {
    app.rejectAll(cards.map((item) => item.correction.id));
  }

  function toggleMenu(menu: Exclude<OpenMenu, null>): void {
    openMenu = openMenu === menu ? null : menu;
  }

  function toggleCategory(category: Category, event: Event): void {
    const checked = (event.currentTarget as HTMLInputElement).checked;
    visibleCategories = { ...visibleCategories, [category]: checked };
  }

  function chooseSort(value: SortMode): void {
    sortMode = value;
    openMenu = null;
  }

  function chooseFilter(value: StateFilter): void {
    stateFilter = value;
    openMenu = null;
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!openMenu || !menuWrapEl) {
      return;
    }
    const target = event.target as Node | null;
    if (target && !menuWrapEl.contains(target)) {
      openMenu = null;
    }
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (openMenu && event.key === "Escape") {
      openMenu = null;
    }
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<div class="corrections-tab">
  {#if count > 0 && app.settings?.activeMode !== "basic"}
    <div class="summary-box" aria-live="polite">
      <svg
        class="info-icon"
        viewBox="0 0 16 16"
        width="14"
        height="14"
        fill="none"
        stroke="currentColor"
        stroke-width="1.4"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <circle cx="8" cy="8" r="6.25" />
        <path d="M8 7.2v3.6" />
        <circle cx="8" cy="5.1" r="0.6" fill="currentColor" stroke="none" />
      </svg>
      <div class="summary-content">
        {#if app.explanation.status === "loading"}
          <span class="summary-text muted">Summarising corrections…</span>
        {:else if app.explanation.status === "done" && app.explanation.summary}
          <span class="summary-text">{app.explanation.summary}</span>
        {:else if app.explanation.status === "error"}
          <span class="summary-text error-text">
            Couldn't summarise the corrections: {app.explanation.error}
          </span>
          <button
            type="button"
            class="link-button"
            disabled={stale}
            onclick={() => app.retryExplanation()}
          >
            Retry
          </button>
        {:else}
          <span class="summary-text muted">
            {stale ? "Re-run proofread to summarise the corrections." : "No summary yet."}
          </span>
        {/if}
      </div>
    </div>
  {/if}

  <div class="toolbar">
    <button
      type="button"
      class="bulk-button"
      disabled={stale || cards.length === 0}
      onclick={acceptVisible}
    >
      <span class="round-icon accept" aria-hidden="true">
        <svg
          viewBox="0 0 16 16"
          width="11"
          height="11"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M3 8.5 6.5 12 13 4.5" />
        </svg>
      </span>
      {filtersActive ? `Accept shown (${cards.length})` : `Accept all (${cards.length})`}
    </button>
    <button
      type="button"
      class="bulk-button"
      disabled={stale || cards.length === 0}
      onclick={rejectVisible}
    >
      <span class="round-icon reject" aria-hidden="true">
        <svg
          viewBox="0 0 16 16"
          width="11"
          height="11"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M4 4l8 8" />
          <path d="M12 4L4 12" />
        </svg>
      </span>
      {filtersActive ? `Reject shown (${cards.length})` : `Reject all (${cards.length})`}
    </button>
    {#if stale}
      <span class="stale-note" role="status">Text changed: re-run</span>
    {/if}
    <div class="toolbar-actions" bind:this={menuWrapEl}>
      <button
        type="button"
        class="icon-button {openMenu === 'categories' ? 'active' : ''}"
        aria-label="Visible categories"
        title="Visible categories"
        aria-haspopup="menu"
        aria-expanded={openMenu === "categories"}
        onclick={() => toggleMenu("categories")}
      >
        <svg
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.75"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M3 5h18l-7 8v6l-4-2v-4z" />
        </svg>
      </button>
      <button
        type="button"
        class="icon-button {openMenu === 'sort' ? 'active' : ''}"
        aria-label="Sort and filter corrections"
        title="Sort and filter"
        aria-haspopup="menu"
        aria-expanded={openMenu === "sort"}
        onclick={() => toggleMenu("sort")}
      >
        <svg
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.75"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M4 7h16" />
          <path d="M7 12h10" />
          <path d="M10 17h4" />
        </svg>
      </button>

      {#if openMenu === "categories"}
        <div class="popover categories-popover" role="menu" aria-label="Visible categories">
          {#each CATEGORIES as category (category)}
            <label class="check-row">
              <input
                type="checkbox"
                checked={visibleCategories[category]}
                onchange={(event) => toggleCategory(category, event)}
              />
              <span class="cat-dot cat-{category}" aria-hidden="true"></span>
              <span>{CATEGORY_LABELS[category]}</span>
            </label>
          {/each}
        </div>
      {:else if openMenu === "sort"}
        <div class="popover sort-popover" role="menu" aria-label="Sort and filter corrections">
          <div class="menu-section">
            <span class="menu-heading">Sort by</span>
            {#each SORT_OPTIONS as option (option.value)}
              <button
                type="button"
                class="menu-option"
                role="menuitemradio"
                aria-checked={sortMode === option.value}
                onclick={() => chooseSort(option.value)}
              >
                <span class="check" aria-hidden="true">
                  {#if sortMode === option.value}
                    <svg
                      viewBox="0 0 16 16"
                      width="12"
                      height="12"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="2"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    >
                      <path d="M3 8.5 6.5 12 13 4.5" />
                    </svg>
                  {/if}
                </span>
                {option.label}
              </button>
            {/each}
          </div>
          <div class="menu-section">
            <span class="menu-heading">Show</span>
            {#each FILTER_OPTIONS as option (option.value)}
              <button
                type="button"
                class="menu-option"
                role="menuitemradio"
                aria-checked={stateFilter === option.value}
                onclick={() => chooseFilter(option.value)}
              >
                <span class="check" aria-hidden="true">
                  {#if stateFilter === option.value}
                    <svg
                      viewBox="0 0 16 16"
                      width="12"
                      height="12"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="2"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    >
                      <path d="M3 8.5 6.5 12 13 4.5" />
                    </svg>
                  {/if}
                </span>
                {option.label}
              </button>
            {/each}
          </div>
        </div>
      {/if}
    </div>
  </div>

  <div
    class="cards {stale ? 'stale' : ''} {cards.length === 0 ? 'empty' : ''}"
    bind:this={listEl}
  >
    {#if cards.length === 0}
      <p class="no-corrections">
        {count === 0 ? "Nothing to change." : "No corrections match these filters."}
      </p>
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
              {#if item.correction.optional}
                <span class="pill optional-pill">Optional</span>
              {/if}
              {#if item.correction.warnings.length > 0}
                <span class="pill warning-pill">Verify</span>
              {/if}
              {#if item.state === "accepted"}
                <span class="state-label">Accepted</span>
              {:else if item.state === "rejected"}
                <span class="state-label">Rejected</span>
              {/if}
            </span>
            <span class="change">
              {#if item.correction.needsReview}
                <span class="needs-review-pill" role="status">Needs review</span>
                <span class="before flagged">{item.correction.orig}</span>
              {:else}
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
              {/if}
            </span>
            {#if item.reason}
              <span class="reason">{item.reason}</span>
            {/if}
            {#each item.correction.warnings as warning, index (index)}
              <span class="warning" role="status">New lint issue: {warning}</span>
            {/each}
          </button>

          {#if hasAlternatives(item.correction)}
            <div class="suggestion-picker">
              <span class="suggestion-label">Suggestions</span>
              {#each item.correction.suggestions as suggestion, index (index)}
                <button
                  type="button"
                  class="suggestion-option {item.correction.replacement === suggestion.replacement
                    ? 'active'
                    : ''}"
                  aria-pressed={item.correction.replacement === suggestion.replacement}
                  disabled={stale}
                  onclick={() => pickSuggestion(item.correction, suggestion.replacement)}
                >
                  {suggestion.label}
                </button>
              {/each}
            </div>
          {/if}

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
              <svg
                viewBox="0 0 16 16"
                width="13"
                height="13"
                fill="none"
                stroke="currentColor"
                stroke-width="1.75"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <path d="M3 8.5 6.5 12 13 4.5" />
              </svg>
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
              <svg
                viewBox="0 0 16 16"
                width="13"
                height="13"
                fill="none"
                stroke="currentColor"
                stroke-width="1.75"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <path d="M4 4l8 8" />
                <path d="M12 4L4 12" />
              </svg>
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
</div>

<style>
  .corrections-tab {
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    min-height: 0;
  }

  .summary-box {
    display: flex;
    align-items: flex-start;
    flex-shrink: 0;
    gap: 8px;
    margin: 10px 16px 0;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    font-size: 12.5px;
    line-height: 1.5;
  }

  .info-icon {
    flex-shrink: 0;
    margin-top: 2px;
    color: var(--accent);
  }

  .summary-content {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .summary-text {
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .summary-text.muted {
    color: var(--text-muted);
  }

  .summary-text.error-text {
    color: var(--danger);
  }

  .toolbar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 16px;
    flex-shrink: 0;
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

  .toolbar-actions {
    position: relative;
    display: flex;
    align-items: center;
    gap: 2px;
    margin-left: auto;
  }

  .icon-button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .icon-button:hover,
  .icon-button.active {
    background: var(--bg);
    color: var(--text);
  }

  .popover {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 20;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
  }

  .categories-popover {
    min-width: 176px;
  }

  .sort-popover {
    min-width: 190px;
  }

  .check-row {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 28px;
    padding: 0 6px;
    border-radius: 5px;
    font-size: 12px;
    color: var(--text);
    cursor: pointer;
  }

  .check-row:hover {
    background: var(--bg);
  }

  .check-row input {
    margin: 0;
    accent-color: var(--accent);
  }

  .cat-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-muted);
  }

  .cat-dot.cat-grammar {
    background: var(--lint-grammar);
  }

  .cat-dot.cat-spelling {
    background: var(--lint-spelling);
  }

  .cat-dot.cat-punctuation {
    background: var(--lint-punctuation);
  }

  .cat-dot.cat-capitalisation {
    background: var(--accent);
  }

  .cat-dot.cat-style {
    background: var(--lint-style);
  }

  .menu-section + .menu-section {
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid var(--border);
  }

  .menu-heading {
    display: block;
    padding: 3px 6px 4px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .menu-option {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 26px;
    padding: 0 6px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    text-align: left;
    cursor: pointer;
  }

  .menu-option:hover {
    background: var(--bg);
  }

  .check {
    display: inline-grid;
    place-items: center;
    width: 12px;
    height: 12px;
    color: var(--accent);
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

  .cards {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 0 16px 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .cards.stale {
    opacity: 0.5;
  }

  .cards.empty {
    justify-content: center;
    padding-top: 16px;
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
    flex-shrink: 0;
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
    background: var(--selection);
  }

  .card.accepted {
    border-left-color: var(--diff-add);
  }

  .card.rejected {
    border-left-color: var(--diff-del);
  }

  .card.accepted .state-label {
    color: var(--diff-add);
  }

  .card.rejected .state-label {
    color: var(--diff-del);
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
    border-radius: 999px;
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

  .pill.optional-pill {
    color: var(--accent);
  }

  .pill.warning-pill {
    color: var(--lint-grammar);
  }

  .warning {
    display: block;
    margin-top: 6px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--lint-grammar);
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
    border-radius: 3px;
  }

  .after {
    color: var(--diff-add);
    background: var(--diff-add-bg);
    text-decoration: none;
    border-radius: 3px;
  }

  .card.rejected .after {
    color: var(--text-muted);
    text-decoration: line-through;
  }

  .needs-review-pill {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
    color: var(--lint-style);
    font-size: 11px;
    font-weight: 600;
    margin-right: 6px;
  }

  .before.flagged {
    color: var(--lint-style);
    background: var(--bg);
    text-decoration: underline dotted;
    border-radius: 3px;
  }

  .suggestion-picker {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
  }

  .suggestion-label {
    font-size: 11px;
    color: var(--text-muted);
  }

  .suggestion-option {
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

  .suggestion-option:hover:not(:disabled) {
    border-color: var(--accent);
  }

  .suggestion-option.active {
    border-color: var(--accent);
    color: var(--accent);
  }

  .suggestion-option:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .arrow {
    margin: 0 5px;
    color: var(--text-muted);
  }

  .empty-change {
    color: var(--text-faint);
  }

  .reason {
    display: block;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-muted);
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
    border-radius: 6px;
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
