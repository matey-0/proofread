<script lang="ts">
  let {
    label,
    spinner = true,
    elapsed = null,
    title = null,
    tone = "normal",
  }: {
    label: string;
    spinner?: boolean;
    elapsed?: number | null;
    title?: string | null;
    tone?: "normal" | "warning";
  } = $props();
</script>

<div
  class="activity {tone}"
  {title}
  role="status"
  aria-live={spinner ? "polite" : undefined}
>
  {#if spinner}
    <svg
      class="spinner"
      viewBox="0 0 16 16"
      width="14"
      height="14"
      fill="none"
      aria-hidden="true"
    >
      <circle
        cx="8"
        cy="8"
        r="6"
        stroke="currentColor"
        stroke-opacity="0.22"
        stroke-width="1.75"
      />
      <path
        d="M8 2a6 6 0 0 1 6 6"
        stroke="currentColor"
        stroke-width="1.75"
        stroke-linecap="round"
      />
    </svg>
  {/if}
  <span class="label">{label}</span>
  {#if spinner && elapsed !== null && elapsed >= 1}
    <span class="elapsed">{elapsed} s</span>
  {/if}
</div>

<style>
  .activity {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    font-size: 12px;
    line-height: 1.4;
    color: var(--text-muted);
  }

  .activity.warning {
    color: var(--danger);
  }

  .spinner {
    flex-shrink: 0;
    color: var(--accent);
    animation: turn 0.9s linear infinite;
  }

  .warning .spinner {
    color: var(--danger);
  }

  .label {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .elapsed {
    flex-shrink: 0;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation: none;
    }
  }
</style>
