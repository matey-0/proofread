<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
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
  }

  .item {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
  }

  .count {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
</style>
