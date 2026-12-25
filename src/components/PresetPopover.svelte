<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
  import type {
    CorrectionLevel,
    Formality,
    ReadingLevel,
    PresetSummary,
    WritingStyle,
  } from "$lib/types";

  const formalityOptions: { value: Formality; label: string }[] = [
    { value: "standard", label: "Standard" },
    { value: "formal", label: "Formal" },
    { value: "informal", label: "Informal" },
  ];

  const readingLevels: {
    value: ReadingLevel;
    label: string;
    tick: string;
    description: string;
  }[] = [
    {
      value: "std",
      label: "Std",
      tick: "Std",
      description: "No specific reading level; keep the text’s natural vocabulary and structure.",
    },
    {
      value: "a1",
      label: "A1",
      tick: "A1",
      description: "Simple words and very short sentences for beginner readers.",
    },
    {
      value: "a2",
      label: "A2",
      tick: "A2",
      description: "Everyday vocabulary and short, straightforward sentences.",
    },
    {
      value: "b1",
      label: "B1",
      tick: "B1",
      description: "Clear, familiar language with moderate sentence length.",
    },
    {
      value: "b2",
      label: "B2",
      tick: "B2",
      description: "Varied vocabulary and complex sentences for confident readers.",
    },
    {
      value: "c1",
      label: "C1",
      tick: "C1",
      description: "Sophisticated vocabulary and varied structures for advanced readers.",
    },
    {
      value: "c2",
      label: "C2 – Mastery",
      tick: "C2 – Mastery",
      description:
        "Full range of vocabulary, including idioms, nuanced expressions and sophisticated structures",
    },
  ];

  const writingStyleOptions: { value: WritingStyle; label: string }[] = [
    { value: "general", label: "General" },
    { value: "academic", label: "Academic" },
    { value: "business", label: "Business" },
    { value: "casual", label: "Casual" },
    { value: "creative", label: "Creative" },
    { value: "email", label: "Email" },
  ];

  const correctionLevels: {
    value: CorrectionLevel;
    label: string;
    description: string;
  }[] = [
    {
      value: "light",
      label: "Light",
      description: "Fix every clear spelling, grammar, punctuation and capitalisation error.",
    },
    {
      value: "standard",
      label: "Standard",
      description: "Fix errors and improve clarity and readability.",
    },
    {
      value: "comprehensive",
      label: "Comprehensive",
      description: "Thorough editing including style and tone improvements.",
    },
  ];

  type PickerAction = "saveAs" | "rename" | "delete" | null;

  let action = $state<PickerAction>(null);
  let nameInput = $state("");
  let nameField = $state<HTMLInputElement | undefined>();
  let popoverEl = $state<HTMLDivElement | undefined>();

  $effect(() => {
    // Move focus into the popover when it opens.
    const first = popoverEl?.querySelector<HTMLElement>("select");
    first?.focus();
  });

  function trapTab(event: KeyboardEvent): void {
    if (event.key !== "Tab" || !popoverEl) {
      return;
    }
    const focusable = popoverEl.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), select, input, textarea, [tabindex]:not([tabindex="-1"])',
    );
    if (focusable.length === 0) {
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  const activeSlug = $derived(app.settings?.activePreset ?? "default-uk");
  const presetOptions = $derived.by((): PresetSummary[] => {
    const items = [...app.presets];
    const slug = app.settings?.activePreset;
    if (slug && !items.some((item) => item.slug === slug)) {
      items.push({ slug, name: app.preset?.name ?? slug });
      items.sort((a, b) => a.slug.localeCompare(b.slug));
    }
    return items;
  });

  const readingIndex = $derived.by(() => {
    const index = readingLevels.findIndex(
      (level) => level.value === app.preset?.readingLevel,
    );
    return index < 0 ? readingLevels.length - 1 : index;
  });
  const currentReading = $derived(readingLevels[readingIndex] ?? readingLevels[6]);
  const contextValue = $derived(app.preset?.context ?? "");
  const contextLength = $derived(contextValue.length);

  $effect(() => {
    if ((action === "saveAs" || action === "rename") && nameField) {
      nameField.focus();
      nameField.select();
    }
  });

  function updateContext(event: Event): void {
    const value = (event.currentTarget as HTMLTextAreaElement).value.slice(0, 500);
    app.updatePreset({ context: value });
  }

  function beginAction(next: Exclude<PickerAction, null>): void {
    app.presetError = null;
    action = next;
    nameInput = next === "rename" ? (app.preset?.name ?? "") : "";
  }

  function cancelAction(): void {
    action = null;
    nameInput = "";
    app.presetError = null;
  }

  async function choosePreset(event: Event): Promise<void> {
    const select = event.currentTarget as HTMLSelectElement;
    const ok = await app.selectPreset(select.value);
    if (!ok) {
      select.value = app.settings?.activePreset ?? "default-uk";
    }
  }

  async function submitName(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (action === "saveAs") {
      if (await app.savePresetAs(nameInput)) {
        cancelAction();
      }
    } else if (action === "rename") {
      if (await app.renamePreset(nameInput)) {
        cancelAction();
      }
    }
  }

  async function confirmDelete(): Promise<void> {
    const slug = app.settings?.activePreset;
    if (!slug) {
      return;
    }
    if (await app.deletePreset(slug)) {
      cancelAction();
    }
  }
</script>

<div
  class="popover"
  role="dialog"
  aria-modal="true"
  aria-label="Preset settings"
  tabindex="-1"
  bind:this={popoverEl}
  onkeydown={trapTab}
>
  <div class="preset-picker">
    <label class="select-wrap">
      <span class="sr-only">Preset</span>
      <select value={activeSlug} onchange={choosePreset} disabled={!app.preset}>
        {#each presetOptions as item (item.slug)}
          <option value={item.slug}>{item.name}</option>
        {/each}
      </select>
      <svg
        class="select-chevron"
        viewBox="0 0 24 24"
        width="14"
        height="14"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <path d="m6 9 6 6 6-6" />
      </svg>
    </label>
    <div class="preset-actions">
      <button
        type="button"
        class={app.presetDirty ? "small-button accent" : "small-button"}
        disabled={!app.preset}
        onclick={() => app.savePreset()}
      >
        Save
      </button>
      <button
        type="button"
        class="small-button"
        disabled={!app.preset}
        onclick={() => beginAction("saveAs")}
      >
        Save as
      </button>
      <button
        type="button"
        class="small-button"
        disabled={!app.preset}
        onclick={() => beginAction("rename")}
      >
        Rename
      </button>
      <button
        type="button"
        class="small-button"
        disabled={!app.preset || presetOptions.length <= 1}
        onclick={() => beginAction("delete")}
      >
        Delete
      </button>
    </div>
  </div>

  {#if action === "saveAs" || action === "rename"}
    <form class="inline-form" onsubmit={submitName}>
      <input
        bind:this={nameField}
        type="text"
        bind:value={nameInput}
        placeholder={action === "saveAs" ? "New preset name" : "Preset name"}
        maxlength="80"
        autocomplete="off"
        aria-label={action === "saveAs" ? "New preset name" : "Preset name"}
      />
      <button
        type="submit"
        class="small-button accent"
        disabled={nameInput.trim().length === 0}
      >
        {action === "saveAs" ? "Create" : "Rename"}
      </button>
      <button type="button" class="small-button" onclick={cancelAction}>Cancel</button>
    </form>
  {:else if action === "delete"}
    <div class="inline-form delete-confirm">
      <span>Delete “{app.preset?.name}”?</span>
      <button type="button" class="small-button danger" onclick={confirmDelete}>
        Delete preset
      </button>
      <button type="button" class="small-button" onclick={cancelAction}>Cancel</button>
    </div>
  {/if}

  {#if app.presetError}
    <p class="preset-error" role="alert">{app.presetError}</p>
  {:else if app.presetDirty}
    <p class="preset-status" role="status">Unsaved changes</p>
  {/if}

  <section class="group">
    <h3>Formality</h3>
    <div class="option-list" role="radiogroup" aria-label="Formality">
      {#each formalityOptions as option (option.value)}
        <button
          type="button"
          role="radio"
          aria-checked={app.preset?.formality === option.value}
          class={app.preset?.formality === option.value ? "option selected" : "option"}
          onclick={() => app.updatePreset({ formality: option.value })}
        >
          <span>{option.label}</span>
          {#if app.preset?.formality === option.value}
            <svg
              class="check"
              viewBox="0 0 24 24"
              width="15"
              height="15"
              fill="none"
              stroke="currentColor"
              stroke-width="2.2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path d="M20 6 9 17l-5-5" />
            </svg>
          {/if}
        </button>
      {/each}
    </div>
  </section>

  <section class="group">
    <div class="section-head">
      <h3>Reading Level</h3>
      <span class="current-reading">{currentReading.label}</span>
    </div>
    <div class="reading-slider">
      <input
        type="range"
        min="0"
        max={readingLevels.length - 1}
        step="1"
        value={readingIndex}
        aria-label="Reading level"
        aria-valuetext={currentReading.label}
        style={`--progress: ${(readingIndex / (readingLevels.length - 1)) * 100}%`}
        oninput={(event) => {
          const index = Number((event.currentTarget as HTMLInputElement).value);
          const level = readingLevels[index];
          if (level) {
            app.updatePreset({ readingLevel: level.value });
          }
        }}
      />
      <div class="slider-ticks" aria-hidden="true">
        {#each readingLevels as level, index (level.value)}
          <span
            class={index <= readingIndex ? "tick active" : "tick"}
            style={`--pos: ${(index / (readingLevels.length - 1)) * 100}%`}
          ></span>
        {/each}
      </div>
      <div class="tick-labels" aria-hidden="true">
        {#each readingLevels as level, index (level.value)}
          <span
            class={`tick-label${index === readingIndex ? " active" : ""}${index === 0 ? " first" : ""}${index === readingLevels.length - 1 ? " last" : ""}`}
            style={`--pos: ${(index / (readingLevels.length - 1)) * 100}%`}
          >
            {level.tick}
          </span>
        {/each}
      </div>
    </div>
    <p class="description">{currentReading.description}</p>
  </section>

  <div class="two-columns">
    <section class="group">
      <h3>Writing Style</h3>
      <div class="option-list" role="radiogroup" aria-label="Writing style">
        {#each writingStyleOptions as option (option.value)}
          <button
            type="button"
            role="radio"
            aria-checked={app.preset?.writingStyle === option.value}
            class={app.preset?.writingStyle === option.value
              ? "option selected"
              : "option"}
            onclick={() => app.updatePreset({ writingStyle: option.value })}
          >
            <span>{option.label}</span>
            {#if app.preset?.writingStyle === option.value}
              <svg
                class="check"
                viewBox="0 0 24 24"
                width="15"
                height="15"
                fill="none"
                stroke="currentColor"
                stroke-width="2.2"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <path d="M20 6 9 17l-5-5" />
              </svg>
            {/if}
          </button>
        {/each}
      </div>
    </section>

    <section class="group">
      <h3>Correction Level</h3>
      <div class="cards" role="radiogroup" aria-label="Correction level">
        {#each correctionLevels as option (option.value)}
          <button
            type="button"
            role="radio"
            aria-checked={app.preset?.correctionLevel === option.value}
            class={app.preset?.correctionLevel === option.value
              ? "card selected"
              : "card"}
            onclick={() => app.updatePreset({ correctionLevel: option.value })}
          >
            <span class="card-head">
              <span class="card-title">{option.label}</span>
              {#if app.preset?.correctionLevel === option.value}
                <svg
                  class="check"
                  viewBox="0 0 24 24"
                  width="15"
                  height="15"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="2.2"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d="M20 6 9 17l-5-5" />
                </svg>
              {/if}
            </span>
            <span class="card-description">{option.description}</span>
          </button>
        {/each}
      </div>
    </section>
  </div>

  <section class="group">
    <h3>Context</h3>
    <textarea
      rows="3"
      maxlength="500"
      placeholder="Add rules or context for the proofreader"
      value={contextValue}
      oninput={updateContext}
    ></textarea>
    <span class={contextLength >= 500 ? "counter at-limit" : "counter"}>
      {contextLength}/500
    </span>
  </section>

  <details class="group linter-options">
    <summary class="group-summary">Linter options</summary>
    <div class="toggles">
    <label class="toggle-row">
      <span>Use Harper</span>
      <input
        type="checkbox"
        role="switch"
        checked={app.preset?.enableHarper ?? false}
        onchange={(event) =>
          app.updatePreset({
            enableHarper: (event.currentTarget as HTMLInputElement).checked,
          })}
      />
      <span class="switch" aria-hidden="true"></span>
    </label>
    <label class="toggle-row">
      <span>Use Vale</span>
      <input
        type="checkbox"
        role="switch"
        checked={app.preset?.enableVale ?? false}
        onchange={(event) =>
          app.updatePreset({
            enableVale: (event.currentTarget as HTMLInputElement).checked,
          })}
      />
      <span class="switch" aria-hidden="true"></span>
    </label>
    <label class="toggle-row">
      <span>Use linter results to guide the rewrite</span>
      <input
        type="checkbox"
        role="switch"
        checked={app.preset?.groundWithLinters ?? false}
        onchange={(event) =>
          app.updatePreset({
            groundWithLinters: (event.currentTarget as HTMLInputElement).checked,
          })}
      />
      <span class="switch" aria-hidden="true"></span>
    </label>
    </div>
  </details>
</div>

<style>
  .popover {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 15;
    width: min(520px, calc(100vw - 32px));
    max-height: min(600px, calc(100vh - 72px));
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 14px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-output);
    color: var(--text);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.35);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }

  .preset-picker {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .select-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
    display: block;
  }

  .select-wrap select {
    width: 100%;
    height: 30px;
    padding: 0 28px 0 9px;
    appearance: none;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
  }

  .select-chevron {
    position: absolute;
    right: 9px;
    top: 50%;
    transform: translateY(-50%);
    color: var(--text-muted);
    pointer-events: none;
  }

  .preset-actions {
    display: flex;
    gap: 4px;
    flex-shrink: 0;
  }

  .small-button {
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    white-space: nowrap;
  }

  .small-button:hover:not(:disabled) {
    border-color: var(--accent);
  }

  .small-button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .small-button.accent {
    border-color: var(--accent);
    color: var(--accent);
  }

  .small-button.danger {
    border-color: var(--danger);
    color: var(--danger);
  }

  .inline-form {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    font-size: 12px;
  }

  .inline-form input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }

  .delete-confirm {
    justify-content: space-between;
  }

  .preset-error,
  .preset-status {
    margin: -8px 0 -4px;
    font-size: 12px;
  }

  .preset-error {
    color: var(--danger);
  }

  .preset-status {
    color: var(--text-muted);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-width: 0;
  }

  .group h3 {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .section-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .current-reading {
    font-size: 12px;
    font-weight: 600;
    color: var(--accent);
  }

  .option-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    min-height: 30px;
    padding: 4px 9px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }

  .option:hover {
    background: var(--bg-raised);
  }

  .option.selected {
    border-color: var(--accent);
    background: var(--selection);
  }

  .check {
    color: var(--accent);
    flex-shrink: 0;
  }

  .reading-slider {
    display: flex;
    flex-direction: column;
    padding-top: 2px;
  }

  .reading-slider input[type="range"] {
    appearance: none;
    width: 100%;
    height: 18px;
    margin: 0;
    background: transparent;
    cursor: pointer;
  }

  .reading-slider input[type="range"]::-webkit-slider-runnable-track {
    height: 4px;
    border-radius: 3px;
    background: linear-gradient(
      to right,
      var(--accent) 0 var(--progress),
      var(--border) var(--progress) 100%
    );
  }

  .reading-slider input[type="range"]::-webkit-slider-thumb {
    appearance: none;
    width: 14px;
    height: 14px;
    margin-top: -5px;
    border: 2px solid var(--bg-output);
    border-radius: 50%;
    background: var(--accent);
  }

  .reading-slider input[type="range"]::-moz-range-track {
    height: 4px;
    border-radius: 3px;
    background: var(--border);
  }

  .reading-slider input[type="range"]::-moz-range-progress {
    height: 4px;
    border-radius: 3px;
    background: var(--accent);
  }

  .reading-slider input[type="range"]::-moz-range-thumb {
    width: 11px;
    height: 11px;
    border: 2px solid var(--bg-output);
    border-radius: 50%;
    background: var(--accent);
  }

  .slider-ticks {
    position: relative;
    height: 6px;
    margin: 0 7px;
  }

  .tick {
    position: absolute;
    top: 0;
    left: var(--pos);
    width: 2px;
    height: 6px;
    border-radius: 3px;
    background: var(--border);
    transform: translateX(-50%);
  }

  .tick.active {
    background: var(--accent);
  }

  .tick-labels {
    position: relative;
    height: 16px;
    margin: 3px 7px 0;
  }

  .tick-label {
    position: absolute;
    left: var(--pos);
    transform: translateX(-50%);
    font-size: 11px;
    color: var(--text-faint);
    white-space: nowrap;
  }

  .tick-label.first {
    transform: none;
  }

  .tick-label.last {
    transform: translateX(-100%);
  }

  .tick-label.active {
    color: var(--text);
    font-weight: 600;
  }

  .description {
    margin: 2px 0 0;
    font-size: 12px;
    line-height: 1.4;
    color: var(--text-muted);
  }

  .two-columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.2fr);
    gap: 16px;
  }

  .cards {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 6px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .card:hover {
    background: var(--bg-raised);
  }

  .card.selected {
    border-color: var(--accent);
    background: var(--selection);
  }

  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .card-title {
    font-size: 13px;
    font-weight: 600;
  }

  .card-description {
    font-size: 11px;
    line-height: 1.35;
    color: var(--text-muted);
  }

  textarea {
    width: 100%;
    box-sizing: border-box;
    min-height: 68px;
    resize: vertical;
    padding: 8px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    line-height: 1.4;
  }

  textarea:focus-visible,
  .inline-form input:focus-visible,
  .select-wrap select:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .counter {
    align-self: flex-end;
    margin-top: -3px;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .counter.at-limit {
    color: var(--danger);
  }

  .linter-options > summary {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
    cursor: pointer;
    list-style-position: inside;
  }

  .linter-options .toggles {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 8px;
  }

  .toggle-row {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 32px;
    font-size: 13px;
    cursor: pointer;
  }

  .toggle-row input {
    position: absolute;
    right: 0;
    width: 34px;
    height: 20px;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }

  .switch {
    position: relative;
    flex-shrink: 0;
    width: 34px;
    height: 20px;
    border-radius: 10px;
    background: var(--border);
    transition: background 120ms ease;
  }

  .switch::after {
    content: "";
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--text-muted);
    transition: transform 120ms ease;
  }

  .toggle-row input:checked + .switch {
    background: var(--accent);
  }

  .toggle-row input:checked + .switch::after {
    transform: translateX(14px);
    background: var(--bg);
  }

  .toggle-row input:focus-visible + .switch {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
