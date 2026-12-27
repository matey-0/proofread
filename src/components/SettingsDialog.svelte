<script lang="ts">
  import { onMount } from "svelte";
  import { listModels } from "$lib/api";
  import { app } from "$lib/stores/app.svelte";
  import type {
    DecisionModelConfig,
    Mode,
    Provider,
    Settings,
    Theme,
  } from "$lib/types";

  interface DraftProvider extends Provider {
    key: number;
  }

  interface ModelState {
    status: "idle" | "loading" | "ready" | "error";
    models: string[];
    error: string | null;
    lookup: string;
  }

  type ModeSlot = "standard" | "best";
  const modeSlots: { slot: ModeSlot; label: string }[] = [
    { slot: "standard", label: "Standard" },
    { slot: "best", label: "Best" },
  ];

  let dialogEl = $state<HTMLDivElement | undefined>();
  let previouslyFocused: HTMLElement | null = null;
  let nextKey = 0;
  const initial = app.settings;

  let providers = $state<DraftProvider[]>(
    initial
      ? initial.providers.map((provider) => ({ ...provider, key: nextKey++ }))
      : [],
  );
  let modes = $state<{ standard: { provider: string; model: string }; best: { provider: string; model: string } }>(
    initial
      ? {
          standard: { ...initial.modes.standard },
          best: { ...initial.modes.best },
        }
      : { standard: { provider: "", model: "" }, best: { provider: "", model: "" } },
  );
  let decision = $state<DecisionModelConfig>(
    initial
      ? { ...initial.decisionModel }
      : { enabled: false, provider: "", model: "" },
  );
  const activePreset = initial?.activePreset ?? "default-uk";
  const activeMode: Mode = initial?.activeMode ?? "best";
  let theme = $state<Theme>(initial?.theme ?? "system");
  const themeOptions: { value: Theme; label: string }[] = [
    { value: "system", label: "System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];
  const valePath = initial?.valePath ?? null;
  const requestTimeoutSec = initial?.requestTimeoutSec ?? 120;

  let modelStates = $state<Record<number, ModelState>>({});
  let saveError = $state<string | null>(null);
  let saving = $state(false);

  function messageOf(error: unknown): string {
    if (typeof error === "string") {
      return error;
    }
    if (error instanceof Error) {
      return error.message;
    }
    return String(error);
  }

  function lookupFor(provider: Provider): string {
    return `${provider.baseUrl.trim()}\u0000${provider.bearerToken ?? ""}`;
  }

  async function loadModels(provider: DraftProvider, force = false): Promise<void> {
    const lookup = lookupFor(provider);
    const existing = modelStates[provider.key];
    if (!force && existing && existing.lookup === lookup && existing.status !== "error") {
      return;
    }
    if (provider.baseUrl.trim().length === 0) {
      modelStates[provider.key] = {
        status: "idle",
        models: [],
        error: null,
        lookup,
      };
      return;
    }

    modelStates[provider.key] = {
      status: "loading",
      models: existing?.models ?? [],
      error: null,
      lookup,
    };
    try {
      const models = await listModels(
        {
          id: provider.id.trim() || "provider",
          baseUrl: provider.baseUrl.trim(),
          bearerToken: provider.bearerToken,
        },
        Math.min(requestTimeoutSec, 15),
      );
      const current = providers.find((item) => item.key === provider.key);
      if (!current || lookupFor(current) !== lookup) {
        return;
      }
      modelStates[provider.key] = {
        status: "ready",
        models,
        error: null,
        lookup,
      };
    } catch (error) {
      const current = providers.find((item) => item.key === provider.key);
      if (!current || lookupFor(current) !== lookup) {
        return;
      }
      modelStates[provider.key] = {
        status: "error",
        models: existing?.models ?? [],
        error: messageOf(error),
        lookup,
      };
    }
  }

  onMount(() => {
    previouslyFocused = document.activeElement as HTMLElement | null;
    dialogEl?.focus();
    for (const provider of providers) {
      void loadModels(provider);
    }
    return () => {
      previouslyFocused?.focus();
    };
  });

  function trapTab(event: KeyboardEvent): void {
    if (!dialogEl) {
      return;
    }
    const focusable = dialogEl.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), select, input, textarea, [tabindex]:not([tabindex="-1"])',
    );
    if (focusable.length === 0) {
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === dialogEl)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  const modeRows = $derived(
    modeSlots.map((entry) => ({
      ...entry,
      provider: providers.find((item) => item.id === modes[entry.slot].provider) ?? null,
      state: modelStateForProvider(modes[entry.slot].provider),
    })),
  );

  const decisionRow = $derived({
    provider: providers.find((item) => item.id === decision.provider) ?? null,
    state: modelStateForProvider(decision.provider),
  });

  function modelStateForProvider(providerId: string): ModelState | null {
    const provider = providers.find((item) => item.id === providerId);
    if (!provider) {
      return null;
    }
    return modelStates[provider.key] ?? null;
  }

  function modelOptionsFor(providerId: string, current: string): string[] {
    const provider = providers.find((item) => item.id === providerId);
    const models = provider ? (modelStates[provider.key]?.models ?? []) : [];
    const options = [...models];
    if (current && !options.includes(current)) {
      options.unshift(current);
    }
    return options;
  }

  function modelOptions(slot: ModeSlot): string[] {
    return modelOptionsFor(modes[slot].provider, modes[slot].model);
  }

  function chooseDecisionProvider(nextProviderId: string): void {
    const previous = decision.provider;
    decision.provider = nextProviderId;
    if (previous !== nextProviderId) {
      decision.model = "";
    }
    const provider = providers.find((item) => item.id === nextProviderId);
    if (provider) {
      void loadModels(provider);
    }
  }

  function renameProvider(provider: DraftProvider, nextId: string): void {
    const previous = provider.id;
    provider.id = nextId;
    if (previous !== nextId) {
      for (const slot of ["standard", "best"] as const) {
        if (modes[slot].provider === previous) {
          modes[slot].provider = nextId;
        }
      }
      if (decision.provider === previous) {
        decision.provider = nextId;
      }
    }
  }

  function removeProvider(provider: DraftProvider): void {
    if (providers.length <= 1) {
      return;
    }
    providers = providers.filter((item) => item.key !== provider.key);
    const remainingKeys = Object.keys(modelStates)
      .map(Number)
      .filter((key) => key !== provider.key);
    const nextStates: Record<number, ModelState> = {};
    for (const key of remainingKeys) {
      nextStates[key] = modelStates[key];
    }
    modelStates = nextStates;

    const fallback = providers[0]?.id ?? "";
    for (const slot of ["standard", "best"] as const) {
      if (modes[slot].provider === provider.id) {
        modes[slot].provider = fallback;
        modes[slot].model = "";
      }
    }
    if (decision.provider === provider.id) {
      decision.provider = fallback;
      decision.model = "";
    }
  }

  function addProvider(): void {
    const provider: DraftProvider = {
      key: nextKey++,
      id: "",
      baseUrl: "",
      bearerToken: null,
    };
    providers = [...providers, provider];
    for (const slot of ["standard", "best"] as const) {
      if (!modes[slot].provider) {
        modes[slot].provider = "";
      }
    }
  }

  function setProviderField(
    provider: DraftProvider,
    field: "id" | "baseUrl" | "bearerToken",
    value: string,
  ): void {
    if (field === "id") {
      renameProvider(provider, value);
    } else if (field === "baseUrl") {
      provider.baseUrl = value;
    } else {
      provider.bearerToken = value.length > 0 ? value : null;
    }
  }

  function refreshForCurrentProvider(provider: DraftProvider): void {
    void loadModels(provider);
  }

  function chooseModeProvider(slot: ModeSlot, nextProviderId: string): void {
    const previous = modes[slot].provider;
    modes[slot].provider = nextProviderId;
    if (previous !== nextProviderId) {
      modes[slot].model = "";
    }
    const provider = providers.find((item) => item.id === nextProviderId);
    if (provider) {
      void loadModels(provider);
    }
  }

  async function save(): Promise<void> {
    saveError = null;
    const seen = new Set<string>();
    for (const provider of providers) {
      const id = provider.id.trim();
      if (!id) {
        saveError = "Give every provider a name.";
        return;
      }
      if (seen.has(id)) {
        saveError = `Provider name “${id}” is used more than once.`;
        return;
      }
      seen.add(id);
      const baseUrl = provider.baseUrl.trim();
      if (!baseUrl) {
        saveError = `Add a base URL for “${id}”.`;
        return;
      }
      if (!/^https?:\/\//.test(baseUrl)) {
        saveError = `The base URL for “${id}” must start with http:// or https://.`;
        return;
      }
    }
    for (const slot of ["standard", "best"] as const) {
      modes[slot].provider = modes[slot].provider.trim();
      if (!seen.has(modes[slot].provider)) {
        modes[slot].provider = providers[0]?.id.trim() ?? "";
        modes[slot].model = "";
      }
    }
    decision.provider = decision.provider.trim();
    if (!seen.has(decision.provider)) {
      decision.provider = providers[0]?.id.trim() ?? "";
      decision.model = "";
    }

    const next: Settings = {
      providers: providers.map((provider) => ({
        id: provider.id.trim(),
        baseUrl: provider.baseUrl.trim(),
        bearerToken:
          provider.bearerToken && provider.bearerToken.trim().length > 0
            ? provider.bearerToken.trim()
            : null,
      })),
      modes: {
        standard: { ...modes.standard },
        best: { ...modes.best },
      },
      decisionModel: {
        enabled: decision.enabled,
        provider: decision.provider,
        model: decision.model.trim(),
      },
      activePreset,
      activeMode,
      theme,
      valePath,
      requestTimeoutSec,
    };

    saving = true;
    try {
      await app.persistSettings(next);
      app.closeSettings();
    } catch (error) {
      saveError = messageOf(error);
    } finally {
      saving = false;
    }
  }

  function usesPlainHttp(url: string): boolean {
    return /^http:\/\//i.test(url.trim()) &&
      !/^http:\/\/(localhost|127\.0\.0\.1|\[::1\])(:|\/|$)/i.test(url.trim());
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      app.closeSettings();
      return;
    }
    if (event.key === "Tab") {
      trapTab(event);
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="backdrop" role="presentation">
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="settings-title"
    tabindex="-1"
    bind:this={dialogEl}
  >
    <header class="dialog-header">
      <h2 id="settings-title">Settings</h2>
      <button
        type="button"
        class="close"
        onclick={() => app.closeSettings()}
        aria-label="Close settings"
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
    </header>

    <div class="dialog-body">
      <section class="section">
        <h3>Providers</h3>
        {#each providers as provider (provider.key)}
          <div class="provider">
            <label>
              <span>Name</span>
              <input
                type="text"
                value={provider.id}
                placeholder="ollama"
                autocomplete="off"
                oninput={(event) =>
                  setProviderField(
                    provider,
                    "id",
                    (event.currentTarget as HTMLInputElement).value,
                  )}
              />
            </label>
            <label class="wide">
              <span>Base URL</span>
              <input
                type="text"
                value={provider.baseUrl}
                placeholder="http://host:port"
                autocomplete="off"
                spellcheck="false"
                oninput={(event) =>
                  setProviderField(
                    provider,
                    "baseUrl",
                    (event.currentTarget as HTMLInputElement).value,
                  )}
                onblur={() => refreshForCurrentProvider(provider)}
              />
            </label>
            <label class="wide">
              <span>Bearer token (optional)</span>
              <input
                type="password"
                value={provider.bearerToken ?? ""}
                autocomplete="off"
                oninput={(event) =>
                  setProviderField(
                    provider,
                    "bearerToken",
                    (event.currentTarget as HTMLInputElement).value,
                  )}
                onblur={() => refreshForCurrentProvider(provider)}
              />
            </label>
            {#if usesPlainHttp(provider.baseUrl)}
              <p class="field-note span-note">
                Plain HTTP sends your text to that host unencrypted. Prefer https:// or a localhost address.
              </p>
            {/if}
            <button
              type="button"
              class="ghost remove"
              disabled={providers.length <= 1}
              onclick={() => removeProvider(provider)}
            >
              Remove
            </button>
          </div>
        {/each}
        <button type="button" class="ghost" onclick={addProvider}>Add provider</button>
      </section>

      <section class="section">
        <h3>Models</h3>
        {#each modeRows as row (row.slot)}
          <div class="mode-row">
            <span class="mode-label">{row.label}</span>
            <label>
              <span>Provider</span>
              <select
                value={modes[row.slot].provider}
                onchange={(event) =>
                  chooseModeProvider(
                    row.slot,
                    (event.currentTarget as HTMLSelectElement).value,
                  )}
              >
                {#each providers as option (option.key)}
                  <option value={option.id}>{option.id || "(unnamed)"}</option>
                {/each}
              </select>
            </label>
            <label class="model-field">
              <span>Model</span>
              <div class="model-picker">
                <select
                  value={modes[row.slot].model}
                  title={modes[row.slot].model}
                  onchange={(event) =>
                    (modes[row.slot].model = (event.currentTarget as HTMLSelectElement).value)}
                >
                  <option value="">Select a model</option>
                  {#each modelOptions(row.slot) as model (model)}
                    <option value={model}>{model}</option>
                  {/each}
                </select>
                <button
                  type="button"
                  class="ghost refresh"
                  disabled={!row.provider ||
                    !row.provider.baseUrl.trim() ||
                    row.state?.status === "loading"}
                  onclick={() => row.provider && loadModels(row.provider, true)}
                >
                  {row.state?.status === "loading" ? "Loading…" : "Refresh"}
                </button>
              </div>
            </label>
            {#if row.state?.status === "error"}
              <div class="field-note error-note">
                <span>Couldn't load models. Check the base URL and try refreshing.</span>
                <details class="error-details">
                  <summary>Details</summary>
                  <span>{row.state.error}</span>
                </details>
              </div>
            {:else if row.state?.status === "ready" && row.state.models.length === 0}
              <p class="field-note">The server returned no models.</p>
            {:else if !row.provider}
              <p class="field-note">Choose a provider for {row.label} mode.</p>
            {/if}
          </div>
        {/each}
      </section>

      <section class="section">
        <h3>Decision model</h3>
        <label class="toggle-row">
          <input
            type="checkbox"
            checked={decision.enabled}
            onchange={(event) =>
              (decision.enabled = (event.currentTarget as HTMLInputElement).checked)}
          />
          <span>Ask a decision model whether each change is required</span>
        </label>
        <p class="section-note">
          Changes it marks optional start rejected. Harper spelling and grammar fixes are never marked optional.
        </p>
        <div class="mode-row">
          <span class="mode-label">Decision</span>
          <label>
            <span>Provider</span>
            <select
              value={decision.provider}
              disabled={!decision.enabled}
              onchange={(event) =>
                chooseDecisionProvider(
                  (event.currentTarget as HTMLSelectElement).value,
                )}
            >
              {#each providers as option (option.key)}
                <option value={option.id}>{option.id || "(unnamed)"}</option>
              {/each}
            </select>
          </label>
          <label class="model-field">
            <span>Model</span>
            <div class="model-picker">
              <select
                value={decision.model}
                disabled={!decision.enabled}
                title={decision.model}
                onchange={(event) =>
                  (decision.model = (event.currentTarget as HTMLSelectElement).value)}
              >
                <option value="">Select a model</option>
                {#each modelOptionsFor(decision.provider, decision.model) as model (model)}
                  <option value={model}>{model}</option>
                {/each}
              </select>
              <button
                type="button"
                class="ghost refresh"
                disabled={!decision.enabled ||
                  !decisionRow.provider ||
                  !decisionRow.provider.baseUrl.trim() ||
                  decisionRow.state?.status === "loading"}
                onclick={() =>
                  decisionRow.provider && loadModels(decisionRow.provider, true)}
              >
                {decisionRow.state?.status === "loading" ? "Loading…" : "Refresh"}
              </button>
            </div>
          </label>
          {#if decision.enabled}
            {#if decisionRow.state?.status === "error"}
              <div class="field-note error-note">
                <span>Couldn't load models. Check the base URL and try refreshing.</span>
                <details class="error-details">
                  <summary>Details</summary>
                  <span>{decisionRow.state.error}</span>
                </details>
              </div>
            {:else if decisionRow.state?.status === "ready" && decisionRow.state.models.length === 0}
              <p class="field-note">The server returned no models.</p>
            {:else if !decisionRow.provider}
              <p class="field-note">Choose a provider for the decision model.</p>
            {/if}
          {/if}
        </div>
        <p class="section-note">
          Uses the selected provider's /v1/systemone decision endpoint.
        </p>
      </section>

      <section class="section">
        <h3>Keyboard shortcuts</h3>
        <div class="shortcuts">
          <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Enter</kbd><span>Proofread</span></div>
          <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd><span>Paste and proofread</span></div>
          <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd><span>Copy corrected text</span></div>
          <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>,</kbd><span>Open settings</span></div>
          <div class="shortcut"><kbd>Alt</kbd>+<kbd>1</kbd><span>Basic mode</span></div>
          <div class="shortcut"><kbd>Alt</kbd>+<kbd>2</kbd><span>Standard mode</span></div>
          <div class="shortcut"><kbd>Alt</kbd>+<kbd>3</kbd><span>Best mode</span></div>
          <div class="shortcut"><kbd>Esc</kbd><span>Close popovers and dialogs</span></div>
        </div>
      </section>

      <section class="section">
        <h3>Appearance</h3>
        <div class="theme-options" role="group" aria-label="Theme">
          {#each themeOptions as option (option.value)}
            <button
              type="button"
              class="theme-option {theme === option.value ? 'active' : ''}"
              aria-pressed={theme === option.value}
              onclick={() => (theme = option.value)}
            >
              {option.label}
            </button>
          {/each}
        </div>
      </section>

      {#if saveError}
        <p class="save-error" role="alert">{saveError}</p>
      {/if}
    </div>

    <footer class="dialog-footer">
      <button type="button" class="ghost" onclick={() => app.closeSettings()}>Cancel</button>
      <button type="button" class="primary" disabled={saving} onclick={() => save()}>
        {saving ? "Saving…" : "Save"}
      </button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    padding: 24px;
    background: rgba(0, 0, 0, 0.55);
  }

  .dialog {
    width: min(680px, 100%);
    max-height: 88vh;
    display: flex;
    flex-direction: column;
    background: var(--bg-output);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 10px;
    box-shadow: 0 18px 48px rgba(0, 0, 0, 0.4);
  }

  .dialog:focus {
    outline: none;
  }

  .dialog-header,
  .dialog-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 18px;
    flex-shrink: 0;
  }

  .dialog-header {
    border-bottom: 1px solid var(--border);
  }

  .dialog-footer {
    border-top: 1px solid var(--border);
    justify-content: flex-end;
  }

  .dialog-header h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }

  .dialog-body {
    padding: 16px 18px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .section h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .toggle-row {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--text);
    cursor: pointer;
  }

  .toggle-row input {
    width: 15px;
    height: 15px;
    padding: 0;
    margin: 0;
    accent-color: var(--accent);
  }

  .section-note {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
    line-height: 1.45;
  }

  .provider {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 2fr) minmax(0, 1.5fr) auto;
    gap: 0.75rem;
    align-items: end;
    padding: 10px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg-raised);
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--text-muted);
    min-width: 0;
  }

  input {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
  }

  input,
  select {
    width: 100%;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }

  input:focus,
  select:focus {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .mode-row {
    display: grid;
    grid-template-columns: 76px 1fr 1.4fr;
    gap: 8px;
    align-items: end;
  }

  .mode-label {
    font-size: 14px;
    padding-bottom: 6px;
  }

  .model-picker {
    display: flex;
    gap: 6px;
  }

  .model-field {
    min-width: 0;
  }

  .field-note {
    grid-column: 2 / -1;
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .field-note.span-note {
    grid-column: 1 / -1;
  }

  .error-note {
    display: flex;
    flex-direction: column;
    gap: 4px;
    color: var(--danger);
  }

  .error-details summary {
    cursor: pointer;
    color: var(--text-muted);
  }

  .error-details span {
    white-space: pre-wrap;
    color: var(--text-muted);
  }

  .shortcuts {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 6px 16px;
  }

  .shortcut {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--text-muted);
  }

  kbd {
    display: inline-block;
    padding: 1px 5px;
    border: 1px solid var(--border);
    border-bottom-width: 2px;
    border-radius: 3px;
    background: var(--bg-raised);
    color: var(--text);
    font: inherit;
    font-size: 11px;
    line-height: 1.4;
  }

  .save-error {
    margin: 0;
    padding: 8px 10px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    color: var(--danger);
    font-size: 13px;
    white-space: pre-wrap;
  }

  .theme-options {
    display: flex;
    gap: 6px;
  }

  .theme-option {
    height: 30px;
    padding: 0 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .theme-option:hover {
    color: var(--text);
    border-color: var(--text-faint);
  }

  .theme-option.active {
    color: var(--text);
    border-color: var(--accent);
    background: var(--selection);
  }

  .primary {
    height: 30px;
    padding: 0 16px;
    border-radius: 6px;
    border: 1px solid var(--accent);
    background: var(--accent);
    color: var(--on-accent);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
  }

  .ghost {
    height: 30px;
    padding: 0 10px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .ghost:hover:not(:disabled) {
    border-color: var(--accent);
  }

  .ghost:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .remove {
    color: var(--danger);
    align-self: end;
  }

  .refresh {
    flex-shrink: 0;
  }

  .close {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border: none;
    background: none;
    color: var(--text-muted);
    border-radius: 6px;
    cursor: pointer;
    padding: 0;
  }

  .close:hover {
    color: var(--text);
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  @media (max-width: 620px) {
    .provider {
      grid-template-columns: 1fr;
    }

    .mode-row {
      grid-template-columns: 1fr;
    }

    .field-note {
      grid-column: auto;
    }
  }
</style>
