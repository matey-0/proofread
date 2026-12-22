<script lang="ts">
  import { CATEGORY_LABELS, formatSummary, splitForDiff } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type { Correction, CorrectionState } from "$lib/types";

  type RenderSegment =
    | { kind: "equal"; text: string }
    | {
        kind: "correction";
        correction: Correction;
        state: CorrectionState;
        selected: boolean;
      };

  let doneScroll: HTMLDivElement | undefined = $state();

  const summary = $derived(
    formatSummary(
      app.output.corrections.length,
      app.output.addedWords,
      app.output.removedWords,
    ),
  );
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

  $effect(() => {
    const id = app.output.selectedCorrectionId;
    if (!id || !doneScroll) {
      return;
    }
    const hunk = doneScroll.querySelector<HTMLElement>(`[data-hunk-id="${id}"]`);
    hunk?.scrollIntoView({ block: "nearest" });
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
    const change = `${correction.orig || "∅"} → ${correction.replacement || "∅"}`;
    return `${CATEGORY_LABELS[correction.category]}, ${state}: ${change}`;
  }

  function stop(event: MouseEvent): void {
    event.stopPropagation();
  }
</script>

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
      ✓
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
      ✕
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

{#if app.output.status === "done"}
  <div class="done-view">
    <header class="output-header">
      <span class="summary">{summary}</span>
      <div class="view-toggle" role="group" aria-label="Output view">
        <button
          type="button"
          class="view {app.outputView === 'diff' ? 'active' : ''}"
          aria-pressed={app.outputView === "diff"}
          onclick={() => app.setOutputView("diff")}
        >
          Diff
        </button>
        <button
          type="button"
          class="view {app.outputView === 'clean' ? 'active' : ''}"
          aria-pressed={app.outputView === "clean"}
          onclick={() => app.setOutputView("clean")}
        >
          Clean
        </button>
      </div>
    </header>

    {#if stale}
      <p class="stale-banner" role="status">Text changed: re-run</p>
    {/if}

    <div class="done-scroll" bind:this={doneScroll}>
      {#if app.outputView === "diff"}
        <div class="text diff-text {stale ? 'stale' : ''}">
          {#each segments as segment, i (segment.kind === "equal" ? `equal-${i}` : segment.correction.id)}
            {#if segment.kind === "equal"}
              {segment.text}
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
              >
                {segment.correction.orig}
                {#if segment.selected}
                  {@render hunkActions(segment.correction, segment.state)}
                {/if}
              </span>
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
              >
                {#if segment.correction.orig.length > 0}
                  <del class="removed">{segment.correction.orig}</del>
                {/if}
                {#if segment.correction.replacement.length > 0}
                  <ins class="added">{segment.correction.replacement}</ins>
                {/if}
                {#if segment.selected}
                  {@render hunkActions(segment.correction, segment.state)}
                {/if}
              </span>
            {/if}
          {/each}
        </div>
      {:else}
        <div class="text clean-text {stale ? 'stale' : ''}">{app.displayedText}</div>
      {/if}

      {#if app.output.warning}
        <p class="warning" role="status">{app.output.warning}</p>
      {/if}
    </div>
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
    {#if app.settings?.activeMode === "basic" && app.inputText.trim().length > 0}
      <p class="empty-note">
        Basic mode checks grammar and spelling only. Choose Standard or Best to rewrite.
      </p>
    {/if}
  </div>
{:else}
  <div class="output">
    {#if app.output.status === "streaming" && app.output.retryNote}
      <p class="status-line">Retrying: {app.output.retryNote}</p>
    {/if}

    {#if app.output.status === "error"}
      <div class="error" role="alert">
        <p>{app.output.error ?? "The model request failed."}</p>
        <button type="button" class="link-button" onclick={() => app.openSettings()}>
          Open settings
        </button>
      </div>
    {:else}
      {#if app.output.text.length > 0}
        <div class={app.output.status === "streaming" ? "text streaming" : "text"}>
          {app.output.text}{#if app.output.status === "streaming"}<span
              class="cursor"
              aria-hidden="true"
            ></span>{/if}
        </div>
      {:else if app.output.status === "streaming"}
        <div class="text streaming" aria-label="Waiting for the model">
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

  .done-view {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .output-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 20px 10px 32px;
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
    background: var(--bg-output);
  }

  .summary {
    font-size: 13px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .view-toggle {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: var(--bg-raised);
    border: 1px solid var(--border);
  }

  .view {
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .view:hover {
    color: var(--text);
  }

  .view.active {
    background: var(--selection);
    color: var(--text);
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

  .done-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 24px 32px 48px;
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
    box-shadow: 0 0 0 2px var(--accent);
  }

  .removed {
    color: var(--diff-del);
    background: var(--diff-del-bg);
    text-decoration: line-through;
    text-decoration-thickness: 1.5px;
  }

  .added {
    color: var(--diff-add);
    background: var(--diff-add-bg);
    text-decoration: none;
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
    min-width: 24px;
    height: 24px;
    padding: 0 5px;
    border: none;
    border-radius: 4px;
    background: transparent;
    font: inherit;
    font-size: 13px;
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
    border-radius: 2px;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
