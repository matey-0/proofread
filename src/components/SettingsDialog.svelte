<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import {
    deleteFeedbackLog,
    getFeedbackLogStatus,
    getValeStatus,
    listModels,
    runValeSync,
    testDecisionModel,
    testLanguageTool,
  } from "$lib/api";
  import {
    decisionModelSuggestions,
    decisionTestText,
    formatDecisionDuration,
  } from "$lib/decision";
  import { app } from "$lib/stores/app.svelte";
  import type {
    DecisionModelConfig,
    DecisionTestResult,
    FeedbackLogStatus,
    LanguageToolConfig,
    LanguageToolTestResult,
    ProtectedSpansConfig,
    Provider,
    Settings,
    Theme,
    ValeStatus,
    ValeSyncEvent,
  } from "$lib/types";

  type SettingsTab = "models" | "linters" | "writing" | "general";

  interface DraftProvider extends Provider {
    key: number;
  }

  interface ModelState {
    status: "idle" | "loading" | "ready" | "error";
    models: string[];
    error: string | null;
    lookup: string;
  }

  const TABS: { id: SettingsTab; label: string }[] = [
    { id: "models", label: "Models" },
    { id: "linters", label: "Linters" },
    { id: "writing", label: "Writing" },
    { id: "general", label: "General" },
  ];

  const DEFAULT_CONTEXT = "Use Oxford commas";
  const DEFAULT_PROVIDER: Provider = {
    id: "ollama",
    baseUrl: "http://localhost:11434",
    bearerToken: null,
  };
  const DEFAULT_PROTECTED_SPANS: ProtectedSpansConfig = {
    quotes: true,
    numbers: true,
    urlsAndEmails: true,
    code: true,
    properNouns: true,
  };

  let activeTab = $state<SettingsTab>("models");
  let dialogEl = $state<HTMLDivElement | undefined>();
  let previouslyFocused: HTMLElement | null = null;
  let nextKey = 0;
  const initial = app.settings;

  let providers = $state<DraftProvider[]>(
    initial
      ? initial.providers.map((provider) => ({ ...provider, key: nextKey++ }))
      : [],
  );
  let target = $state<{ provider: string; model: string }>(
    initial
      ? { provider: initial.provider, model: initial.model }
      : { provider: "", model: "" },
  );
  let decision = $state<DecisionModelConfig>(
    initial
      ? {
          ...initial.decisionModel,
          fallbackToMainModel: Boolean(initial.decisionModel.fallbackToMainModel),
          adjudicateDisagreements: Boolean(
            initial.decisionModel.adjudicateDisagreements,
          ),
          useVoiceHistory: Boolean(initial.decisionModel.useVoiceHistory),
        }
      : {
          enabled: false,
          provider: "",
          model: "",
          fallbackToMainModel: false,
          adjudicateDisagreements: false,
          useVoiceHistory: false,
        },
  );
  let enableHarper = $state<boolean>(initial?.enableHarper ?? true);
  let enableVale = $state<boolean>(initial?.enableVale ?? true);
  let groundWithLinters = $state<boolean>(initial?.groundWithLinters ?? false);
  let context = $state<string>(initial?.context ?? DEFAULT_CONTEXT);
  let languagetool = $state<LanguageToolConfig>(
    initial?.languagetool
      ? {
          enabled: Boolean(initial.languagetool.enabled),
          baseUrl: initial.languagetool.baseUrl || "http://localhost:8010",
        }
      : { enabled: false, baseUrl: "http://localhost:8010" },
  );
  let ltTestRunning = $state(false);
  let ltTestResult = $state<LanguageToolTestResult | null>(null);
  let ltTestRequestId = 0;
  let protectedSpans = $state<ProtectedSpansConfig>(
    initial?.protectedSpans
      ? {
          quotes: initial.protectedSpans.quotes,
          numbers: initial.protectedSpans.numbers,
          urlsAndEmails: initial.protectedSpans.urlsAndEmails,
          code: initial.protectedSpans.code,
          properNouns: initial.protectedSpans.properNouns,
        }
      : { ...DEFAULT_PROTECTED_SPANS },
  );
  let valeStatus = $state<ValeStatus | null>(null);
  let valeSyncRunning = $state(false);
  let valeSyncLines = $state<string[]>([]);
  let valeSyncMessage = $state<string | null>(null);
  let valeSyncOk = $state<boolean | null>(null);
  let theme = $state<Theme>(initial?.theme ?? "system");
  let chunkConcurrency = $state<number>(
    Math.min(4, Math.max(1, initial?.chunkConcurrency ?? 1)),
  );
  let feedbackLogEnabled = $state<boolean>(initial?.feedbackLogEnabled ?? false);
  let feedbackStatus = $state<FeedbackLogStatus | null>(null);
  let feedbackNotice = $state<string | null>(null);
  let resetNotice = $state<string | null>(null);
  let deletingFeedback = $state(false);
  let newDictionaryTerm = $state("");
  const themeOptions: { value: Theme; label: string }[] = [
    { value: "system", label: "System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];
  let valePath = $state<string | null>(initial?.valePath ?? null);
  let requestTimeoutSec = $state<number>(initial?.requestTimeoutSec ?? 120);

  let modelStates = $state<Record<number, ModelState>>({});
  let saveError = $state<string | null>(null);
  let saving = $state(false);
  let suggestionsOpen = $state(false);
  let modelInputEl = $state<HTMLInputElement | undefined>();
  let testRunning = $state(false);
  let testElapsedSec = $state(0);
  let testResult = $state<DecisionTestResult | null>(null);
  let testRequestId = 0;
  let testTimer: ReturnType<typeof setInterval> | undefined;

  function invalidateTest(): void {
    testRequestId += 1;
    testRunning = false;
    testResult = null;
    testElapsedSec = 0;
    if (testTimer !== undefined) {
      clearInterval(testTimer);
      testTimer = undefined;
    }
  }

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

  async function refreshFeedbackStatus(): Promise<void> {
    try {
      feedbackStatus = await getFeedbackLogStatus();
    } catch {
      feedbackStatus = null;
    }
  }

  async function refreshValeStatus(): Promise<void> {
    try {
      valeStatus = await getValeStatus(valePath);
    } catch {
      valeStatus = null;
    }
  }

  async function triggerValeSync(): Promise<void> {
    if (valeSyncRunning) {
      return;
    }
    valeSyncRunning = true;
    valeSyncLines = [];
    valeSyncMessage = null;
    valeSyncOk = null;
    let unlistenSync: UnlistenFn | undefined;
    try {
      unlistenSync = await listen<ValeSyncEvent>("vale:sync", (event) => {
        valeSyncLines = [...valeSyncLines, event.payload.line];
      });
    } catch {
      // Event listener unavailable outside Tauri webview.
    }
    try {
      const result = await runValeSync(valePath);
      valeStatus = result.status;
      valeSyncOk = result.ok;
      valeSyncMessage = result.message;
      if (valeSyncLines.length === 0 && result.output.trim().length > 0) {
        valeSyncLines = result.output.split("\n");
      }
      if (result.ok) {
        app.requestLint();
      }
    } catch (error) {
      valeSyncOk = false;
      valeSyncMessage = `Couldn't run vale sync: ${messageOf(error)}`;
    } finally {
      unlistenSync?.();
      valeSyncRunning = false;
    }
  }

  async function clearFeedbackLog(): Promise<void> {
    if (deletingFeedback) {
      return;
    }
    deletingFeedback = true;
    feedbackNotice = null;
    try {
      await deleteFeedbackLog();
      await refreshFeedbackStatus();
      feedbackNotice = "Feedback log deleted.";
    } catch (error) {
      feedbackNotice = `Couldn't delete feedback log: ${messageOf(error)}`;
    } finally {
      deletingFeedback = false;
    }
  }

  async function submitDictionaryTerm(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const term = newDictionaryTerm.trim();
    if (!term) {
      return;
    }
    await app.addToDictionary(term);
    newDictionaryTerm = "";
  }

  function resetProofreadingDefaults(): void {
    context = DEFAULT_CONTEXT;
    enableHarper = true;
    enableVale = true;
    groundWithLinters = false;
    protectedSpans = { ...DEFAULT_PROTECTED_SPANS };
    chunkConcurrency = 1;
    feedbackLogEnabled = false;
    saveError = null;
    resetNotice =
      "Proofreading options reset to defaults (providers and models kept). Click Save to apply.";
  }

  function resetAllDefaults(): void {
    invalidateTest();
    const freshProvider: DraftProvider = { ...DEFAULT_PROVIDER, key: nextKey++ };
    providers = [freshProvider];
    modelStates = {};
    target = { provider: DEFAULT_PROVIDER.id, model: "" };
    decision = {
      enabled: false,
      provider: DEFAULT_PROVIDER.id,
      model: "",
      fallbackToMainModel: false,
      adjudicateDisagreements: false,
      useVoiceHistory: false,
    };
    languagetool = { enabled: false, baseUrl: "http://localhost:8010" };
    ltTestResult = null;
    context = DEFAULT_CONTEXT;
    enableHarper = true;
    enableVale = true;
    groundWithLinters = false;
    protectedSpans = { ...DEFAULT_PROTECTED_SPANS };
    chunkConcurrency = 1;
    theme = "system";
    valePath = null;
    requestTimeoutSec = 120;
    feedbackLogEnabled = false;
    saveError = null;
    resetNotice = "All settings reset to factory defaults. Click Save to apply.";
    void loadModels(freshProvider);
  }

  function onTabKeydown(event: KeyboardEvent, index: number): void {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
      return;
    }
    event.preventDefault();
    const delta = event.key === "ArrowRight" ? 1 : -1;
    const nextIndex = (index + delta + TABS.length) % TABS.length;
    activeTab = TABS[nextIndex].id;
    const nextBtn = dialogEl?.querySelector<HTMLButtonElement>(
      `[data-settings-tab="${TABS[nextIndex].id}"]`,
    );
    nextBtn?.focus();
  }

  onMount(() => {
    previouslyFocused = document.activeElement as HTMLElement | null;
    dialogEl?.focus();
    for (const provider of providers) {
      void loadModels(provider);
    }
    void refreshFeedbackStatus();
    void refreshValeStatus();
    return () => {
      invalidateTest();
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

  const proofreadRow = $derived({
    provider: providers.find((item) => item.id === target.provider) ?? null,
    state: modelStateForProvider(target.provider),
  });

  const proofreadModels = $derived(modelOptionsFor(target.provider, target.model));

  const decisionRow = $derived({
    provider: providers.find((item) => item.id === decision.provider) ?? null,
    state: modelStateForProvider(decision.provider),
  });

  const decisionSuggestions = $derived(
    decisionModelSuggestions(decisionRow.state?.models ?? [], decision.model),
  );
  const testDisplay = $derived(testResult ? decisionTestText(testResult) : null);

  async function runDecisionTest(): Promise<void> {
    const provider = decisionRow.provider;
    const model = decision.model.trim();
    if (!decision.enabled || !provider || !model || testRunning) {
      return;
    }
    const requestId = ++testRequestId;
    testRunning = true;
    testResult = null;
    testElapsedSec = 0;
    testTimer = setInterval(() => {
      testElapsedSec += 1;
    }, 1000);
    try {
      const result = await testDecisionModel(
        {
          id: provider.id.trim() || "provider",
          baseUrl: provider.baseUrl.trim(),
          bearerToken: provider.bearerToken,
        },
        model,
        Math.max(requestTimeoutSec, 120),
      );
      if (requestId !== testRequestId) {
        return;
      }
      testResult = result;
    } catch (error) {
      if (requestId !== testRequestId) {
        return;
      }
      testResult = {
        ok: false,
        model: null,
        elapsedMs: null,
        explanation: messageOf(error),
        message: null,
      };
    } finally {
      if (requestId === testRequestId) {
        testRunning = false;
        if (testTimer !== undefined) {
          clearInterval(testTimer);
          testTimer = undefined;
        }
      }
    }
  }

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

  function chooseDecisionProvider(nextProviderId: string): void {
    const previous = decision.provider;
    invalidateTest();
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
    invalidateTest();
    provider.id = nextId;
    if (previous !== nextId) {
      if (target.provider === previous) {
        target.provider = nextId;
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
    invalidateTest();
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
    if (target.provider === provider.id) {
      target.provider = fallback;
      target.model = "";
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
  }

  function setProviderField(
    provider: DraftProvider,
    field: "id" | "baseUrl" | "bearerToken",
    value: string,
  ): void {
    invalidateTest();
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

  function chooseProofreadProvider(nextProviderId: string): void {
    const previous = target.provider;
    target.provider = nextProviderId;
    if (previous !== nextProviderId) {
      target.model = "";
    }
    const provider = providers.find((item) => item.id === nextProviderId);
    if (provider) {
      void loadModels(provider);
    }
  }

  async function runLanguageToolTest(): Promise<void> {
    const requestId = ++ltTestRequestId;
    ltTestRunning = true;
    ltTestResult = null;
    try {
      const result = await testLanguageTool(
        languagetool.baseUrl.trim(),
        Math.min(requestTimeoutSec, 15),
      );
      if (requestId !== ltTestRequestId) {
        return;
      }
      ltTestResult = result;
    } catch (error) {
      if (requestId !== ltTestRequestId) {
        return;
      }
      ltTestResult = {
        ok: false,
        software: null,
        ngramsActive: null,
        elapsedMs: null,
        explanation: "The LanguageTool test failed.",
        message: messageOf(error),
      };
    } finally {
      if (requestId === ltTestRequestId) {
        ltTestRunning = false;
      }
    }
  }

  async function save(): Promise<void> {
    saveError = null;
    const seen = new Set<string>();
    for (const provider of providers) {
      const id = provider.id.trim();
      if (!id) {
        saveError = "Give every provider a name.";
        activeTab = "models";
        return;
      }
      if (seen.has(id)) {
        saveError = `Provider name “${id}” is used more than once.`;
        activeTab = "models";
        return;
      }
      seen.add(id);
      const baseUrl = provider.baseUrl.trim();
      if (!baseUrl) {
        saveError = `Add a base URL for “${id}”.`;
        activeTab = "models";
        return;
      }
      if (!/^https?:\/\//.test(baseUrl)) {
        saveError = `The base URL for “${id}” must start with http:// or https://.`;
        activeTab = "models";
        return;
      }
    }
    target.provider = target.provider.trim();
    if (!seen.has(target.provider)) {
      target.provider = providers[0]?.id.trim() ?? "";
      target.model = "";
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
      provider: target.provider,
      model: target.model,
      decisionModel: {
        enabled: decision.enabled,
        provider: decision.provider,
        model: decision.model.trim(),
        fallbackToMainModel: Boolean(decision.fallbackToMainModel),
        adjudicateDisagreements: Boolean(decision.adjudicateDisagreements),
        useVoiceHistory: Boolean(decision.useVoiceHistory),
      },
      languagetool: {
        enabled: languagetool.enabled,
        baseUrl: languagetool.baseUrl.trim() || "http://localhost:8010",
      },
      theme,
      valePath,
      requestTimeoutSec,
      chunkConcurrency: Math.min(4, Math.max(1, Math.round(chunkConcurrency))),
      context: context.slice(0, 500),
      enableHarper,
      enableVale,
      groundWithLinters,
      protectedSpans: {
        quotes: protectedSpans.quotes,
        numbers: protectedSpans.numbers,
        urlsAndEmails: protectedSpans.urlsAndEmails,
        code: protectedSpans.code,
        properNouns: protectedSpans.properNouns,
      },
      feedbackLogEnabled,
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

    <div class="tab-bar" role="tablist" aria-label="Settings sections">
      {#each TABS as tab, index (tab.id)}
        <button
          type="button"
          role="tab"
          class="tab {activeTab === tab.id ? 'active' : ''}"
          data-settings-tab={tab.id}
          aria-selected={activeTab === tab.id}
          tabindex={activeTab === tab.id ? 0 : -1}
          onclick={() => (activeTab = tab.id)}
          onkeydown={(event) => onTabKeydown(event, index)}
        >
          {tab.label}
        </button>
      {/each}
    </div>

    <div class="dialog-body" role="tabpanel">
      {#if activeTab === "models"}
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
          <div>
            <button type="button" class="ghost" onclick={addProvider}>Add provider</button>
          </div>
        </section>

        <section class="section">
          <h3>Proofreading model</h3>
          <div class="model-row">
            <label>
              <span>Provider</span>
              <select
                value={target.provider}
                onchange={(event) =>
                  chooseProofreadProvider(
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
                  value={target.model}
                  title={target.model}
                  onchange={(event) =>
                    (target.model = (event.currentTarget as HTMLSelectElement).value)}
                >
                  <option value="">Select a model</option>
                  {#each proofreadModels as model (model)}
                    <option value={model}>{model}</option>
                  {/each}
                </select>
                <button
                  type="button"
                  class="ghost refresh"
                  disabled={!proofreadRow.provider ||
                    !proofreadRow.provider.baseUrl.trim() ||
                    proofreadRow.state?.status === "loading"}
                  onclick={() =>
                    proofreadRow.provider && loadModels(proofreadRow.provider, true)}
                >
                  {proofreadRow.state?.status === "loading" ? "Loading…" : "Refresh"}
                </button>
              </div>
            </label>
            {#if proofreadRow.state?.status === "error"}
              <div class="field-note error-note">
                <span>Couldn't load models. Check the base URL and try refreshing.</span>
                <details class="error-details">
                  <summary>Details</summary>
                  <span>{proofreadRow.state.error}</span>
                </details>
              </div>
            {:else if proofreadRow.state?.status === "ready" && proofreadRow.state.models.length === 0}
              <p class="field-note">The server returned no models.</p>
            {:else if !proofreadRow.provider}
              <p class="field-note">Choose a provider for proofreading.</p>
            {/if}
          </div>
          <div class="concurrency-row">
            <label class="concurrency-field">
              <span>Chunk concurrency</span>
              <select
                id="chunk-concurrency"
                value={String(chunkConcurrency)}
                onchange={(event) => {
                  const parsed = Number.parseInt(
                    (event.currentTarget as HTMLSelectElement).value,
                    10,
                  );
                  chunkConcurrency = Number.isFinite(parsed)
                    ? Math.min(4, Math.max(1, parsed))
                    : 1;
                }}
              >
                <option value="1">1 (default, single-slot / NPU)</option>
                <option value="2">2 parallel chunks</option>
                <option value="3">3 parallel chunks</option>
                <option value="4">4 parallel chunks</option>
              </select>
            </label>
            <p class="field-note">
              Keep at 1 for single-slot servers like FastFlowLM; raise to 2–4 on multi-slot llama.cpp or vLLM servers.
            </p>
          </div>
        </section>

        <section class="section">
          <h3>Decision model</h3>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={decision.enabled}
              onchange={(event) => {
                decision.enabled = (event.currentTarget as HTMLInputElement).checked;
                suggestionsOpen = false;
                invalidateTest();
              }}
            />
            <span>Check whether revised sentences change your meaning</span>
          </label>
          <p class="section-note">
            Uses the selected provider's /v1/systemone endpoint after Pass 1. Edits flagged as changing meaning start rejected.
          </p>
          <div class="model-row decision-row">
            <span class="model-label">Decision</span>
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
                <div class="combo">
                  <input
                    id="decision-model"
                    bind:this={modelInputEl}
                    type="text"
                    role="combobox"
                    aria-autocomplete="list"
                    aria-expanded={suggestionsOpen && decision.enabled}
                    aria-controls="decision-model-suggestions"
                    value={decision.model}
                    disabled={!decision.enabled}
                    placeholder="Type or choose a model"
                    title={decision.model}
                    autocomplete="off"
                    spellcheck="false"
                    oninput={(event) => {
                      decision.model = (event.currentTarget as HTMLInputElement).value;
                      invalidateTest();
                      suggestionsOpen = true;
                    }}
                    onfocus={() => (suggestionsOpen = true)}
                    onblur={(event) => {
                      const next = event.relatedTarget as Node | null;
                      if (!event.currentTarget.parentElement?.contains(next)) {
                        suggestionsOpen = false;
                      }
                    }}
                    onkeydown={(event) => {
                      if (event.key === "Escape" && suggestionsOpen) {
                        event.stopPropagation();
                        suggestionsOpen = false;
                      }
                    }}
                  />
                  <button
                    type="button"
                    class="combo-toggle"
                    tabindex="-1"
                    aria-label="Show model suggestions"
                    disabled={!decision.enabled ||
                      (decisionRow.state?.models.length ?? 0) === 0}
                    onclick={() => {
                      suggestionsOpen = !suggestionsOpen;
                      modelInputEl?.focus();
                    }}
                  >
                    <svg
                      viewBox="0 0 24 24"
                      width="12"
                      height="12"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="2"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      aria-hidden="true"
                    >
                      <path d="M6 9l6 6 6-6" />
                    </svg>
                  </button>
                  {#if suggestionsOpen && decision.enabled}
                    <ul
                      id="decision-model-suggestions"
                      class="suggestions"
                      role="listbox"
                      aria-label="Model suggestions"
                    >
                      {#each decisionSuggestions as suggestion (suggestion)}
                        <li>
                          <button
                            type="button"
                            role="option"
                            aria-selected={decision.model === suggestion}
                            onclick={() => {
                              decision.model = suggestion;
                              invalidateTest();
                              suggestionsOpen = false;
                              modelInputEl?.focus();
                            }}
                          >
                            {suggestion}
                          </button>
                        </li>
                      {:else}
                        <li class="empty">No suggestions — type the model name.</li>
                      {/each}
                    </ul>
                  {/if}
                </div>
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
                <button
                  type="button"
                  class="ghost test"
                  disabled={!decision.enabled ||
                    !decisionRow.provider ||
                    !decisionRow.provider.baseUrl.trim() ||
                    !decision.model.trim() ||
                    testRunning}
                  onclick={() => void runDecisionTest()}
                >
                  {testRunning ? "Testing…" : "Test"}
                </button>
              </div>
            </label>
            {#if decision.enabled}
              {#if !decision.model.trim() && !decision.fallbackToMainModel}
                <p class="field-note">
                  Enter a model name to run the check, or enable the proofreading-model fallback below.
                </p>
              {/if}
              {#if testRunning}
                <p class="field-note test-progress" role="status">
                  Testing {decision.model.trim()}…{testElapsedSec > 0
                    ? ` ${testElapsedSec} s elapsed`
                    : ""}
                  <span class="test-hint">The first load can take a couple of minutes.</span>
                </p>
              {:else if testDisplay}
                <div class="field-note test-result {testDisplay.ok ? 'ok' : 'error'}" role="status">
                  <span>{testDisplay.headline}</span>
                  {#if testDisplay.detail}
                    <span class="server-message">Server said: {testDisplay.detail}</span>
                  {/if}
                </div>
              {/if}
              {#if decisionRow.state?.status === "error"}
                <div class="field-note error-note">
                  <span>Couldn't load models. Check the base URL and try refreshing.</span>
                  <details class="error-details">
                    <summary>Details</summary>
                    <span>{decisionRow.state.error}</span>
                  </details>
                </div>
              {:else if decisionRow.state?.status === "ready" && decisionRow.state.models.length === 0}
                <p class="field-note">The server returned no models. Type the decision model name to test it.</p>
              {:else if !decisionRow.provider}
                <p class="field-note">Choose a provider for the decision model.</p>
              {/if}
            {/if}
          </div>
          <label class="toggle-row {!decision.enabled ? 'disabled' : ''}">
            <input
              type="checkbox"
              checked={Boolean(decision.adjudicateDisagreements)}
              disabled={!decision.enabled}
              onchange={(event) => {
                decision.adjudicateDisagreements = (
                  event.currentTarget as HTMLInputElement
                ).checked;
              }}
            />
            <span>Adjudicate linter disagreements (surface one-click alternatives when a linter and the model disagree)</span>
          </label>
          <label class="toggle-row {!decision.enabled ? 'disabled' : ''}">
            <input
              type="checkbox"
              checked={Boolean(decision.useVoiceHistory)}
              disabled={!decision.enabled}
              onchange={(event) => {
                decision.useVoiceHistory = (
                  event.currentTarget as HTMLInputElement
                ).checked;
              }}
            />
            <span>
              Use past feedback to personalise decision checks{#if feedbackStatus !== null}
                {" "}({feedbackStatus.count} logged; works best after ~300 decisions){/if}
            </span>
          </label>
          <label class="toggle-row {!decision.enabled ? 'disabled' : ''}">
            <input
              type="checkbox"
              checked={Boolean(decision.fallbackToMainModel)}
              disabled={!decision.enabled}
              onchange={(event) => {
                decision.fallbackToMainModel = (
                  event.currentTarget as HTMLInputElement
                ).checked;
              }}
            />
            <span>Fall back to proofreading model for large rewrites when no System One server is set</span>
          </label>
        </section>
      {:else if activeTab === "linters"}
        <section class="section">
          <h3>Local linters</h3>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={enableHarper}
              onchange={(event) =>
                (enableHarper = (event.currentTarget as HTMLInputElement).checked)}
            />
            <span>Use Harper (built-in UK English grammar and spelling)</span>
          </label>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={enableVale}
              onchange={(event) =>
                (enableVale = (event.currentTarget as HTMLInputElement).checked)}
            />
            <span>Use Vale (optional style rules)</span>
          </label>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={groundWithLinters}
              onchange={(event) =>
                (groundWithLinters = (
                  event.currentTarget as HTMLInputElement
                ).checked)}
            />
            <span>Use linter results to guide the rewrite</span>
          </label>
          <p class="section-note">
            Keep rewrite grounding off for best accuracy — linters still underline the input, verify the draft after Pass 1, and feed disagreement adjudication.
          </p>
        </section>

        <section class="section">
          <h3>LanguageTool (self-hosted)</h3>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={languagetool.enabled}
              onchange={(event) => {
                languagetool.enabled = (
                  event.currentTarget as HTMLInputElement
                ).checked;
                ltTestResult = null;
              }}
            />
            <span>Use a local LanguageTool server</span>
          </label>
          <p class="section-note">
            Checks en-GB locally for underlines, verification, and disagreement adjudication. Never injected into the rewrite prompt; public cloud URLs are blocked.
          </p>
          <div class="lt-row">
            <label class="model-field">
              <span>Server URL</span>
              <div class="model-picker">
                <input
                  id="languagetool-url"
                  type="text"
                  value={languagetool.baseUrl}
                  disabled={!languagetool.enabled}
                  placeholder="http://localhost:8010"
                  autocomplete="off"
                  spellcheck="false"
                  oninput={(event) => {
                    languagetool.baseUrl = (
                      event.currentTarget as HTMLInputElement
                    ).value;
                    ltTestResult = null;
                  }}
                />
                <button
                  type="button"
                  class="ghost test"
                  disabled={!languagetool.enabled ||
                    !languagetool.baseUrl.trim() ||
                    ltTestRunning}
                  onclick={() => void runLanguageToolTest()}
                >
                  {ltTestRunning ? "Testing…" : "Test"}
                </button>
              </div>
            </label>
            {#if languagetool.enabled && ltTestResult}
              <div
                class="field-note test-result {ltTestResult.ok ? 'ok' : 'error'}"
                role="status"
              >
                {#if ltTestResult.ok}
                  <span>
                    {ltTestResult.software ?? "LanguageTool"}{ltTestResult.ngramsActive === true
                      ? " (n-grams active)"
                      : ltTestResult.ngramsActive === false
                        ? " (no n-grams)"
                        : ""} answered in {formatDecisionDuration(
                      ltTestResult.elapsedMs ?? 0,
                    )}.
                  </span>
                {:else}
                  <span>
                    {ltTestResult.explanation ?? "Couldn't reach LanguageTool."}
                  </span>
                  {#if ltTestResult.message}
                    <span class="server-message">{ltTestResult.message}</span>
                  {/if}
                {/if}
              </div>
            {/if}
          </div>
        </section>

        <section class="section">
          <h3>Vale styles</h3>
          <p class="section-note">
            Loaded from ~/.config/proofread/vale/styles/. Run <code>vale sync</code> after adding packages to default-uk.ini.
          </p>
          <div class="vale-row">
            {#if valeStatus === null}
              <span class="feedback-count">Checking Vale styles…</span>
            {:else if valeStatus.activeStyles.length === 0}
              <span class="feedback-count">No styles found in ~/.config/proofread/vale/styles/.</span>
            {:else}
              <div class="dict-chips" role="list" aria-label="Active Vale styles">
                {#each valeStatus.activeStyles as styleName (styleName)}
                  <span class="style-chip" role="listitem">{styleName}</span>
                {/each}
              </div>
            {/if}
            <button
              type="button"
              class="ghost"
              id="vale-sync-button"
              disabled={valeSyncRunning || !valeStatus?.binaryPath}
              onclick={() => void triggerValeSync()}
            >
              {valeSyncRunning ? "Syncing…" : "Run vale sync"}
            </button>
          </div>
          {#if valeStatus && !valeStatus.binaryPath}
            <p class="field-note">
              Vale isn't installed on this machine, so only Harper is checking your text.
            </p>
          {/if}
          {#if valeSyncMessage}
            <p
              class="field-note {valeSyncOk === false ? 'error-note' : ''}"
              role="status"
            >
              {valeSyncMessage}
            </p>
          {/if}
          {#if valeSyncLines.length > 0}
            <pre class="sync-log" aria-live="polite">{valeSyncLines.join("\n")}</pre>
          {/if}
        </section>
      {:else if activeTab === "writing"}
        <section class="section">
          <h3>Protected spans</h3>
          <p class="section-note">
            Edits touching enabled spans start rejected with a Protected tag. Turn off direct quotations when copy-editing fiction dialogue.
          </p>
          <div class="protected-grid">
            <label class="toggle-row">
              <input
                type="checkbox"
                checked={protectedSpans.quotes}
                onchange={(event) =>
                  (protectedSpans.quotes = (
                    event.currentTarget as HTMLInputElement
                  ).checked)}
              />
              <span>Direct quotations</span>
            </label>
            <label class="toggle-row">
              <input
                type="checkbox"
                checked={protectedSpans.numbers}
                onchange={(event) =>
                  (protectedSpans.numbers = (
                    event.currentTarget as HTMLInputElement
                  ).checked)}
              />
              <span>Numbers, dates and units</span>
            </label>
            <label class="toggle-row">
              <input
                type="checkbox"
                checked={protectedSpans.urlsAndEmails}
                onchange={(event) =>
                  (protectedSpans.urlsAndEmails = (
                    event.currentTarget as HTMLInputElement
                  ).checked)}
              />
              <span>URLs and email addresses</span>
            </label>
            <label class="toggle-row">
              <input
                type="checkbox"
                checked={protectedSpans.code}
                onchange={(event) =>
                  (protectedSpans.code = (
                    event.currentTarget as HTMLInputElement
                  ).checked)}
              />
              <span>Code blocks and inline code</span>
            </label>
            <label class="toggle-row">
              <input
                type="checkbox"
                checked={protectedSpans.properNouns}
                onchange={(event) =>
                  (protectedSpans.properNouns = (
                    event.currentTarget as HTMLInputElement
                  ).checked)}
              />
              <span>Proper nouns and diacritics</span>
            </label>
          </div>
        </section>

        <section class="section">
          <h3>Personal dictionary</h3>
          <p class="section-note">
            Stored one term per line in ~/.config/proofread/dictionary.txt and merged into Harper and LanguageTool immediately.
          </p>
          <form class="dict-form" onsubmit={(event) => void submitDictionaryTerm(event)}>
            <input
              type="text"
              value={newDictionaryTerm}
              placeholder="Add a word or proper noun…"
              autocomplete="off"
              oninput={(event) =>
                (newDictionaryTerm = (event.currentTarget as HTMLInputElement).value)}
            />
            <button
              type="submit"
              class="ghost"
              disabled={!newDictionaryTerm.trim()}
            >
              Add
            </button>
          </form>
          {#if app.dictionary.length === 0}
            <p class="field-note">No personal dictionary words yet.</p>
          {:else}
            <div class="dict-chips" role="list" aria-label="Personal dictionary words">
              {#each app.dictionary as term (term)}
                <span class="dict-chip" role="listitem">
                  <span>{term}</span>
                  <button
                    type="button"
                    class="chip-remove"
                    aria-label={`Remove ${term} from dictionary`}
                    title={`Remove ${term}`}
                    onclick={() => void app.removeFromDictionary(term)}
                  >
                    ×
                  </button>
                </span>
              {/each}
            </div>
          {/if}
        </section>

        <section class="section">
          <h3>Feedback log</h3>
          <label class="toggle-row">
            <input
              type="checkbox"
              checked={feedbackLogEnabled}
              onchange={(event) => {
                feedbackLogEnabled = (event.currentTarget as HTMLInputElement).checked;
                feedbackNotice = null;
              }}
            />
            <span>Log accept, reject and undo decisions locally</span>
          </label>
          <p class="section-note">
            Off by default. Stores edited sentence pairs, categories, guard flags, your action and model metadata in ~/.config/proofread/feedback.jsonl (never full documents, never sent anywhere).
          </p>
          <div class="feedback-row">
            <span class="feedback-count">
              {#if feedbackStatus === null}
                Checking feedback log…
              {:else if feedbackStatus.count === 0}
                No entries stored.
              {:else if feedbackStatus.count === 1}
                1 entry stored.
              {:else}
                {feedbackStatus.count} entries stored.
              {/if}
            </span>
            <button
              type="button"
              class="ghost danger-ghost"
              disabled={deletingFeedback || !feedbackStatus || feedbackStatus.count === 0}
              onclick={() => void clearFeedbackLog()}
            >
              {deletingFeedback ? "Deleting…" : "Delete feedback log"}
            </button>
          </div>
          {#if feedbackNotice}
            <p class="field-note" role="status">{feedbackNotice}</p>
          {/if}
        </section>
      {:else}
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

        <section class="section">
          <h3>Keyboard shortcuts</h3>
          <div class="shortcuts">
            <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Enter</kbd><span>Proofread</span></div>
            <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd><span>Paste and proofread</span></div>
            <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd><span>Copy corrected text</span></div>
            <div class="shortcut"><kbd>Ctrl</kbd>+<kbd>,</kbd><span>Open settings</span></div>
            <div class="shortcut"><kbd>Esc</kbd><span>Close popovers and dialogs</span></div>
          </div>
        </section>

        <section class="section">
          <h3>Defaults</h3>
          <p class="section-note">
            Changes take effect when you click Save; click Cancel to discard.
          </p>
          <div class="reset-actions">
            <button
              type="button"
              class="ghost"
              id="reset-options-button"
              onclick={resetProofreadingDefaults}
            >
              Reset proofreading options
            </button>
            <button
              type="button"
              class="ghost danger-ghost"
              id="reset-all-button"
              onclick={resetAllDefaults}
            >
              Reset all settings
            </button>
          </div>
          {#if resetNotice}
            <p class="field-note" role="status">{resetNotice}</p>
          {/if}
        </section>
      {/if}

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
    height: min(620px, 86vh);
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
    padding: 12px 18px;
    flex-shrink: 0;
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

  .tab-bar {
    display: flex;
    align-items: stretch;
    gap: 18px;
    padding: 0 18px;
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
  }

  .tab {
    position: relative;
    height: 34px;
    padding: 0;
    border: none;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
  }

  .tab:hover {
    color: var(--text);
  }

  .tab.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }

  .dialog-body {
    flex: 1;
    min-height: 0;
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

  .toggle-row.disabled {
    opacity: 0.5;
    cursor: default;
  }

  .dict-form {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .dict-form input {
    flex: 1;
    min-width: 0;
  }

  .dict-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dict-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 6px 0 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg-raised);
    color: var(--text);
    font-size: 12px;
  }

  .chip-remove {
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
  }

  .chip-remove:hover {
    background: var(--bg);
    color: var(--danger);
  }

  .feedback-row,
  .vale-row,
  .reset-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 10px;
  }

  .feedback-row,
  .vale-row {
    justify-content: space-between;
  }

  .protected-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 8px 16px;
  }

  .style-chip {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg-raised);
    color: var(--text);
    font-size: 12px;
  }

  .sync-log {
    margin: 0;
    padding: 8px 10px;
    max-height: 120px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-input);
    color: var(--text-muted);
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 11.5px;
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .feedback-count {
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .ghost.danger-ghost:hover:not(:disabled) {
    border-color: var(--danger);
    color: var(--danger);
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
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 2fr) minmax(0, 1.25fr) auto;
    gap: 0.75rem;
    align-items: end;
    padding: 10px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg-raised);
  }

  .lt-row {
    display: flex;
    flex-direction: column;
    gap: 8px;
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

  .model-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr);
    gap: 8px;
    align-items: end;
  }

  .decision-row {
    grid-template-columns: 76px minmax(0, 1fr) minmax(0, 2fr);
  }

  .model-label {
    font-size: 14px;
    padding-bottom: 6px;
  }

  .model-picker {
    display: flex;
    gap: 6px;
    align-items: stretch;
  }

  .model-field {
    min-width: 0;
  }

  .combo {
    position: relative;
    flex: 1;
    min-width: 0;
  }

  .combo input {
    padding-right: 26px;
  }

  .combo-toggle {
    position: absolute;
    top: 1px;
    right: 1px;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border: none;
    background: transparent;
    color: var(--text-muted);
    border-radius: 4px;
    cursor: pointer;
    padding: 0;
  }

  .combo-toggle:hover:not(:disabled) {
    color: var(--text);
  }

  .combo-toggle:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .suggestions {
    position: absolute;
    top: calc(100% + 2px);
    left: 0;
    right: 0;
    z-index: 5;
    margin: 0;
    padding: 4px;
    list-style: none;
    max-height: 180px;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    box-shadow: 0 8px 20px rgba(0, 0, 0, 0.3);
  }

  .suggestions button {
    display: block;
    width: 100%;
    padding: 5px 8px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }

  .suggestions button:hover,
  .suggestions button[aria-selected="true"] {
    background: var(--selection);
  }

  .suggestions .empty {
    padding: 5px 8px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .field-note {
    grid-column: 1 / -1;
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

  .test-progress,
  .test-result {
    display: flex;
    flex-direction: column;
    gap: 3px;
    white-space: pre-wrap;
  }

  .test-hint,
  .server-message {
    color: var(--text-muted);
  }

  .test-result.ok {
    color: var(--text);
  }

  .test-result.error {
    color: var(--danger);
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

  .refresh,
  .test {
    flex-shrink: 0;
  }

  .test {
    min-width: 52px;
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

  .concurrency-row {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 8px;
  }

  .concurrency-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-width: 280px;
  }

  .concurrency-field span {
    font-size: 12px;
    color: var(--text-muted);
  }

  @media (max-width: 620px) {
    .provider {
      grid-template-columns: 1fr;
    }

    .model-row,
    .decision-row {
      grid-template-columns: 1fr;
    }

    .field-note {
      grid-column: auto;
    }
  }
</style>
