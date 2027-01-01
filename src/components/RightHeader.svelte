<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    deriveActivity,
    deriveIdleStatus,
  } from "$lib/activity";
  import { formatSummary } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";

  let elapsed = $state(0);
  let startedAt = 0;
  let activeKey = "";

  const activity = $derived(
    deriveActivity(app.output, app.decisionStatus, {
      settings: app.settings,
      isLinting: app.isLinting,
      explaining:
        app.explanation.status === "loading" || app.explainingGroupId !== null,
    }),
  );

  const idle = $derived(deriveIdleStatus(app.settings, app.endpointHealth));
  const isWarning = $derived(app.decisionStatus.state === "failed");

  $effect(() => {
    const key = activity.active
      ? `${app.output.runId}:${activity.stage ?? ""}`
      : "";
    if (!activity.active) {
      startedAt = 0;
      activeKey = "";
      elapsed = 0;
      return;
    }
    if (startedAt === 0 || activeKey !== key) {
      activeKey = key;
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

  const summary = $derived(
    formatSummary(
      app.output.corrections.length,
      app.output.addedWords,
      app.output.removedWords,
    ),
  );
  const hasResult = $derived(
    app.output.status === "done" ||
      (app.output.status === "streaming" && app.output.corrections.length > 0),
  );
  const isSelection = $derived(app.output.selectionRange !== null);

  async function closeWindow(): Promise<void> {
    try {
      await getCurrentWindow().close();
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      app.error = `Couldn't close the window: ${message}`;
    }
  }
</script>

<header class="pane-header right-header" data-tauri-drag-region>
  <div class="header-row" data-tauri-drag-region>
    {#if activity.stage}
      <div
        class="pipeline-status {activity.active ? 'active' : 'settled'} {isWarning
          ? 'warning'
          : ''}"
        title={activity.title ?? activity.label}
        role="status"
        aria-live={activity.spinner ? "polite" : undefined}
      >
        {#if activity.spinner}
          <svg
            class="spinner"
            viewBox="0 0 16 16"
            width="13"
            height="13"
            fill="none"
            aria-hidden="true"
          >
            <circle
              cx="8"
              cy="8"
              r="6"
              stroke="currentColor"
              stroke-opacity="0.22"
              stroke-width="1.75"
            />
            <path
              d="M8 2a6 6 0 0 1 6 6"
              stroke="currentColor"
              stroke-width="1.75"
              stroke-linecap="round"
            />
          </svg>
        {:else}
          <span
            class="status-dot {isWarning ? 'error' : 'ok'}"
            aria-hidden="true"
          ></span>
        {/if}
        <span class="stage-name">{activity.stage}</span>
        {#if activity.detail}
          <span class="stage-sep" aria-hidden="true">·</span>
          <span class="stage-detail">{activity.detail}</span>
        {/if}
        {#if activity.spinner && elapsed >= 1}
          <span class="stage-elapsed">{elapsed} s</span>
        {/if}
      </div>
    {:else if idle}
      <button
        type="button"
        class="pipeline-status idle {idle.label ? '' : 'dot-only'} {idle.warning
          ? 'warning'
          : ''}"
        aria-label={idle.ariaLabel}
        title={idle.title}
        onclick={() =>
          idle.action === "settings"
            ? app.openSettings()
            : void app.checkEndpointHealth()}
      >
        <span class="status-dot {idle.dot}" aria-hidden="true"></span>
        {#if idle.label}
          <span class="stage-detail">{idle.label}</span>
        {/if}
      </button>
    {/if}

    <div class="header-actions" data-tauri-drag-region>
      <button
        type="button"
        class="icon-button"
        onclick={() => app.openSettings()}
        disabled={!app.settings}
        aria-label="Settings"
        title="Settings (Ctrl+,)"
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
          <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
          <circle cx="12" cy="12" r="3" />
        </svg>
      </button>
      <span class="header-divider" aria-hidden="true"></span>
      <button
        type="button"
        class="icon-button close-button"
        onclick={() => void closeWindow()}
        aria-label="Close window"
        title="Close window"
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
          <path d="M6 6l12 12" />
          <path d="M18 6L6 18" />
        </svg>
      </button>
    </div>
  </div>

  {#if hasResult}
    <div class="result-row" data-tauri-drag-region>
      <span class="summary">
        {#if isSelection}<span class="selection-tag">Selection</span>{/if}
        {summary}
      </span>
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
    </div>
  {/if}
</header>

<style>
  .right-header {
    position: relative;
    z-index: 20;
    flex-shrink: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 12px;
    background: var(--bg-output);
  }

  .header-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .pipeline-status {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    max-width: calc(100% - 88px);
    height: 28px;
    padding: 0 9px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg-raised);
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    line-height: 1.4;
    white-space: nowrap;
  }

  .pipeline-status.active {
    border-color: var(--accent);
    background: var(--selection);
    color: var(--text);
  }

  .pipeline-status.idle {
    background: transparent;
    border-color: transparent;
    color: var(--text-faint);
    padding: 0 7px;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      border-color 120ms ease,
      color 120ms ease;
  }

  .pipeline-status.idle.dot-only {
    width: 28px;
    padding: 0;
    justify-content: center;
  }

  .pipeline-status.idle:hover {
    background: var(--bg-raised);
    border-color: var(--border);
    color: var(--text-muted);
  }

  .pipeline-status.idle:hover .status-dot.unlit,
  .pipeline-status.idle:focus-visible .status-dot.unlit {
    background: var(--text-muted);
  }

  .pipeline-status.warning {
    border-color: var(--danger);
    color: var(--danger);
  }

  .pipeline-status.idle.warning {
    border-color: transparent;
    color: var(--danger);
  }

  .pipeline-status.idle.warning:hover {
    border-color: var(--border);
    color: var(--danger);
  }

  .spinner {
    flex-shrink: 0;
    color: var(--accent);
    animation: turn 0.9s linear infinite;
  }

  .status-dot {
    width: 7px;
    height: 7px;
    border-radius: 1px;
    flex-shrink: 0;
    background: var(--text-faint);
    box-shadow:
      0 1px 2px rgba(0, 0, 0, 0.35),
      0 0 0 2px color-mix(in srgb, var(--text-faint) 22%, transparent);
  }

  .status-dot.unlit {
    background: color-mix(in srgb, var(--text-faint) 40%, var(--bg-output));
    box-shadow: none;
    transition: background-color 120ms ease;
  }

  .status-dot.ok {
    background: var(--diff-add);
    box-shadow:
      0 1px 2px rgba(0, 0, 0, 0.35),
      0 0 5px color-mix(in srgb, var(--diff-add) 55%, transparent),
      0 0 0 2px var(--diff-add-bg);
  }

  .status-dot.checking {
    background: var(--lint-grammar);
    box-shadow:
      0 1px 2px rgba(0, 0, 0, 0.35),
      0 0 5px color-mix(in srgb, var(--lint-grammar) 55%, transparent),
      0 0 0 2px color-mix(in srgb, var(--lint-grammar) 22%, transparent);
  }

  .status-dot.error {
    background: var(--danger);
    box-shadow:
      0 1px 2px rgba(0, 0, 0, 0.35),
      0 0 5px color-mix(in srgb, var(--danger) 55%, transparent),
      0 0 0 2px var(--diff-del-bg);
  }

  .stage-name {
    font-weight: 600;
    color: var(--text);
    flex-shrink: 0;
  }

  .pipeline-status.warning .stage-name {
    color: var(--danger);
  }

  .stage-sep {
    color: var(--text-faint);
    flex-shrink: 0;
  }

  .stage-detail {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    line-height: 1.4;
    padding-block: 1px;
    font-variant-numeric: tabular-nums;
  }

  .stage-elapsed {
    flex-shrink: 0;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation: none;
    }

    .pipeline-status.idle,
    .status-dot.unlit {
      transition: none;
    }
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-left: auto;
    flex-shrink: 0;
  }

  .header-divider {
    width: 1px;
    height: 18px;
    margin: 0 4px;
    background: var(--border);
  }

  .icon-button {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .icon-button:hover:not(:disabled) {
    color: var(--text);
    background: var(--bg-raised);
    border-color: var(--border);
  }

  .close-button:hover:not(:disabled) {
    color: var(--danger);
    border-color: var(--danger);
  }

  .icon-button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .result-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px 12px;
    min-width: 0;
  }

  .summary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 13px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }

  .selection-tag {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--bg-raised);
    color: var(--accent);
    font-size: 11px;
    font-weight: 600;
    flex-shrink: 0;
  }

  .view-toggle {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: var(--bg-raised);
    border: 1px solid var(--border);
    flex-shrink: 0;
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

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
