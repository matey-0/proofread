<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import type { Language } from "$lib/types";
  import PresetPopover from "./PresetPopover.svelte";

  const languages: { value: Language; label: string }[] = [
    { value: "en-GB", label: "English (UK)" },
    { value: "en-US", label: "English (US)" },
    { value: "en-CA", label: "English (Canada)" },
    { value: "en-AU", label: "English (Australia)" },
  ];

  let presetAnchor = $state<HTMLDivElement | undefined>();
  let clearArmed = $state(false);
  let clearTimer: ReturnType<typeof setTimeout> | undefined;

  const proofreadDisabled = $derived(
    app.inputText.trim().length === 0 || !app.settings || !app.preset,
  );
  const presetLabel = $derived(
    app.preset
      ? `Presets – ${app.preset.name}${
          app.presetDirty
            ? " (unsaved changes)"
            : !app.isDefaultPreset
              ? " (custom preset)"
              : ""
        }`
      : "Presets",
  );

  function chooseLanguage(event: Event): void {
    const language = (event.currentTarget as HTMLSelectElement).value as Language;
    app.updatePreset({ language });
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!app.presetPopoverOpen || !presetAnchor) {
      return;
    }
    const target = event.target as Node | null;
    if (target && !presetAnchor.contains(target)) {
      app.closePresetPopover();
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
        : "Proofread (Ctrl+Enter)"}
    >
      <button
        type="button"
        class="primary"
        onclick={() => app.runProofread()}
        disabled={proofreadDisabled}
      >
        Proofread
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

    <div class="language-select" data-tauri-drag-region>
      <select
        aria-label="Language"
        value={app.preset?.language ?? "en-GB"}
        onchange={chooseLanguage}
        disabled={!app.preset}
      >
        {#each languages as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
      <svg
        class="language-chevron"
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
        <path d="m6 9 6 6 6-6" />
      </svg>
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

    <div class="preset-anchor" bind:this={presetAnchor}>
      <button
        type="button"
        class={app.presetPopoverOpen
          ? "icon-button preset-button active"
          : "icon-button preset-button"}
        aria-haspopup="dialog"
        aria-expanded={app.presetPopoverOpen}
        aria-label={presetLabel}
        title={presetLabel}
        onclick={() => app.togglePresetPopover()}
        disabled={!app.preset}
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
          <path
            d="M20 2.5l.6 1.2 1.3.2-.95.9.23 1.3-1.18-.6-1.18.6.23-1.3-.95-.9 1.3-.2z"
            fill="currentColor"
            stroke="none"
          />
        </svg>
        {#if !app.isDefaultPreset || app.presetDirty}
          <span class="preset-badge" aria-hidden="true"></span>
        {/if}
      </button>
      {#if app.presetPopoverOpen}
        <PresetPopover />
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
  .language-select,
  .header-divider,
  .preset-anchor {
    flex-shrink: 0;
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

  .language-select {
    position: relative;
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .language-select select {
    height: 30px;
    padding: 0 24px 0 8px;
    appearance: none;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .language-select select:hover:not(:disabled) {
    background: var(--bg-raised);
    border-color: var(--border);
  }

  .language-select select:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .language-select select:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .language-chevron {
    position: absolute;
    right: 7px;
    top: 50%;
    transform: translateY(-50%);
    color: var(--text-muted);
    pointer-events: none;
  }

  .header-divider {
    width: 1px;
    height: 20px;
    background: var(--border);
  }

  .preset-anchor {
    position: relative;
  }

  .preset-button {
    position: relative;
  }

  .preset-button.active {
    color: var(--text);
    background: var(--bg-raised);
    border-color: var(--border);
  }

  .preset-badge {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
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
