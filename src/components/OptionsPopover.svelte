<script lang="ts">
  import { app } from "$lib/stores/app.svelte";

  let popoverEl = $state<HTMLDivElement | undefined>();

  $effect(() => {
    const field = popoverEl?.querySelector<HTMLElement>("textarea");
    field?.focus();
  });

  function trapTab(event: KeyboardEvent): void {
    if (event.key !== "Tab" || !popoverEl) {
      return;
    }
    const focusable = popoverEl.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), select, input, textarea, [tabindex]:not([tabindex="-1"])',
    );
    if (focusable.length === 0) {
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  const contextValue = $derived(app.settings?.context ?? "");
  const contextLength = $derived(contextValue.length);

  function updateContext(event: Event): void {
    const value = (event.currentTarget as HTMLTextAreaElement).value.slice(0, 500);
    app.updateSettings({ context: value });
  }
</script>

<div
  class="popover"
  role="dialog"
  aria-modal="true"
  aria-label="Proofreading context"
  tabindex="-1"
  bind:this={popoverEl}
  onkeydown={trapTab}
>
  <section class="group">
    <h3>Context</h3>
    <textarea
      rows="3"
      maxlength="500"
      placeholder="Add rules or context for the proofreader"
      value={contextValue}
      oninput={updateContext}
    ></textarea>
    <span class={contextLength >= 500 ? "counter at-limit" : "counter"}>
      {contextLength}/500
    </span>
  </section>
</div>

<style>
  .popover {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 15;
    width: min(400px, calc(100vw - 32px));
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-output);
    color: var(--text);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.35);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-width: 0;
  }

  .group h3 {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
  }

  textarea {
    width: 100%;
    box-sizing: border-box;
    min-height: 76px;
    resize: vertical;
    padding: 8px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    line-height: 1.45;
  }

  textarea:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .counter {
    align-self: flex-end;
    margin-top: -3px;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .counter.at-limit {
    color: var(--danger);
  }
</style>
