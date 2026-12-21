<script lang="ts">
  import { app } from "$lib/stores/app.svelte";

  const modelLabel = $derived(
    app.settings?.activeMode === "basic"
      ? "Linters only"
      : app.activeModeConfig?.model?.trim()
        ? app.activeModeConfig.model
        : "No model selected",
  );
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
</style>
