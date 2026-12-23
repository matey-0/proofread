<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import AnalysisPanel from "../components/AnalysisPanel.svelte";
  import InputPane from "../components/InputPane.svelte";
  import LeftHeader from "../components/LeftHeader.svelte";
  import OutputPane from "../components/OutputPane.svelte";
  import RightHeader from "../components/RightHeader.svelte";
  import SettingsDialog from "../components/SettingsDialog.svelte";
  import StatusBar from "../components/StatusBar.svelte";
  import { app } from "$lib/stores/app.svelte";
  import type { LlmEvent, Mode } from "$lib/types";

  const modeShortcuts: Record<string, Mode> = {
    "1": "basic",
    "2": "standard",
    "3": "best",
  };

  let unlisten: UnlistenFn | undefined;
  let disposed = false;

  const MIN_SPLIT = 25;
  const MAX_SPLIT = 75;
  let split = $state(50);
  const workspaceStyle = $derived(
    `grid-template-columns: minmax(0, ${split}fr) 5px minmax(0, ${100 - split}fr)`,
  );

  function clampSplit(value: number): number {
    return Math.min(MAX_SPLIT, Math.max(MIN_SPLIT, value));
  }

  function onDividerKeydown(event: KeyboardEvent): void {
    const step = event.shiftKey ? 10 : 2;
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      split = clampSplit(split - step);
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      split = clampSplit(split + step);
    } else if (event.key === "Home") {
      event.preventDefault();
      split = MIN_SPLIT;
    } else if (event.key === "End") {
      event.preventDefault();
      split = MAX_SPLIT;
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
      split = clampSplit(((pointerEvent.clientX - rect.left) / rect.width) * 100);
    };
    const stop = () => {
      divider.removeEventListener("pointermove", move);
      divider.removeEventListener("pointerup", stop);
      divider.removeEventListener("pointercancel", stop);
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
    if (event.key === "Escape" && app.presetPopoverOpen) {
      event.preventDefault();
      app.closePresetPopover();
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
    if (
      event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey &&
      !event.repeat
    ) {
      const digit = event.code.startsWith("Digit")
        ? event.code.slice(5)
        : event.key;
      const mode = modeShortcuts[digit];
      if (mode) {
        event.preventDefault();
        event.stopPropagation();
        void app.setMode(mode);
      }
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
      <AnalysisPanel />
    </div>
  </section>

  <div class="status-row">
    <StatusBar />
  </div>
</main>

{#if app.settingsOpen}
  <SettingsDialog />
{/if}

<style>
  .workspace {
    height: 100vh;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 5px minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr) auto;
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

  .status-row {
    grid-column: 1 / -1;
    grid-row: 2;
    min-width: 0;
  }
</style>
