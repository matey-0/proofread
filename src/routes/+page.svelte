<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import CorrectionsTab from "../components/CorrectionsTab.svelte";
  import InputPane from "../components/InputPane.svelte";
  import OutputPane from "../components/OutputPane.svelte";
  import SettingsDialog from "../components/SettingsDialog.svelte";
  import StatusBar from "../components/StatusBar.svelte";
  import TopBar from "../components/TopBar.svelte";
  import { app } from "$lib/stores/app.svelte";
  import type { LlmEvent } from "$lib/types";

  let unlisten: UnlistenFn | undefined;
  let disposed = false;

  function onKeydown(event: KeyboardEvent): void {
    if (event.isComposing) {
      return;
    }
    if (
      event.ctrlKey &&
      !event.altKey &&
      !event.metaKey &&
      !event.repeat &&
      (event.key === "," || event.code === "Comma")
    ) {
      event.preventDefault();
      if (!app.settingsOpen) {
        app.openSettings();
      }
      return;
    }
    if (app.settingsOpen) {
      return;
    }
    if (event.key === "Escape" && app.presetPopoverOpen) {
      event.preventDefault();
      app.closePresetPopover();
      return;
    }
    if (event.ctrlKey && event.key === "Enter" && !event.repeat) {
      event.preventDefault();
      void app.runProofread();
    }
  }

  onMount(() => {
    window.addEventListener("keydown", onKeydown);
    void listen<LlmEvent>("llm:event", (event) => {
      app.handleLlmEvent(event.payload);
    }).then((stop) => {
      if (disposed) {
        stop();
      } else {
        unlisten = stop;
      }
    });
  });

  onDestroy(() => {
    disposed = true;
    window.removeEventListener("keydown", onKeydown);
    unlisten?.();
  });
</script>

<main class="workspace">
  <TopBar />

  {#if app.error}
    <p class="error" role="alert">{app.error}</p>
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
      <div class="output-stack">
        <div class="output-view">
          <OutputPane />
        </div>
        <CorrectionsTab />
      </div>
    </section>
  </div>

  <StatusBar />
</main>

{#if app.settingsOpen}
  <SettingsDialog />
{/if}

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
    flex-shrink: 0;
    white-space: pre-wrap;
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

  .output-stack {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .output-view {
    flex: 1 1 auto;
    min-height: 0;
    overflow: hidden;
  }

  .divider {
    background: var(--border);
  }
</style>
