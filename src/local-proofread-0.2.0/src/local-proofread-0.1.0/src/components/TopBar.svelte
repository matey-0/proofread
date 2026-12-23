<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import type { Language, Mode } from "$lib/types";
  import PresetPopover from "./PresetPopover.svelte";

  const modes: { value: Mode; label: string }[] = [
    { value: "basic", label: "Basic" },
    { value: "standard", label: "Standard" },
    { value: "best", label: "Best" },
  ];

  const languages: { value: Language; label: string }[] = [
    { value: "en-GB", label: "English (UK)" },
    { value: "en-US", label: "English (US)" },
    { value: "en-CA", label: "English (Canada)" },
    { value: "en-AU", label: "English (Australia)" },
  ];

  let presetAnchor = $state<HTMLDivElement | undefined>();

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
</script>

<svelte:window onpointerdown={onWindowPointerDown} />

<header class="top-bar">
  <div class="left">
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

    <div class="language-select">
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
        stroke-width="1.8"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <path d="m7 15 5 5 5-5" />
        <path d="m7 9 5-5 5 5" />
      </svg>
    </div>

    {#if app.inputText.length > 0}
      <button
        type="button"
        class="icon-button"
        onclick={() => app.clearAll()}
        aria-label="Clear text"
        title="Clear text"
      >
        <svg
          viewBox="0 0 24 24"
          width="17"
          height="17"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M6 6l12 12" />
          <path d="M18 6L6 18" />
        </svg>
      </button>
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
        width="17"
        height="17"
        fill="none"
        stroke="currentColor"
        stroke-width="1.7"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <rect x="8" y="2" width="8" height="4" rx="1" />
        <path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" />
      </svg>
    </button>

    <div class="divider" aria-hidden="true"></div>

    <div class="preset-anchor" bind:this={presetAnchor}>
      <button
        type="button"
        class={app.presetPopoverOpen
          ? "icon-button preset-button active"
          : "icon-button preset-button"}
        aria-haspopup="dialog"
        aria-expanded={app.presetPopoverOpen}
        aria-label="Presets"
        title={
          app.preset
            ? `Presets – ${app.preset.name}${app.presetDirty ? " (unsaved changes)" : ""}`
            : "Presets"
        }
        onclick={() => app.togglePresetPopover()}
        disabled={!app.preset}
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
      aria-label="Settings"
      title="Settings (Ctrl+,)"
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

  .left,
  .actions,
  .controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .left {
    min-width: 0;
  }

  .divider {
    width: 1px;
    height: 20px;
    background: var(--border);
    flex-shrink: 0;
  }

  .language-select {
    position: relative;
    display: flex;
    align-items: center;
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

  .preset-anchor {
    position: relative;
    flex-shrink: 0;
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
