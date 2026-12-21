<script lang="ts">
  import { app } from "$lib/stores/app.svelte";
</script>

{#if app.output.status === "idle"}
  <div class="empty-state">
    <svg
      class="icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <circle cx="10.5" cy="10.5" r="6.5" />
      <path d="M7.5 10.5l2 2 4-4" />
      <path d="M15.3 15.3L21 21" />
    </svg>
    {#if app.settings?.activeMode === "basic" && app.inputText.trim().length > 0}
      <p class="empty-note">
        Basic mode checks grammar and spelling only. Choose Standard or Best to rewrite.
      </p>
    {/if}
  </div>
{:else}
  <div class="output">
    {#if app.output.status === "streaming" && app.output.retryNote}
      <p class="status-line">Retrying: {app.output.retryNote}</p>
    {/if}

    {#if app.output.status === "error"}
      <div class="error" role="alert">
        <p>{app.output.error ?? "The model request failed."}</p>
        <button type="button" class="link-button" onclick={() => app.openSettings()}>
          Open settings
        </button>
      </div>
    {:else}
      {#if app.output.text.length > 0}
        <div class={app.output.status === "streaming" ? "text streaming" : "text"}>
          {app.output.text}{#if app.output.status === "streaming"}<span
              class="cursor"
              aria-hidden="true"
            ></span>{/if}
        </div>
      {:else if app.output.status === "streaming"}
        <div class="text streaming" aria-label="Waiting for the model">
          <span class="cursor" aria-hidden="true"></span>
        </div>
      {/if}

      {#if app.output.status === "cancelled"}
        <p class="status-line">Stopped.</p>
      {/if}

      {#if app.output.warning}
        <p class="warning" role="status">{app.output.warning}</p>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .empty-state {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 16px;
    padding: 32px;
    text-align: center;
    color: var(--text-faint);
  }

  .icon {
    width: 44px;
    height: 44px;
  }

  .empty-note {
    margin: 0;
    max-width: 320px;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .output {
    height: 100%;
    overflow-y: auto;
    padding: 28px 32px;
  }

  .text {
    font-size: 19px;
    line-height: 1.6;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--text);
  }

  .cursor {
    display: inline-block;
    width: 2px;
    height: 1.1em;
    margin-left: 1px;
    vertical-align: text-bottom;
    background: var(--accent);
    animation: blink 1s steps(2, start) infinite;
  }

  @keyframes blink {
    to {
      visibility: hidden;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cursor {
      animation: none;
    }
  }

  .status-line {
    margin: 0 0 12px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .warning {
    margin: 18px 0 0;
    padding: 8px 10px;
    border-left: 2px solid var(--danger);
    background: var(--bg-raised);
    color: var(--text-muted);
    font-size: 13px;
    line-height: 1.5;
  }

  .error {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    background: var(--bg-raised);
    color: var(--danger);
    font-size: 14px;
    line-height: 1.5;
    white-space: pre-wrap;
  }

  .error p {
    margin: 0;
  }

  .link-button {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .link-button:hover {
    text-decoration: underline;
  }

  .link-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: 2px;
  }
</style>
