<script lang="ts">
  import { tick } from "svelte";
  import {
    CATEGORY_LABELS,
    SEVERITY_LABELS,
    buildSentenceCards,
    dictionaryCandidateFor,
    isFlaggedCard,
    type SentenceCardData,
  } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type { Category, CorrectionSeverity } from "$lib/types";

  type SortMode = "order" | "category" | "severity";
  type StateFilter = "all" | "flagged" | "pending" | "accepted" | "rejected";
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
    { value: "all", label: "All sentences" },
    { value: "flagged", label: "Flagged" },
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
  let expandedGroups = $state<Record<string, boolean>>({});
  let editingHunkId = $state<string | null>(null);
  let editingValue = $state("");
  let editInputEl: HTMLInputElement | undefined = $state();
  let menuWrapEl: HTMLDivElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();

  const count = $derived(app.output.corrections.length);
  const stale = $derived(app.correctionsStale);
  const filtersActive = $derived(
    stateFilter !== "all" ||
      CATEGORIES.some((category) => !visibleCategories[category]),
  );

  const allCards = $derived(
    buildSentenceCards(
      app.output.sourceText,
      app.output.corrections,
      app.output.groups,
      app.output.correctionStates,
    ),
  );
  const flaggedCount = $derived(
    allCards.filter((card) => isFlaggedCard(card)).length,
  );

  interface RenderedAlternative {
    id: string;
    source: string;
    replacement: string;
    reason: string | null;
  }

  interface RenderedHunk {
    hunk: SentenceCardData["corrections"][number];
    state: ReturnType<typeof app.correctionState>;
    selected: boolean;
    reason: string | null;
    dictionaryTerm: string | null;
    alternativeAction: RenderedAlternative | null;
  }

  interface RenderedCard {
    data: SentenceCardData;
    selected: boolean;
    expanded: boolean;
    ids: string[];
    reasons: string[];
    label: string | null;
    dictionaryTerms: string[];
    alternatives: RenderedAlternative[];
    hunks: RenderedHunk[];
  }

  const cards = $derived.by<RenderedCard[]>(() => {
    const selectedId = app.output.selectedCorrectionId;
    const visible = allCards.filter((card) => {
      const matchesCategory = card.categories.some((c) => visibleCategories[c]);
      if (!matchesCategory) {
        return false;
      }
      if (stateFilter === "all") {
        return true;
      }
      if (stateFilter === "flagged") {
        return isFlaggedCard(card);
      }
      if (card.state === stateFilter) {
        return true;
      }
      return card.corrections.some(
        (correction) => app.correctionState(correction.id) === stateFilter,
      );
    });
    if (sortMode === "category") {
      visible.sort(
        (a, b) =>
          CATEGORY_ORDER[a.primaryCategory] - CATEGORY_ORDER[b.primaryCategory],
      );
    } else if (sortMode === "severity") {
      visible.sort(
        (a, b) => SEVERITY_ORDER[a.severity] - SEVERITY_ORDER[b.severity],
      );
    }
    return visible.map((data) => {
      const hunks: RenderedHunk[] = data.corrections.map((hunk) => {
        const state = app.correctionState(hunk.id);
        const candidate =
          state === "rejected" ? dictionaryCandidateFor(hunk) : null;
        const dictionaryTerm =
          candidate && !app.dictionaryHas(candidate) ? candidate : null;
        const alt = hunk.alternative;
        const alternativeAction =
          alt &&
          (alt.replacement !== hunk.replacement || state !== "accepted")
            ? {
                id: hunk.id,
                source: alt.source,
                replacement: alt.replacement,
                reason: alt.reason ?? null,
              }
            : null;
        return {
          hunk,
          state,
          selected: selectedId === hunk.id,
          reason:
            app.explanationReason(hunk.id) ??
            hunk.explanation ??
            hunk.alternative?.reason ??
            null,
          dictionaryTerm,
          alternativeAction,
        };
      });
      const dictionaryTerms: string[] = [];
      const alternatives: RenderedAlternative[] = [];
      for (const item of hunks) {
        if (
          item.dictionaryTerm &&
          !dictionaryTerms.some(
            (existing) =>
              existing.toLowerCase() === item.dictionaryTerm!.toLowerCase(),
          )
        ) {
          dictionaryTerms.push(item.dictionaryTerm);
        }
        if (item.alternativeAction) {
          alternatives.push(item.alternativeAction);
        }
      }
      return {
        data,
        selected:
          selectedId !== null &&
          data.corrections.some((c) => c.id === selectedId),
        expanded: Boolean(expandedGroups[data.group.id]),
        ids: data.corrections.map((c) => c.id),
        reasons: groupReasons(data),
        label: stateLabel(data.state),
        dictionaryTerms,
        alternatives,
        hunks,
      };
    });
  });

  const visibleCorrectionIds = $derived(
    cards.flatMap((card) => card.ids),
  );

  const selectedCardIndex = $derived.by(() => {
    return cards.findIndex((card) => card.selected);
  });

  $effect(() => {
    // Clear manual expand and inline edit state on a brand-new proofread run.
    void app.output.runId;
    expandedGroups = {};
    editingHunkId = null;
    editingValue = "";
  });

  $effect(() => {
    if (stale && editingHunkId !== null) {
      editingHunkId = null;
    }
  });

  async function startEdit(id: string, currentReplacement: string): Promise<void> {
    if (stale) {
      return;
    }
    editingHunkId = id;
    editingValue = currentReplacement;
    await tick();
    editInputEl?.focus();
    editInputEl?.select();
  }

  function commitEdit(): void {
    if (!editingHunkId || stale) {
      editingHunkId = null;
      return;
    }
    app.editCorrectionReplacement(editingHunkId, editingValue);
    editingHunkId = null;
  }

  function cancelEdit(): void {
    editingHunkId = null;
  }

  function onEditKeydown(event: KeyboardEvent): void {
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      commitEdit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancelEdit();
    }
  }

  $effect(() => {
    const id = app.output.selectedCorrectionId;
    if (!id || !listEl) {
      return;
    }
    const parent = cards.find((card) => card.ids.includes(id));
    if (parent) {
      // Auto-expand a multi-edit card when one of its non-first hunks is
      // clicked from the output pane.
      if (
        parent.ids.length > 1 &&
        parent.ids[0] !== id &&
        !expandedGroups[parent.data.group.id]
      ) {
        expandedGroups = { ...expandedGroups, [parent.data.group.id]: true };
      }
      const el = listEl.querySelector<HTMLElement>(
        `[data-group-id="${parent.data.group.id}"]`,
      );
      el?.scrollIntoView({ block: "nearest" });
    }
  });

  function selectCard(card: RenderedCard): void {
    const first = card.ids[0];
    if (first) {
      app.selectCorrection(first);
    }
  }

  function toggleExpand(groupId: string): void {
    expandedGroups = {
      ...expandedGroups,
      [groupId]: !expandedGroups[groupId],
    };
  }

  function acceptVisible(): void {
    app.acceptAll(visibleCorrectionIds);
  }

  function rejectVisible(): void {
    app.rejectAll(visibleCorrectionIds);
  }

  function stepSelection(delta: number): void {
    if (cards.length === 0) {
      return;
    }
    let nextIndex: number;
    if (selectedCardIndex < 0) {
      nextIndex = delta > 0 ? 0 : cards.length - 1;
    } else {
      nextIndex = Math.max(
        0,
        Math.min(cards.length - 1, selectedCardIndex + delta),
      );
    }
    const nextCard = cards[nextIndex];
    if (nextCard) {
      selectCard(nextCard);
    }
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

  function isTextEditingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) {
      return false;
    }
    return Boolean(
      target.closest(
        "input, textarea, select, [contenteditable='true'], .cm-editor",
      ),
    );
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (openMenu && event.key === "Escape") {
      openMenu = null;
      return;
    }
    if (app.settingsOpen || app.optionsPopoverOpen || cards.length === 0) {
      return;
    }
    if (
      event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      (event.key === "ArrowDown" || event.key === "ArrowUp")
    ) {
      event.preventDefault();
      stepSelection(event.key === "ArrowDown" ? 1 : -1);
    }
  }

  function onListKeydown(event: KeyboardEvent): void {
    if (
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      cards.length === 0 ||
      isTextEditingTarget(event.target)
    ) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key === "j" || event.key === "ArrowDown") {
      event.preventDefault();
      stepSelection(1);
      return;
    }
    if (key === "k" || event.key === "ArrowUp") {
      event.preventDefault();
      stepSelection(-1);
      return;
    }
    const current = selectedCardIndex >= 0 ? cards[selectedCardIndex] : null;
    if (!current || stale) {
      return;
    }
    if (key === "a") {
      event.preventDefault();
      app.acceptGroup(current.ids);
    } else if (key === "r" || event.key === "Backspace") {
      event.preventDefault();
      app.rejectGroup(current.ids);
    } else if (key === "u") {
      event.preventDefault();
      app.undoGroup(current.ids);
    } else if (key === "e" && current.ids.length > 1) {
      event.preventDefault();
      toggleExpand(current.data.group.id);
    }
  }

  function groupReasons(card: SentenceCardData): string[] {
    const out: string[] = [];
    for (const correction of card.corrections) {
      const reason =
        app.explanationReason(correction.id) ??
        correction.explanation ??
        correction.alternative?.reason ??
        null;
      if (reason && !out.includes(reason)) {
        out.push(reason);
      }
    }
    return out;
  }

  function stateLabel(state: SentenceCardData["state"]): string | null {
    if (state === "accepted") return "Accepted";
    if (state === "rejected") return "Rejected";
    if (state === "mixed") return "Mixed";
    return null;
  }
