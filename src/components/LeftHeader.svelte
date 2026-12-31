<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import OptionsPopover from "./OptionsPopover.svelte";

  let optionsAnchor = $state<HTMLDivElement | undefined>();
  let clearArmed = $state(false);
  let clearTimer: ReturnType<typeof setTimeout> | undefined;

  const proofreadDisabled = $derived(
    app.inputText.trim().length === 0 || !app.settings,
  );
  const depth = $derived(app.settings?.depth ?? "fast");
  const depthDisabled = $derived(
    !app.settings || app.isStreaming || app.isDecisionChecking,
  );

  function onWindowPointerDown(event: PointerEvent): void {
    if (!app.optionsPopoverOpen || !optionsAnchor) {
      return;
    }
    const target = event.target as Node | null;
    if (target && !optionsAnchor.contains(target)) {
      app.closeOptionsPopover();
    }
  }

  function disarmClear(): void {
    if (clearTimer !== undefined) {
      clearTimeout(clearTimer);
      clearTimer = undefined;
    }
    clearArmed = false;
  }

  function handleClear(): void {
    if (clearArmed) {
      disarmClear();
      app.clearAll();
      return;
    }
    clearArmed = true;
    clearTimer = setTimeout(() => {
      clearTimer = undefined;
      clearArmed = false;
    }, 3000);
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape" && clearArmed) {
      disarmClear();
    }
  }

  $effect(() => {
    if (app.inputText.length === 0 && clearArmed) {
      disarmClear();
    }
  });
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<header class="pane-header left-header" data-tauri-drag-region>
  <div class="header-row" data-tauri-drag-region>
    <span
      class="primary-wrap"
      title={proofreadDisabled
        ? "Type or paste text first"
        : app.hasSelection
          ? "Proofread selection (Ctrl+Enter)"
          : "Proofread (Ctrl+Enter)"}
    >
      <button
        type="button"
        class="primary"
        onclick={() => app.runProofread()}
        disabled={proofreadDisabled}
      >
        {app.hasSelection ? "Proofread selection" : "Proofread"}
      </button>
    </span>
    {#if app.isStreaming}
      <button type="button" class="stop" onclick={() => app.stop()}>
        Stop
      </button>
    {:else if app.isDecisionChecking}
      <button
        type="button"
        class="stop"
        onclick={() => app.stop()}
        title="Stop the decision check"
      >
        Stop
      </button>
    {/if}

    <div
      class="depth-toggle"
      role="group"
      aria-label="Proofread depth"
    >
      <button
        type="button"
        class="depth-option {depth === 'fast' ? 'active' : ''}"
        aria-pressed={depth === "fast"}
        disabled={depthDisabled}
        title="Single pass with deterministic safety guards"
        onclick={() => app.setDepth("fast")}
      >
        Fast
      </button>
      <button
        type="button"
        class="depth-option {depth === 'thorough' ? 'active' : ''}"
        aria-pressed={depth === "thorough"}
        disabled={depthDisabled}
        title="Adds post-pass verification, optional decision checks, and a second-look pass on flagged edits"
        onclick={() => app.setDepth("thorough")}
      >
        Thorough
      </button>
    </div>

    {#if app.inputText.length > 0}
      {#if clearArmed}
        <button
          type="button"
          class="clear-confirm"
          onclick={handleClear}
          title="Click again to clear all text"
        >
          Clear all?
        </button>
      {:else}
        <button
          type="button"
          class="icon-button"
          onclick={handleClear}
          aria-label="Clear text"
          title="Clear text"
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
      {/if}
    {/if}

    <button
      type="button"
      class="icon-button"
      onclick={() => void app.pasteFromClipboard()}
      aria-label="Paste from clipboard"
      title="Paste from clipboard (Ctrl+Shift+V to paste and proofread)"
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
        <rect x="8" y="2" width="8" height="4" rx="1" />
        <path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" />
      </svg>
    </button>

    <div class="header-divider" aria-hidden="true" data-tauri-drag-region></div>

    <div class="options-anchor" bind:this={optionsAnchor}>
      <button
        type="button"
        class={app.optionsPopoverOpen
          ? "icon-button options-button active"
          : "icon-button options-button"}
        aria-haspopup="dialog"
        aria-expanded={app.optionsPopoverOpen}
        aria-label="Proofreading options"
        title="Proofreading options"
        onclick={() => app.toggleOptionsPopover()}
        disabled={!app.settings}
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
          <path d="M3 8h7" />
          <path d="M14 8h3" />
          <circle cx="12" cy="8" r="2" />
          <path d="M3 14h10" />
          <path d="M17 14h4" />
          <circle cx="14" cy="14" r="2" />
          <path d="M3 20h5" />
          <path d="M12 20h9" />
          <circle cx="10" cy="20" r="2" />
        </svg>
      </button>
      {#if app.optionsPopoverOpen}
        <OptionsPopover />
      {/if}
    </div>
  </div>
</header>

<style>
  .left-header {
    position: relative;
    z-index: 40;
    flex-shrink: 0;
    min-width: 0;
    padding: 8px 12px;
    background: var(--bg-input);
  }

  .header-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    min-width: 0;
  }

  .header-row > :global(button),
  .primary-wrap,
  .depth-toggle,
  .header-divider,
  .options-anchor {
    flex-shrink: 0;
  }

  .depth-toggle {
    display: inline-flex;
    padding: 2px;
    border-radius: 7px;
    background: var(--bg-raised);
    border: 1px solid var(--border);
  }

  .depth-option {
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    white-space: nowrap;
    cursor: pointer;
  }

  .depth-option:hover:not(:disabled) {
    color: var(--text);
  }

  .depth-option.active {
    background: var(--selection);
    color: var(--text);
  }

  .depth-option:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .primary-wrap {
    display: inline-flex;
  }

  .clear-confirm {
    height: 30px;
    padding: 0 9px;
    border-radius: 6px;
    border: 1px solid var(--danger);
    background: transparent;
    color: var(--danger);
    font: inherit;
    font-size: 12px;
    white-space: nowrap;
    cursor: pointer;
  }

  .clear-confirm:hover {
    background: var(--diff-del-bg);
  }

  .header-divider {
    width: 1px;
    height: 20px;
    background: var(--border);
  }

  .options-anchor {
    position: relative;
  }

  .options-button {
    position: relative;
  }

  .options-button.active {
    color: var(--text);
    background: var(--bg-raised);
    border-color: var(--border);
  }

  .primary {
    height: 30px;
    padding: 0 14px;
    border-radius: 6px;
    border: 1px solid var(--accent);
    background: var(--accent);
    color: var(--on-accent);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    white-space: nowrap;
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
