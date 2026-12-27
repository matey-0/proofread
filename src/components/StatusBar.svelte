<script lang="ts">
  import { decisionStatusLabel, decisionStatusTitle } from "$lib/decision";
  import { app } from "$lib/stores/app.svelte";

  const decisionLabel = $derived(decisionStatusLabel(app.decisionStatus));
  const decisionTitle = $derived(decisionStatusTitle(app.decisionStatus));

  const modelLabel = $derived(
    app.settings?.activeMode === "basic"
      ? "Linters only"
      : app.activeModeConfig?.model?.trim()
        ? app.activeModeConfig.model
        : "No model selected",
  );
  const healthTitle = $derived.by(() => {
    if (app.settings?.activeMode === "basic") {
      return "No endpoint in Basic mode";
    }
    const baseUrl = app.activeProvider?.baseUrl.trim();
    const suffix = baseUrl ? ` (${baseUrl})` : "";
    if (!app.activeProvider) {
      return "No endpoint configured";
    }
    switch (app.endpointHealth) {
      case "ok":
        return `Endpoint reachable${suffix} — click to recheck`;
      case "checking":
        return `Checking endpoint${suffix}…`;
      case "error":
        return `Endpoint unreachable${suffix} — click to recheck`;
      default:
        return `Endpoint health unknown${suffix} — click to recheck`;
    }
  });
  const healthLabel = $derived.by(() => {
    if (app.settings?.activeMode === "basic") {
      return "Unused";
    }
    if (!app.activeProvider) {
      return "None";
    }
    switch (app.endpointHealth) {
      case "ok":
        return "Up";
      case "checking":
        return "Checking…";
      case "error":
        return "Down";
      default:
        return "Unknown";
    }
  });
</script>

<footer class="status-bar" aria-label="Status">
  <div class="status-group">
    <span class="item">
      <span class="label">Harper</span>
      <span class="count">{app.harperCount}</span>
    </span>
    <span class="item">
      <span class="label">Vale</span>
      <span class="count">{app.valeCount}</span>
    </span>
    <span class="item">
      <span class="label">Model</span>
      <span class="value">{modelLabel}</span>
    </span>
    {#if app.output.status === "done" && app.output.firstTokenMs !== null && app.output.totalMs !== null}
      <span class="item">
        <span class="label">Latency</span>
        <span class="count">{app.output.firstTokenMs} ms first · {app.output.totalMs} ms total</span>
      </span>
    {/if}
    <span
      class="item decision-item {app.decisionStatus.state === 'failed' ? 'failed' : ''}"
      title={decisionTitle}
    >
      <span class="label">Decision</span>
      <span class="value" role="status">{decisionLabel}</span>
    </span>
  </div>
  <div class="status-group status-end">
    <button
      type="button"
      class="item health-item"
      onclick={() => void app.checkEndpointHealth()}
      title={healthTitle}
    >
      <span class="label">Endpoint</span>
      <span class="health-dot {app.endpointHealth}" aria-hidden="true"></span>
      <span class="health-label" role="status">{healthLabel}</span>
    </button>
  </div>
</footer>

<style>
  .status-bar {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    align-items: center;
    column-gap: 16px;
    height: 28px;
    padding: 0 16px;
    border-top: 1px solid var(--border);
    background: var(--bg);
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
  }

  .status-group {
    display: flex;
    align-items: center;
    gap: 18px;
    min-width: 0;
    overflow: hidden;
  }

  .status-end {
    justify-content: flex-end;
  }

  .item {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    white-space: nowrap;
  }

  .count,
  .value {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .value {
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 320px;
  }

  .decision-item .value {
    max-width: 280px;
  }

  .decision-item.failed .value {
    color: var(--danger);
  }

  .health-item {
    align-items: center;
    border: none;
    padding: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .health-label {
    color: var(--text-muted);
  }

  .health-item:hover .label {
    color: var(--text);
  }

  .health-item:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: 3px;
  }

  .health-dot {
    align-self: center;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-faint);
  }

  .health-dot.ok {
    background: var(--diff-add);
  }

  .health-dot.error {
    background: var(--danger);
  }

  .health-dot.checking {
    background: var(--lint-grammar);
  }
</style>