</script>

<svelte:window
  onpointerdown={onWindowPointerDown}
  onkeydown={onWindowKeydown}
/>

<div class="corrections-tab">
  {#if count > 0}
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
            {stale
              ? "Re-run proofread to summarise the corrections."
              : app.isStreaming
                ? "Summary runs once all chunks finish."
                : "Explanations run on demand in Fast mode."}
          </span>
          {#if !stale && !app.isStreaming && app.output.status === "done"}
            <button
              type="button"
              class="link-button"
              onclick={() => void app.requestExplanation()}
            >
              Explain all
            </button>
          {/if}
        {/if}
      </div>
    </div>
  {/if}

  <div class="toolbar">
    <button
      type="button"
      class="bulk-button"
      disabled={stale || visibleCorrectionIds.length === 0}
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
      {filtersActive
        ? `Accept shown (${cards.length})`
        : `Accept all (${cards.length})`}
    </button>
    <button
      type="button"
      class="bulk-button"
      disabled={stale || visibleCorrectionIds.length === 0}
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
      {filtersActive
        ? `Reject shown (${cards.length})`
        : `Reject all (${cards.length})`}
    </button>
    {#if flaggedCount > 0 || stateFilter === "flagged"}
      <button
        type="button"
        class="triage-button {stateFilter === 'flagged' ? 'active' : ''}"
        aria-pressed={stateFilter === "flagged"}
        title="Show only flagged edits (Protected, Guard, Optional, Alternative, Verify)"
        onclick={() =>
          (stateFilter = stateFilter === "flagged" ? "all" : "flagged")}
      >
        Flagged ({flaggedCount})
      </button>
    {/if}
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
        <div
          class="popover categories-popover"
          role="menu"
          aria-label="Visible categories"
        >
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
        <div
          class="popover sort-popover"
          role="menu"
          aria-label="Sort and filter corrections"
        >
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

  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="cards {stale ? 'stale' : ''} {cards.length === 0 ? 'empty' : ''}"
    role="region"
    bind:this={listEl}
    tabindex={cards.length > 0 ? 0 : undefined}
    aria-label="Changed sentences (j/k or Alt+Up/Down to move, a accept, r reject, e expand)"
    onkeydown={onListKeydown}
  >
    {#if cards.length === 0}
      <p class="no-corrections">
        {count === 0
          ? "Nothing to change."
          : stateFilter === "flagged"
            ? "No flagged corrections in this run."
            : "No corrections match these filters."}
      </p>
    {:else}
      {#each cards as card (card.data.group.id)}
        <article
          class="card {card.selected ? 'selected' : ''} {card.data.state === 'accepted'
            ? 'accepted'
            : ''} {card.data.state === 'rejected' ? 'rejected' : ''}"
          data-group-id={card.data.group.id}
        >
          <div class="card-main">
            <button
              type="button"
              class="card-select"
              aria-pressed={card.selected}
              onclick={() => selectCard(card)}
            >
              <span class="card-top">
                {#each card.data.categories as category (category)}
                  <span class="pill category cat-{category}">
                    {CATEGORY_LABELS[category]}
                  </span>
                {/each}
                <span class="pill severity sev-{card.data.severity}">
                  {SEVERITY_LABELS[card.data.severity]}
                </span>
                {#if card.ids.length > 1}
                  <span class="pill count-pill">
                    {card.ids.length} edits
                  </span>
                {/if}
                {#if card.data.protected}
                  <span
                    class="pill protected-pill"
                    title={card.data.protectedReasons.join("; ") || "Protected span"}
                  >
                    Protected
                  </span>
                {/if}
                {#if card.data.optional}
                  <span class="pill optional-pill">Optional</span>
                {/if}
                {#if card.data.hasAlternative}
                  <span class="pill alt-pill">Alternative</span>
                {/if}
                {#if card.data.guardRejected}
                  <span class="pill guard-pill">Guard</span>
                {:else if card.data.warnings.length > 0}
                  <span class="pill warning-pill">Verify</span>
                {/if}
                {#if card.label}
                  <span class="state-label">{card.label}</span>
                {/if}
              </span>

              <div class="sentence-compare">
                <p class="sentence-row before-row">
                  <span class="row-tag" aria-hidden="true">Before</span>
                  <span class="sentence-body">
                    {#each card.data.segments as seg, i (i)}{#if seg.kind === "equal"}{seg.text}{:else if seg.correction.orig.length > 0}<del
                          class="before">{seg.correction.orig}</del
                        >{/if}{/each}
                  </span>
                </p>
                <p class="sentence-row after-row">
                  <span class="row-tag" aria-hidden="true">After</span>
                  <span class="sentence-body">
                    {#each card.data.segments as seg, i (i)}{#if seg.kind === "equal"}{seg.text}{:else if seg.correction.replacement.length > 0}<ins
                          class="after {seg.state === 'rejected'
                            ? 'rejected-after'
                            : ''}">{seg.correction.replacement}</ins
                        >{/if}{/each}
                  </span>
                </p>
              </div>

              {#if !card.expanded && card.reasons.length > 0}
                <span class="reason">{card.reasons.join(" ")}</span>
              {/if}
              {#if !card.expanded}
                {#each card.data.protectedReasons as reason, index (index)}
                  <span class="protected-note" role="status"
                    >Protected: {reason}</span
                  >
                {/each}
                {#each card.data.warnings as warning, index (index)}
                  <span class="warning" role="status">{warning}</span>
                {/each}
              {/if}
            </button>

            <div class="card-actions">
              <button
                type="button"
                class="state-button accept {card.data.state === 'accepted'
                  ? 'active'
                  : ''}"
                aria-label="Accept sentence"
                aria-pressed={card.data.state === "accepted"}
                title="Accept sentence (a)"
                disabled={stale}
                onclick={() => app.acceptGroup(card.ids)}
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
                class="state-button reject {card.data.state === 'rejected'
                  ? 'active'
                  : ''}"
                aria-label="Reject sentence"
                aria-pressed={card.data.state === "rejected"}
                title="Reject sentence (r)"
                disabled={stale}
                onclick={() => app.rejectGroup(card.ids)}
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
              {#if card.data.state !== "pending"}
                <button
                  type="button"
                  class="undo-button"
                  title="Reset sentence (u)"
                  disabled={stale}
                  onclick={() => app.undoGroup(card.ids)}
                >
                  Undo
                </button>
              {/if}
            </div>
          </div>

          {#if card.ids.length === 1 && editingHunkId === card.ids[0]}
            <form
              class="inline-edit"
              onsubmit={(event) => {
                event.preventDefault();
                commitEdit();
              }}
            >
              <input
                type="text"
                class="inline-edit-input"
                aria-label="Edit suggested replacement"
                bind:this={editInputEl}
                value={editingValue}
                oninput={(event) =>
                  (editingValue = (event.currentTarget as HTMLInputElement).value)}
                onkeydown={onEditKeydown}
              />
              <button type="submit" class="inline-edit-apply">Apply</button>
              <button
                type="button"
                class="dict-button"
                onclick={cancelEdit}
              >
                Cancel
              </button>
            </form>
          {/if}

          {#if !card.expanded && (card.alternatives.length > 0 || card.dictionaryTerms.length > 0 || (!stale && app.output.status === "done" && (card.ids.length === 1 || (card.reasons.length === 0 && app.explanation.status !== "loading"))))}
            <div class="card-dict-bar">
              {#each card.alternatives as alt (alt.id)}
                <button
                  type="button"
                  class="alt-button"
                  title={alt.reason ?? `Switch to ${alt.source} suggestion`}
                  disabled={stale}
                  onclick={() => app.applyCorrectionAlternative(alt.id)}
                >
                  Use {alt.source}: “{alt.replacement}”
                </button>
              {/each}
              {#if !stale && app.output.status === "done" && card.ids.length === 1 && editingHunkId !== card.ids[0]}
                <button
                  type="button"
                  class="dict-button"
                  title="Edit suggested replacement inline"
                  onclick={() =>
                    void startEdit(
                      card.data.corrections[0].id,
                      card.data.corrections[0].replacement,
                    )}
                >
                  Edit
                </button>
              {/if}
              {#each card.dictionaryTerms as term (term)}
                <button
                  type="button"
                  class="dict-button"
                  onclick={() => void app.addToDictionary(term)}
                >
                  Add “{term}” to dictionary
                </button>
              {/each}
              {#if !stale && app.output.status === "done" && card.reasons.length === 0 && app.explanation.status !== "loading"}
                <button
                  type="button"
                  class="dict-button explain-button"
                  disabled={app.explainingGroupId !== null}
                  onclick={() =>
                    void app.explainCard(
                      card.data.group.id,
                      card.data.corrections,
                    )}
                >
                  {app.explainingGroupId === card.data.group.id
                    ? "Explaining…"
                    : "Explain"}
                </button>
              {/if}
            </div>
          {/if}

          {#if card.ids.length > 1}
            <div class="card-footer">
              <button
                type="button"
                class="expand-toggle"
                aria-expanded={card.expanded}
                onclick={() => toggleExpand(card.data.group.id)}
              >
                <svg
                  class="expand-chevron {card.expanded ? 'open' : ''}"
                  viewBox="0 0 16 16"
                  width="12"
                  height="12"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.75"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d="M6 4l4 4-4 4" />
                </svg>
                {card.expanded
                  ? "Hide individual edits"
                  : `Show ${card.ids.length} edits`}
              </button>
            </div>

            {#if card.expanded}
              <div class="sub-edits" role="list" aria-label="Individual edits">
                {#each card.hunks as item (item.hunk.id)}
                  <div
                    class="sub-edit {item.selected
                      ? 'selected'
                      : ''} {item.state}"
                    role="listitem"
                    data-correction-id={item.hunk.id}
                  >
                    <button
                      type="button"
                      class="sub-select"
                      aria-pressed={item.selected}
                      onclick={() => app.selectCorrection(item.hunk.id)}
                    >
                      <span class="sub-top">
                        <span class="pill category cat-{item.hunk.category}">
                          {CATEGORY_LABELS[item.hunk.category]}
                        </span>
                        {#if item.hunk.protected}
                          <span
                            class="pill protected-pill"
                            title={item.hunk.protectedReason ?? "Protected span"}
                          >
                            Protected
                          </span>
                        {/if}
                        {#if item.hunk.optional}
                          <span class="pill optional-pill">Optional</span>
                        {/if}
                        {#if item.hunk.alternative}
                          <span class="pill alt-pill">Alternative</span>
                        {/if}
                        {#if item.hunk.guardRejected}
                          <span class="pill guard-pill">Guard</span>
                        {:else if item.hunk.warnings.length > 0}
                          <span class="pill warning-pill">Verify</span>
                        {/if}
                        {#if item.state !== "pending"}
                          <span class="state-label">
                            {item.state === "accepted"
                              ? "Accepted"
                              : "Rejected"}
                          </span>
                        {/if}
                      </span>
                      <span class="change">
                        {#if item.hunk.orig.length > 0}
                          <del class="before">{item.hunk.orig}</del>
                        {:else}
                          <span class="empty-change" aria-label="nothing"
                            >∅</span
                          >
                        {/if}
                        <span class="arrow" aria-hidden="true">→</span>
                        {#if item.hunk.replacement.length > 0}
                          <ins class="after">{item.hunk.replacement}</ins>
                        {:else}
                          <span class="empty-change" aria-label="nothing"
                            >∅</span
                          >
                        {/if}
                      </span>
                      {#if item.reason}
                        <span class="reason">{item.reason}</span>
                      {/if}
                      {#if item.hunk.protected && item.hunk.protectedReason}
                        <span class="protected-note" role="status"
                          >Protected: {item.hunk.protectedReason}</span
                        >
                      {/if}
                      {#each item.hunk.warnings as warning, index (index)}
                        <span class="warning" role="status">{warning}</span>
                      {/each}
                    </button>

                    <div class="sub-actions">
                      {#if !stale && app.output.status === "done" && editingHunkId !== item.hunk.id}
                        <button
                          type="button"
                          class="dict-button compact"
                          title="Edit suggested replacement inline"
                          onclick={() =>
                            void startEdit(item.hunk.id, item.hunk.replacement)}
                        >
                          Edit
                        </button>
                      {/if}
                      {#if item.alternativeAction}
                        <button
                          type="button"
                          class="alt-button compact"
                          title={item.alternativeAction.reason ??
                            `Use ${item.alternativeAction.source}: “${item.alternativeAction.replacement}”`}
                          disabled={stale}
                          onclick={() =>
                            item.alternativeAction &&
                            app.applyCorrectionAlternative(
                              item.alternativeAction.id,
                            )}
                        >
                          Use {item.alternativeAction.source}: “{item.alternativeAction.replacement}”
                        </button>
                      {/if}
                      {#if item.dictionaryTerm}
                        <button
                          type="button"
                          class="dict-button compact"
                          title={`Add “${item.dictionaryTerm}” to personal dictionary`}
                          onclick={() =>
                            item.dictionaryTerm &&
                            void app.addToDictionary(item.dictionaryTerm)}
                        >
                          Add to dictionary
                        </button>
                      {/if}
                      <button
                        type="button"
                        class="state-button compact accept {item.state ===
                        'accepted'
                          ? 'active'
                          : ''}"
                        aria-label="Accept edit"
                        aria-pressed={item.state === "accepted"}
                        title="Accept edit"
                        disabled={stale}
                        onclick={() => app.acceptCorrection(item.hunk.id)}
                      >
                        <svg
                          viewBox="0 0 16 16"
                          width="12"
                          height="12"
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
                        class="state-button compact reject {item.state ===
                        'rejected'
                          ? 'active'
                          : ''}"
                        aria-label="Reject edit"
                        aria-pressed={item.state === "rejected"}
                        title="Reject edit"
                        disabled={stale}
                        onclick={() => app.rejectCorrection(item.hunk.id)}
                      >
                        <svg
                          viewBox="0 0 16 16"
                          width="12"
                          height="12"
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
                          class="undo-button compact"
                          disabled={stale}
                          onclick={() => app.undoCorrection(item.hunk.id)}
                        >
                          Undo
                        </button>
                      {/if}
                    </div>
                  </div>
                  {#if editingHunkId === item.hunk.id}
                    <form
                      class="inline-edit sub-inline-edit"
                      onsubmit={(event) => {
                        event.preventDefault();
                        commitEdit();
                      }}
                    >
                      <input
                        type="text"
                        class="inline-edit-input"
                        aria-label="Edit suggested replacement"
                        bind:this={editInputEl}
                        value={editingValue}
                        oninput={(event) =>
                          (editingValue = (event.currentTarget as HTMLInputElement).value)}
                        onkeydown={onEditKeydown}
                      />
                      <button type="submit" class="inline-edit-apply">Apply</button>
                      <button
                        type="button"
                        class="dict-button compact"
                        onclick={cancelEdit}
                      >
                        Cancel
                      </button>
                    </form>
                  {/if}
                {/each}
              </div>
            {/if}
          {/if}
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
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }

  .bulk-button:hover:not(:disabled) {
    border-color: var(--text-faint);
  }

  .bulk-button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .triage-button {
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-output);
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }

  .triage-button:hover {
    border-color: var(--text-faint);
    color: var(--text);
  }

  .triage-button.active {
    border-color: var(--accent);
    background: var(--selection);
    color: var(--text);
  }

  .inline-edit {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px 9px 12px;
  }

  .sub-inline-edit {
    padding: 0 10px 8px 14px;
  }

  .inline-edit-input {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
  }

  .inline-edit-input:focus {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .inline-edit-apply {
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--accent);
    border-radius: 5px;
    background: var(--accent);
    color: var(--on-accent);
    font: inherit;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
  }

  .inline-edit-apply:hover {
    filter: brightness(1.08);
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

  .cards:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
    border-radius: 6px;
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
    flex-direction: column;
    flex-shrink: 0;
    border: 1px solid var(--border);
    border-left: 3px solid transparent;
    border-radius: 6px;
    background: var(--bg-output);
    transition: border-color 120ms ease, background-color 120ms ease;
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

  .card-main {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 10px 10px 12px;
  }

  .card-select {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 7px;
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

  .card-top,
  .sub-top {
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
    font-variant-numeric: tabular-nums;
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

  .pill.alt-pill {
    color: var(--accent);
    border-color: var(--accent);
  }

  .pill.protected-pill {
    color: var(--lint-punctuation);
  }

  .pill.guard-pill {
    color: var(--diff-del);
  }

  .pill.warning-pill {
    color: var(--lint-grammar);
  }

  .sentence-compare {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .sentence-row {
    margin: 0;
    display: grid;
    grid-template-columns: 44px minmax(0, 1fr);
    gap: 8px;
    align-items: baseline;
    font-size: 13.5px;
    line-height: 1.5;
    text-wrap: pretty;
    overflow-wrap: anywhere;
  }

  .row-tag {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-faint);
    user-select: none;
  }

  .sentence-body {
    color: var(--text);
    white-space: pre-wrap;
  }

  .before-row .sentence-body {
    color: var(--text-muted);
  }

  .card.rejected .after-row .sentence-body {
    color: var(--text-muted);
  }

  .protected-note {
    display: block;
    margin-top: 2px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--lint-punctuation);
  }

  .warning {
    display: block;
    margin-top: 2px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--lint-grammar);
  }

  .state-label {
    font-size: 11px;
    color: var(--text-muted);
  }

  .change {
    font-size: 13px;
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
    padding: 0 2px;
  }

  .after {
    color: var(--diff-add);
    background: var(--diff-add-bg);
    text-decoration: none;
    border-radius: 3px;
    padding: 0 2px;
  }

  .after.rejected-after,
  .card.rejected .after,
  .sub-edit.rejected .after {
    color: var(--text-muted);
    background: var(--bg-raised);
    text-decoration: line-through;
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

  .card-actions,
  .sub-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    padding-top: 1px;
  }

  .card-footer {
    border-top: 1px solid var(--border);
    padding: 4px 10px 4px 12px;
  }

  .card-dict-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding: 0 10px 9px 12px;
  }

  .dict-button {
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
    color: var(--text-muted);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .dict-button.compact {
    height: 22px;
    padding: 0 6px;
    font-size: 11px;
  }

  .dict-button:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--text);
  }

  .dict-button:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .alt-button {
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--accent);
    border-radius: 5px;
    background: var(--selection);
    color: var(--text);
    font: inherit;
    font-size: 11.5px;
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
  }

  .alt-button.compact {
    height: 22px;
    padding: 0 6px;
    font-size: 11px;
  }

  .alt-button:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .alt-button:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .expand-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 4px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .expand-toggle:hover {
    color: var(--text);
  }

  .expand-chevron {
    transition: transform 120ms ease;
  }

  .expand-chevron.open {
    transform: rotate(90deg);
  }

  .sub-edits {
    border-top: 1px solid var(--border);
    background: var(--bg);
    border-radius: 0 0 5px 5px;
  }

  .sub-edit {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 10px 8px 14px;
  }

  .sub-edit + .sub-edit {
    border-top: 1px solid var(--border);
  }

  .sub-edit.selected {
    background: var(--selection);
  }

  .sub-edit.accepted .sub-select {
    opacity: 0.55;
  }

  .sub-select {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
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

  .state-button.compact {
    width: 22px;
    height: 22px;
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

  .undo-button.compact {
    height: 22px;
    padding: 0 6px;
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

  @media (prefers-reduced-motion: reduce) {
    .card,
    .expand-chevron {
      transition: none;
    }
  }
</style>
