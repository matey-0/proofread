<script lang="ts">
  import InputPane from "../components/InputPane.svelte";
  import OutputPane from "../components/OutputPane.svelte";
  import StatusBar from "../components/StatusBar.svelte";
  import { app } from "$lib/stores/app.svelte";
</script>

<main class="workspace">
  {#if app.error}
    <p class="error" role="alert">Couldn't load settings: {app.error}</p>
  {/if}

  {#if app.valeNotice}
    <div class="notice" role="status">
      <span>{app.valeNotice}</span>
      <button type="button" class="dismiss" onclick={() => app.dismissValeNotice()}>
        Dismiss
      </button>
    </div>
  {/if}

  <div class="panes">
    <section class="pane input-pane" aria-label="Input">
      <InputPane />
    </section>
    <div class="divider" aria-hidden="true"></div>
    <section class="pane output-pane" aria-label="Output">
      <OutputPane />
    </section>
  </div>

  <StatusBar />
</main>

<style>
  .workspace {
    height: 100vh;
    display: flex;
    flex-direction: column;
    background: var(--bg);
  }

  .error {
    margin: 0;
    padding: 8px 16px;
    font-size: 13px;
    color: var(--danger);
    background: var(--bg-raised);
    border-bottom: 1px solid var(--border);
  }

  .notice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 7px 16px;
    font-size: 13px;
    color: var(--text-muted);
    background: var(--bg-raised);
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
  }

  .dismiss {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    flex-shrink: 0;
  }

  .dismiss:hover {
    text-decoration: underline;
  }

  .dismiss:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: 2px;
  }

  .panes {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 1px minmax(0, 1fr);
  }

  .pane {
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  .input-pane {
    background: var(--bg-input);
  }

  .output-pane {
    background: var(--bg-output);
  }

  .divider {
    background: var(--border);
  }
</style>
