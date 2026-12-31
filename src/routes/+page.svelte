<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import AnalysisPanel from "../components/AnalysisPanel.svelte";
  import InputPane from "../components/InputPane.svelte";
  import LeftHeader from "../components/LeftHeader.svelte";
  import OutputPane from "../components/OutputPane.svelte";
  import RightHeader from "../components/RightHeader.svelte";
  import SettingsDialog from "../components/SettingsDialog.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { loadDeskLayout, saveDeskLayout } from "$lib/layout";
  import {
    MAX_SPLIT,
    MIN_SPLIT,
    snapSplit,
  } from "$lib/split";
  import type { LlmEvent } from "$lib/types";

  let unlisten: UnlistenFn | undefined;
  let disposed = false;

  const initialLayout = loadDeskLayout();
  let split = $state(initialLayout.split);
  let analysisHeightPct = $state(initialLayout.analysisHeightPct);
  let analysisCollapsed = $state(initialLayout.analysisCollapsed);

  function persistLayout(): void {
    saveDeskLayout({ split, analysisHeightPct, analysisCollapsed });
  }

  function updateSplit(next: number): void {
    split = next;
    persistLayout();
  }

  const workspaceStyle = $derived(
    `grid-template-columns: minmax(0, ${split}fr) 5px minmax(0, ${100 - split}fr)`,
  );

  function onDividerKeydown(event: KeyboardEvent): void {
    const step = event.shiftKey ? 10 : 2;
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      updateSplit(snapSplit(split - step));
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      updateSplit(snapSplit(split + step));
    } else if (event.key === "Home") {
      event.preventDefault();
      updateSplit(MIN_SPLIT);
    } else if (event.key === "End") {
      event.preventDefault();
      updateSplit(MAX_SPLIT);
    }
  }

  function onDividerPointerDown(event: PointerEvent): void {
    const divider = event.currentTarget as HTMLElement;
    const workspace = divider.parentElement;
    if (!workspace) {
      return;
    }
    event.preventDefault();
    divider.setPointerCapture(event.pointerId);
    const rect = workspace.getBoundingClientRect();
    const move = (pointerEvent: PointerEvent) => {
      const percent = ((pointerEvent.clientX - rect.left) / rect.width) * 100;
      split = snapSplit(percent);
    };
    const stop = () => {
      divider.removeEventListener("pointermove", move);
      divider.removeEventListener("pointerup", stop);
      divider.removeEventListener("pointercancel", stop);
      persistLayout();
    };
    divider.addEventListener("pointermove", move);
    divider.addEventListener("pointerup", stop);
    divider.addEventListener("pointercancel", stop);
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.isComposing) {
      return;
    }
    const key = event.key.toLowerCase();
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
    if (event.key === "Escape" && app.optionsPopoverOpen) {
      event.preventDefault();
      app.closeOptionsPopover();
      return;
    }
    if (
      event.ctrlKey &&
      event.shiftKey &&
      !event.altKey &&
      !event.metaKey &&
      !event.repeat &&
      (key === "v" || event.code === "KeyV")
    ) {
      event.preventDefault();
      event.stopPropagation();
      void app.pasteAndProofread();
      return;
    }
    if (
      event.ctrlKey &&
      event.shiftKey &&
      !event.altKey &&
      !event.metaKey &&
      !event.repeat &&
      (key === "c" || event.code === "KeyC")
    ) {
      event.preventDefault();
      event.stopPropagation();
      void app.copyOutput();
      return;
    }
    if (
      event.ctrlKey &&
      !event.altKey &&
      !event.metaKey &&
      !event.repeat &&
      event.key === "Enter"
    ) {
      event.preventDefault();
      void app.runProofread();
      return;
    }
  }

  onMount(() => {
    window.addEventListener("keydown", onKeydown, { capture: true });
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
    window.removeEventListener("keydown", onKeydown, { capture: true });
    unlisten?.();
  });
</script>

<main class="workspace" style={workspaceStyle}>
  <section class="pane input-pane" aria-label="Input">
    <LeftHeader />

    {#if app.error}
      <div class="error" role="alert">
        <span>{app.error}</span>
        <button type="button" class="dismiss" onclick={() => app.dismissError()}>
          Dismiss
        </button>
      </div>
    {/if}

    {#if app.valeNotice}
      <div class="notice" role="status">
        <span>{app.valeNotice}</span>
        <button type="button" class="dismiss" onclick={() => app.dismissValeNotice()}>
          Dismiss
        </button>
      </div>
    {/if}

    <div class="pane-body">
      <InputPane />
    </div>
  </section>

  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="divider"
    role="separator"
    aria-orientation="vertical"
    aria-label="Resize panes"
    aria-valuenow={Math.round(split)}
    aria-valuemin={MIN_SPLIT}
    aria-valuemax={MAX_SPLIT}
    tabindex="0"
    onpointerdown={onDividerPointerDown}
    onkeydown={onDividerKeydown}
  ></div>

  <section class="pane output-pane" aria-label="Output">
    <RightHeader />
    <div class="output-stack">
      <div class="output-view">
        <OutputPane />
      </div>
      <AnalysisPanel
        heightPct={analysisHeightPct}
        collapsed={analysisCollapsed}
        onHeightChange={(pct) => {
          analysisHeightPct = pct;
          persistLayout();
        }}
        onCollapsedChange={(next) => {
          analysisCollapsed = next;
          persistLayout();
        }}
      />
    </div>
  </section>
</main>

{#if app.settingsOpen}
  <SettingsDialog />
{/if}

<style>
  .workspace {
    height: 100vh;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 5px minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    background: var(--bg);
  }

  .error {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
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
    border-radius: 3px;
  }

  .pane {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
  }

  .input-pane {
    grid-column: 1;
    grid-row: 1;
    background: var(--bg-input);
  }

  .output-pane {
    grid-column: 3;
    grid-row: 1;
    background: var(--bg-output);
  }

  .pane-body {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .output-stack {
    flex: 1;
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
    grid-column: 2;
    grid-row: 1 / -1;
    position: relative;
    z-index: 6;
    background: transparent;
    cursor: col-resize;
    touch-action: none;
  }

  .divider::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 2px;
    width: 1px;
    background: var(--border);
  }

  .divider:hover::after,
  .divider:focus-visible::after,
  .divider:active::after {
    width: 2px;
    left: 1px;
    background: var(--accent);
  }

  .divider:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
