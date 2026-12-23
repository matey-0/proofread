<script lang="ts">
  import { app } from "$lib/stores/app.svelte";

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
</script>

<footer class="status-bar" aria-label="Status">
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
  <button
    type="button"
    class="item health-item"
    onclick={() => void app.checkEndpointHealth()}
    title={healthTitle}
  >
    <span class="label">Endpoint</span>
    <span
      class="health-dot {app.endpointHealth}"
      role="img"
      aria-label={healthTitle}
    ></span>
  </button>
</footer>

<style>
  .status-bar {
    display: flex;
    align-items: center;
    gap: 18px;
    height: 28px;
    padding: 0 16px;
    border-top: 1px solid var(--border);
    background: var(--bg);
    color: var(--text-muted);
    font-size: 12px;
    flex-shrink: 0;
    overflow: hidden;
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

  .health-item {
    margin-left: auto;
    border: none;
    padding: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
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
