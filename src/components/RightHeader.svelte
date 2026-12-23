<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { formatSummary } from "$lib/corrections";
  import { app } from "$lib/stores/app.svelte";
  import type { Mode } from "$lib/types";

  const modes: { value: Mode; label: string; shortcut: string }[] = [
    { value: "basic", label: "Basic", shortcut: "Alt+1" },
    { value: "standard", label: "Standard", shortcut: "Alt+2" },
    { value: "best", label: "Best", shortcut: "Alt+3" },
  ];

  const summary = $derived(
    formatSummary(
      app.output.corrections.length,
      app.output.addedWords,
      app.output.removedWords,
    ),
  );
  const hasResult = $derived(app.output.status === "done");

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
    <div
      class="mode-selector"
      role="group"
      aria-label="Mode"
      data-tauri-drag-region
    >
      {#each modes as mode (mode.value)}
        <button
          type="button"
          class={app.settings?.activeMode === mode.value ? "mode active" : "mode"}
          aria-pressed={app.settings?.activeMode === mode.value}
          title={`${mode.label} (${mode.shortcut})`}
          onclick={() => app.setMode(mode.value)}
        >
          {mode.label}
        </button>
      {/each}
    </div>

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
    flex-wrap: wrap;
    gap: 6px 8px;
    min-width: 0;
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

  .mode-selector {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: var(--bg-raised);
    border: 1px solid var(--border);
    flex-shrink: 0;
  }

  .mode {
    height: 26px;
    padding: 0 12px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    white-space: nowrap;
    cursor: pointer;
  }

  .mode:hover {
    color: var(--text);
  }

  .mode.active {
    background: var(--selection);
    color: var(--text);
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
    min-width: 0;
    font-size: 13px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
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
