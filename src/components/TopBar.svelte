<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import type { Mode } from "$lib/types";

  const modes: { value: Mode; label: string }[] = [
    { value: "basic", label: "Basic" },
    { value: "standard", label: "Standard" },
    { value: "best", label: "Best" },
  ];
</script>

<header class="top-bar">
  <div class="actions">
    <button
      type="button"
      class="primary"
      onclick={() => app.runProofread()}
      disabled={app.inputText.trim().length === 0 || !app.settings || !app.preset}
      title="Proofread (Ctrl+Enter)"
    >
      Proofread
    </button>
    {#if app.isStreaming}
      <button type="button" class="stop" onclick={() => app.stop()}>
        Stop
      </button>
    {/if}
  </div>

  <div class="controls">
    <div class="mode-selector" role="group" aria-label="Mode">
      {#each modes as mode (mode.value)}
        <button
          type="button"
          class={app.settings?.activeMode === mode.value ? "mode active" : "mode"}
          aria-pressed={app.settings?.activeMode === mode.value}
          onclick={() => app.setMode(mode.value)}
        >
          {mode.label}
        </button>
      {/each}
    </div>

    <button
      type="button"
      class="icon-button"
      onclick={() => app.openSettings()}
      disabled={!app.settings}
      aria-label="Provider settings"
      title="Provider settings"
    >
      <svg
        viewBox="0 0 24 24"
        width="18"
        height="18"
        fill="none"
        stroke="currentColor"
        stroke-width="1.7"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
        <circle cx="12" cy="12" r="3" />
      </svg>
    </button>
  </div>
</header>

<style>
  .top-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    height: 48px;
    padding: 0 16px;
    background: var(--bg);
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
  }

  .actions,
  .controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .primary {
    height: 30px;
    padding: 0 14px;
    border-radius: 6px;
    border: 1px solid var(--accent);
    background: var(--accent);
    color: #0b1220;
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
  }

  .primary:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .primary:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .stop {
    height: 30px;
    padding: 0 12px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg-raised);
    color: var(--danger);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .stop:hover {
    border-color: var(--danger);
  }

  .mode-selector {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: var(--bg-raised);
    border: 1px solid var(--border);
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

  .icon-button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
