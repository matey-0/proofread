<script lang="ts">
  import { app } from "$lib/stores/app.svelte";

  let popoverEl = $state<HTMLDivElement | undefined>();

  $effect(() => {
    // Move focus into the popover when it opens.
    const first = popoverEl?.querySelector<HTMLElement>("textarea, input, button");
    first?.focus();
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
  aria-label="Proofreading options"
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

  <section class="group">
    <h3>Linters</h3>
    <div class="toggles">
      <label class="toggle-row">
        <span>Use Harper</span>
        <input
          type="checkbox"
          role="switch"
          checked={app.settings?.enableHarper ?? false}
          onchange={(event) =>
            app.updateSettings({
              enableHarper: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span class="switch" aria-hidden="true"></span>
      </label>
      <label class="toggle-row">
        <span>Use Vale</span>
        <input
          type="checkbox"
          role="switch"
          checked={app.settings?.enableVale ?? false}
          onchange={(event) =>
            app.updateSettings({
              enableVale: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span class="switch" aria-hidden="true"></span>
      </label>
      <label class="toggle-row">
        <span>Use linter results to guide the rewrite</span>
        <input
          type="checkbox"
          role="switch"
          checked={app.settings?.groundWithLinters ?? false}
          onchange={(event) =>
            app.updateSettings({
              groundWithLinters: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span class="switch" aria-hidden="true"></span>
      </label>
    </div>
  </section>
</div>

<style>
  .popover {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 15;
    width: min(420px, calc(100vw - 32px));
    max-height: min(600px, calc(100vh - 72px));
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 14px;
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
    min-height: 68px;
    resize: vertical;
    padding: 8px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    line-height: 1.4;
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

  .toggles {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .toggle-row {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 32px;
    font-size: 13px;
    cursor: pointer;
  }

  .toggle-row input {
    position: absolute;
    right: 0;
    width: 34px;
    height: 20px;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }

  .switch {
    position: relative;
    flex-shrink: 0;
    width: 34px;
    height: 20px;
    border-radius: 10px;
    background: var(--border);
    transition: background 120ms ease;
  }

  .switch::after {
    content: "";
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--text-muted);
    transition: transform 120ms ease;
  }

  .toggle-row input:checked + .switch {
    background: var(--accent);
  }

  .toggle-row input:checked + .switch::after {
    transform: translateX(14px);
    background: var(--bg);
  }

  .toggle-row input:focus-visible + .switch {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

</style>
