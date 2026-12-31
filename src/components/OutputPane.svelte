<script lang="ts">
  import { tick } from "svelte";
  import { deriveActivity } from "$lib/activity";
  import { splitHighlights, stepHighlightIndex } from "$lib/analysis";
  import { CATEGORY_LABELS, splitForDiff } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type { Correction, CorrectionState } from "$lib/types";
  import ActivityIndicator from "./ActivityIndicator.svelte";

  type RenderSegment =
    | { kind: "equal"; text: string }
    | {
        kind: "correction";
        correction: Correction;
        state: CorrectionState;
        selected: boolean;
      };

  let doneScroll: HTMLDivElement | undefined = $state();
  let exportMenuOpen = $state(false);
  let exportWrapEl: HTMLDivElement | undefined = $state();
  let elapsed = $state(0);
  let startedAt = 0;
  let activeRunId: number | null = null;
  let highlightIndex = $state(0);
  let highlightCount = $state(0);
  let lastHighlightKey = "";
  let scrollHighlightNonce = $state(0);

  const activity = $derived(deriveActivity(app.output, app.decisionStatus));

  $effect(() => {
    const runId = app.output.runId;
    if (!activity.active) {
      startedAt = 0;
      activeRunId = null;
      elapsed = 0;
      return;
    }
    if (startedAt === 0 || activeRunId !== runId) {
      activeRunId = runId;
      startedAt = Date.now();
      elapsed = 0;
    }
    const tick = () => {
      elapsed = Math.floor((Date.now() - startedAt) / 1000);
    };
    tick();
    const interval = setInterval(tick, 1000);
    return () => clearInterval(interval);
  });

  const segments = $derived.by<RenderSegment[]>(() =>
    splitForDiff(app.output.sourceText, app.output.corrections).map((segment) =>
      segment.kind === "equal"
        ? segment
        : {
            kind: "correction",
            correction: segment.correction,
            state: app.correctionState(segment.correction.id),
            selected: app.output.selectedCorrectionId === segment.correction.id,
          },
    ),
  );
  const stale = $derived(app.correctionsStale);
  const showDiffView = $derived(
    app.output.status === "done" ||
      (app.output.status === "streaming" && app.output.corrections.length > 0),
  );
  const isDone = $derived(app.output.status === "done");
  const isSelection = $derived(app.output.selectionRange !== null);
  const canApplyToInput = $derived(
    isDone && !stale && (isSelection || app.displayedText !== app.inputText),
  );
  const highlightQueries = $derived(
    app.selectedRepetition?.variants ?? [],
  );
  const highlightLabel = $derived.by(() => {
    const sel = app.selectedRepetition;
    if (!sel) {
      return "";
    }
    if (sel.kind === "consistency") {
      return sel.variants.length > 0
        ? `Consistency: ${sel.variants.slice(0, 2).join(" / ")}`
        : "Consistency";
    }
    return `“${sel.text}”`;
  });

  $effect(() => {
    const sel = app.selectedRepetition;
    const key = sel ? `${sel.kind}:${sel.text}:${sel.variants.join("|")}` : "";
    if (key !== lastHighlightKey) {
      lastHighlightKey = key;
      highlightIndex = 0;
      if (key) {
        scrollHighlightNonce += 1;
      }
    }
  });

  $effect(() => {
    const queries = highlightQueries;
    const container = doneScroll;
    void app.outputView;
    void app.displayedText;
    const targetIndex = highlightIndex;
    const scrollToken = scrollHighlightNonce;
    if (!container || queries.length === 0) {
      highlightCount = 0;
      return;
    }
    let cancelled = false;
    void tick().then(() => {
      if (cancelled) {
        return;
      }
      const marks = Array.from(container.querySelectorAll<HTMLElement>("mark"));
      highlightCount = marks.length;
      if (marks.length === 0) {
        return;
      }
      const activeIdx = Math.max(0, Math.min(targetIndex, marks.length - 1));
      for (let i = 0; i < marks.length; i += 1) {
        marks[i].classList.toggle("active-mark", i === activeIdx);
      }
      if (scrollToken > 0) {
        marks[activeIdx]?.scrollIntoView({ block: "center" });
      }
    });
    return () => {
      cancelled = true;
    };
  });

  function stepHighlight(delta: number): void {
    if (highlightCount <= 0) {
      return;
    }
    highlightIndex = stepHighlightIndex(highlightIndex, delta, highlightCount);
    scrollHighlightNonce += 1;
  }

  $effect(() => {
    const id = app.output.selectedCorrectionId;
    if (!id || !doneScroll) {
      return;
    }
    const hunk = doneScroll.querySelector<HTMLElement>(`[data-hunk-id="${id}"]`);
    hunk?.scrollIntoView({ block: "nearest" });
  });

  $effect(() => {
    // A new run or a cleared output should not keep the format menu open.
    void app.output.runId;
    void app.output.status;
    exportMenuOpen = false;
  });

  function selectHunk(id: string): void {
    app.selectCorrection(id);
  }

  function onHunkKeydown(event: KeyboardEvent, id: string): void {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      selectHunk(id);
    }
  }

  function hunkLabel(correction: Correction, state: CorrectionState): string {
    const change = `${correction.orig || "nothing"} to ${correction.replacement || "nothing"}`;
    const flags: string[] = [];
    if (correction.protected) {
      flags.push(
        correction.protectedReason
          ? `Protected: ${correction.protectedReason}`
          : "Protected",
      );
    }
    if (correction.guardRejected) {
      flags.push(correction.warnings[0] ?? "Rejected by guard");
    } else if (correction.optional) {
      flags.push("Optional");
    }
    if (correction.alternative) {
      flags.push(
        `${correction.alternative.source} alternative: ${correction.alternative.replacement}`,
      );
    }
    const suffix = flags.length > 0 ? ` (${flags.join("; ")})` : "";
    return `${CATEGORY_LABELS[correction.category]}, ${state}${suffix}: ${change}`;
  }

  function stop(event: MouseEvent): void {
    event.stopPropagation();
  }

  function toggleExportMenu(): void {
    exportMenuOpen = !exportMenuOpen;
  }

  function copyFromToolbar(): void {
    exportMenuOpen = false;
    void app.copyOutput();
  }

  function chooseExport(extension: "txt" | "md"): void {
    exportMenuOpen = false;
    void app.exportOutput(extension);
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!exportMenuOpen || !exportWrapEl) {
      return;
    }
    const target = event.target as Node | null;
    if (target && !exportWrapEl.contains(target)) {
      exportMenuOpen = false;
    }
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (exportMenuOpen && event.key === "Escape") {
      event.preventDefault();
      exportMenuOpen = false;
    }
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

{#snippet highlighted(text: string)}
  {#each splitHighlights(text, highlightQueries) as part, i (i)}{#if part.match}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}
{/snippet}

{#snippet hunkActions(correction: Correction, state: CorrectionState)}
  <span class="hunk-popover" role="group" aria-label="Correction actions">
    <button
      type="button"
      class="pop-action accept"
      title="Accept"
      aria-label="Accept"
      disabled={stale}
      onclick={(event) => {
        stop(event);
        app.acceptCorrection(correction.id);
      }}
    >
      <svg
        viewBox="0 0 16 16"
        width="14"
        height="14"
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
      class="pop-action reject"
      title="Reject"
      aria-label="Reject"
      disabled={stale}
      onclick={(event) => {
        stop(event);
        app.rejectCorrection(correction.id);
      }}
    >
      <svg
        viewBox="0 0 16 16"
        width="14"
        height="14"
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
    {#if state !== "pending"}
      <button
        type="button"
        class="pop-action undo"
        title="Undo"
        disabled={stale}
        onclick={(event) => {
          stop(event);
          app.undoCorrection(correction.id);
        }}
      >
        Undo
      </button>
    {/if}
  </span>
{/snippet}

{#if showDiffView}
  <div class="done-view">
    {#if stale}
      <p class="stale-banner" role="status">Text changed: re-run</p>
    {/if}
    {#if activity.label}
      <div class="activity-bar">
        <ActivityIndicator
          label={activity.label}
          spinner={activity.spinner}
          {elapsed}
          title={activity.title}
          tone={app.decisionStatus.state === "failed" ? "warning" : "normal"}
        />
      </div>
    {/if}

    {#if highlightQueries.length > 0}
      <div class="highlight-bar" role="region" aria-label="Highlighted matches">
        <span class="highlight-term">{highlightLabel}</span>
        <span class="highlight-count" aria-live="polite">
          {highlightCount > 0
            ? `${Math.min(highlightIndex + 1, highlightCount)} / ${highlightCount}`
            : "0 matches"}
        </span>
        <div class="highlight-controls">
          <button
            type="button"
            class="highlight-btn"
            aria-label="Previous match"
            title="Previous match"
            disabled={highlightCount <= 1}
            onclick={() => stepHighlight(-1)}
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
              <path d="M4 10l4-4 4 4" />
            </svg>
          </button>
          <button
            type="button"
            class="highlight-btn"
            aria-label="Next match"
            title="Next match"
            disabled={highlightCount <= 1}
            onclick={() => stepHighlight(1)}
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
              <path d="M4 6l4 4 4-4" />
            </svg>
          </button>
          <button
            type="button"
            class="highlight-btn"
            aria-label="Clear highlight"
            title="Clear highlight"
            onclick={() => app.clearRepetitionSelection()}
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
        </div>
      </div>
    {/if}

    <div class="done-scroll" bind:this={doneScroll}>
      {#if app.outputView === "diff"}
        <div class="text diff-text {stale ? 'stale' : ''}">
          {#each segments as segment, i (segment.kind === "equal" ? `equal-${i}` : segment.correction.id)}
            {#if segment.kind === "equal"}
              {@render highlighted(segment.text)}
            {:else if segment.state === "rejected"}
              <span
                class="hunk rejected {segment.selected ? 'selected' : ''}"
                role="button"
                tabindex="0"
                data-hunk-id={segment.correction.id}
                aria-pressed={segment.selected}
                aria-label={hunkLabel(segment.correction, segment.state)}
                title={hunkLabel(segment.correction, segment.state)}
                onclick={() => selectHunk(segment.correction.id)}
                onkeydown={(event) => onHunkKeydown(event, segment.correction.id)}
              >{@render highlighted(segment.correction.orig)}{#if segment.selected}{@render hunkActions(segment.correction, segment.state)}{/if}</span>
            {:else}
              <span
                class="hunk applied {segment.selected ? 'selected' : ''}"
                role="button"
                tabindex="0"
                data-hunk-id={segment.correction.id}
                aria-pressed={segment.selected}
                aria-label={hunkLabel(segment.correction, segment.state)}
                title={hunkLabel(segment.correction, segment.state)}
                onclick={() => selectHunk(segment.correction.id)}
                onkeydown={(event) => onHunkKeydown(event, segment.correction.id)}
              >{#if segment.correction.orig.length > 0}<del class="removed">{@render highlighted(segment.correction.orig)}</del>{/if}{#if segment.correction.replacement.length > 0}<ins class="added">{@render highlighted(segment.correction.replacement)}</ins>{/if}{#if segment.selected}{@render hunkActions(segment.correction, segment.state)}{/if}</span>
            {/if}
          {/each}
        </div>
      {:else}
        <div class="text clean-text {stale ? 'stale' : ''}">{@render highlighted(app.displayedText)}</div>
      {/if}

      {#if app.output.warning}
        <p class="warning" role="status">{app.output.warning}</p>
      {/if}
    </div>

    {#if isDone}
      <div class="output-toolbar">
        {#if app.outputNotice}
          <span class="output-notice" role="status">{app.outputNotice}</span>
        {/if}
        <button
          type="button"
          class="toolbar-button apply-selection"
          disabled={!canApplyToInput}
          onclick={() => app.applyOutputToInput()}
          title={isSelection
            ? "Replace the selected passage in the input editor"
            : "Replace the input text with the reviewed output (undoable with Ctrl+Z)"}
        >
          Apply to input
        </button>
        <button
          type="button"
          class="toolbar-button"
          onclick={() => copyFromToolbar()}
          title="Copy corrected text (Ctrl+Shift+C)"
        >
          Copy
        </button>
        <div class="export-wrap" bind:this={exportWrapEl}>
          <button
            type="button"
            class="toolbar-button"
            aria-haspopup="menu"
            aria-expanded={exportMenuOpen}
            aria-label="Export corrected text"
            title="Export corrected text"
            onclick={() => toggleExportMenu()}
          >
            Export
          </button>
          {#if exportMenuOpen}
            <div class="export-menu" role="menu" aria-label="Export format">
              <button
                type="button"
                role="menuitem"
                class="export-option"
                onclick={() => chooseExport("txt")}
              >
                Text (.txt)
              </button>
              <button
                type="button"
                role="menuitem"
                class="export-option"
                onclick={() => chooseExport("md")}
              >
                Markdown (.md)
              </button>
            </div>
          {/if}
        </div>
      </div>
    {/if}
  </div>
{:else if app.output.status === "idle"}
  <div class="empty-state">
    <svg
      class="icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <circle cx="10.5" cy="10.5" r="6.5" />
      <path d="M7.5 10.5l2 2 4-4" />
      <path d="M15.3 15.3L21 21" />
    </svg>
    <p class="empty-note">Paste text on the left and press Proofread.</p>
  </div>
{:else}
  <div class="output">
    {#if activity.label}
      <div class="activity-bar streaming-bar">
        <ActivityIndicator
          label={activity.label}
          spinner={activity.spinner}
          {elapsed}
        />
      </div>
    {/if}

    {#if app.output.status === "error"}
      <div class="error" role="alert">
        <p class="error-title">The proofread request failed.</p>
        {#if app.output.error}
          <details class="error-details">
            <summary>Details</summary>
            <p>{app.output.error}</p>
          </details>
        {/if}
        <button type="button" class="link-button" onclick={() => app.openSettings()}>
          Open settings
        </button>
      </div>
    {:else}
      {#if app.output.text.length > 0}
        <div
          class={app.output.status === "streaming" ? "text streaming" : "text"}
          aria-live={app.output.status === "streaming" ? "polite" : undefined}
        >
          {app.output.text}{#if app.output.status === "streaming"}<span
              class="cursor"
              aria-hidden="true"
            ></span>{/if}
        </div>
      {:else if app.output.status === "streaming"}
        <div class="text streaming" aria-label="Waiting for the model" role="status">
          <span class="cursor" aria-hidden="true"></span>
        </div>
      {/if}

      {#if app.output.status === "cancelled"}
        <p class="status-line">Stopped.</p>
      {/if}

      {#if app.output.warning}
        <p class="warning" role="status">{app.output.warning}</p>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .empty-state {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 16px;
    padding: 32px;
    text-align: center;
    color: var(--text-faint);
  }

  .icon {
    width: 44px;
    height: 44px;
  }

  .empty-note {
    margin: 0;
    max-width: 320px;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .output {
    height: 100%;
    overflow-y: auto;
    padding: 28px 32px;
  }

  .streaming-bar {
    margin: -28px -32px 22px;
    padding: 9px 32px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-raised);
  }

  .done-view {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .output-toolbar {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
    padding: 10px 20px 12px 32px;
    border-top: 1px solid var(--border);
    background: var(--bg-output);
  }

  .output-notice {
    padding: 0 4px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .toolbar-button {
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

  .toolbar-button.apply-selection {
    border-color: var(--accent);
    color: var(--accent);
  }

  .toolbar-button.apply-selection:hover:not(:disabled) {
    background: var(--selection);
  }

  .toolbar-button.apply-selection:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .toolbar-button:hover {
    border-color: var(--text-faint);
  }

  .export-wrap {
    position: relative;
  }

  .export-menu {
    position: absolute;
    right: 0;
    bottom: calc(100% + 6px);
    z-index: 6;
    display: flex;
    flex-direction: column;
    min-width: 150px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg-raised);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.3);
  }

  .export-option {
    height: 28px;
    padding: 0 8px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }

  .export-option:hover {
    background: var(--selection);
  }

  .stale-banner {
    margin: 0;
    padding: 7px 32px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-raised);
    color: var(--text-muted);
    font-size: 12px;
    flex-shrink: 0;
  }

  .activity-bar {
    padding: 8px 32px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-raised);
    flex-shrink: 0;
  }

  .highlight-bar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 20px 6px 32px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-raised);
    font-size: 12px;
    flex-shrink: 0;
  }

  .highlight-term {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
    font-weight: 500;
  }

  .highlight-count {
    margin-left: auto;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .highlight-controls {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .highlight-btn {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .highlight-btn:hover:not(:disabled) {
    border-color: var(--border);
    background: var(--bg);
    color: var(--text);
  }

  .highlight-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .highlight-btn:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .done-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 24px 32px;
  }

  .text {
    font-size: 19px;
    line-height: 1.6;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--text);
  }

  .text.stale {
    opacity: 0.5;
  }

  .diff-text {
    padding-bottom: 8px;
  }

  .hunk {
    position: relative;
    padding: 0;
    margin: 0;
    border-radius: 3px;
    cursor: pointer;
    outline: none;
  }

  .hunk:hover {
    background: var(--bg-raised);
  }

  .hunk.selected {
    background: var(--selection);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .hunk:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .removed {
    padding: 0;
    margin: 0;
    color: var(--diff-del);
    background: var(--diff-del-bg);
    text-decoration: line-through;
    text-decoration-thickness: 1.5px;
  }

  .added {
    padding: 0;
    margin: 0;
    color: var(--diff-add);
    background: var(--diff-add-bg);
    text-decoration: none;
  }

  .removed + .added {
    margin-left: 0.2em;
  }

  mark {
    padding: 0;
    border-radius: 3px;
    background: var(--selection);
    color: inherit;
    box-shadow: inset 0 -1.5px 0 var(--accent);
  }

  mark:global(.active-mark) {
    outline: 1.5px solid var(--accent);
    outline-offset: 1px;
  }

  .hunk.rejected {
    color: var(--text-muted);
    border-bottom: 1px dotted var(--text-faint);
  }

  .hunk-popover {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 10;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
    white-space: nowrap;
    line-height: 1;
  }

  .pop-action {
    display: grid;
    place-items: center;
    min-width: 24px;
    height: 24px;
    padding: 0 5px;
    border: none;
    border-radius: 5px;
    background: transparent;
    font: inherit;
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
  }

  .pop-action.accept {
    color: var(--diff-add);
  }

  .pop-action.reject {
    color: var(--diff-del);
  }

  .pop-action.undo {
    color: var(--text-muted);
    font-size: 12px;
  }

  .pop-action:hover:not(:disabled) {
    background: var(--selection);
  }

  .pop-action:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .cursor {
    display: inline-block;
    width: 2px;
    height: 1.1em;
    margin-left: 1px;
    vertical-align: text-bottom;
    background: var(--accent);
    animation: blink 1s steps(2, start) infinite;
  }

  @keyframes blink {
    to {
      visibility: hidden;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cursor {
      animation: none;
    }
  }

  .status-line {
    margin: 0 0 12px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .warning {
    margin: 18px 0 0;
    padding: 8px 10px;
    border-left: 2px solid var(--danger);
    background: var(--bg-raised);
    color: var(--text-muted);
    font-size: 13px;
    line-height: 1.5;
  }

  .error {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    background: var(--bg-raised);
    color: var(--danger);
    font-size: 14px;
    line-height: 1.5;
    white-space: pre-wrap;
  }

  .error p {
    margin: 0;
  }

  .error-title {
    font-weight: 600;
  }

  .error-details {
    font-family: inherit;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .error-details summary {
    cursor: pointer;
    color: var(--text-muted);
  }

  .error-details p {
    margin: 4px 0 0;
    white-space: pre-wrap;
  }

  .link-button {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .link-button:hover {
    text-decoration: underline;
  }

  .link-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: 3px;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
