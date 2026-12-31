<script lang="ts">
  import { tick } from "svelte";
  import {
    clampAnalysisHeightPct,
    DEFAULT_ANALYSIS_HEIGHT_PCT,
    MAX_ANALYSIS_HEIGHT_PCT,
    MIN_ANALYSIS_HEIGHT_PCT,
  } from "$lib/layout";
  import { app, type AnalysisTab } from "$lib/stores/app.svelte";
  import ConsistencyTab from "./ConsistencyTab.svelte";
  import CorrectionsTab from "./CorrectionsTab.svelte";
  import RepetitionTab from "./RepetitionTab.svelte";
  import StatsTab from "./StatsTab.svelte";
  import StyleTab from "./StyleTab.svelte";

  interface Props {
    heightPct?: number;
    collapsed?: boolean;
    onHeightChange?: (pct: number) => void;
    onCollapsedChange?: (collapsed: boolean) => void;
  }

  let {
    heightPct = DEFAULT_ANALYSIS_HEIGHT_PCT,
    collapsed = false,
    onHeightChange,
    onCollapsedChange,
  }: Props = $props();

  interface TabInfo {
    id: AnalysisTab;
    label: string;
    count: number;
    title: string;
  }

  let overflowOpen = $state(false);
  let hasOverflow = $state(false);
  let canScrollLeft = $state(false);
  let canScrollRight = $state(false);
  let stripEl: HTMLDivElement | undefined = $state();
  let overflowWrapEl: HTMLDivElement | undefined = $state();
  let panelEl: HTMLElement | undefined = $state();

  function setCollapsed(next: boolean): void {
    collapsed = next;
    onCollapsedChange?.(next);
  }

  function setHeight(next: number): void {
    const clamped = clampAnalysisHeightPct(next);
    heightPct = clamped;
    onHeightChange?.(clamped);
  }

  function onResizePointerDown(event: PointerEvent): void {
    const handle = event.currentTarget as HTMLElement;
    const stack = panelEl?.parentElement;
    if (!stack) {
      return;
    }
    event.preventDefault();
    handle.setPointerCapture(event.pointerId);
    const rect = stack.getBoundingClientRect();
    if (rect.height <= 0) {
      return;
    }
    const move = (pointerEvent: PointerEvent) => {
      const fromBottom = rect.bottom - pointerEvent.clientY;
      setHeight((fromBottom / rect.height) * 100);
    };
    const stop = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", stop);
      handle.removeEventListener("pointercancel", stop);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", stop);
    handle.addEventListener("pointercancel", stop);
  }

  function onResizeKeydown(event: KeyboardEvent): void {
    const step = event.shiftKey ? 8 : 3;
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setHeight(heightPct + step);
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      setHeight(heightPct - step);
    } else if (event.key === "Home") {
      event.preventDefault();
      setHeight(MAX_ANALYSIS_HEIGHT_PCT);
    } else if (event.key === "End") {
      event.preventDefault();
      setHeight(MIN_ANALYSIS_HEIGHT_PCT);
    }
  }

  const repetitionReviewCount = $derived(
    (app.displayedRepetition?.words.filter(
      (item) => item.severity !== "low",
    ).length ?? 0) +
      (app.displayedRepetition?.phrases.filter(
        (item) => item.severity !== "low",
      ).length ?? 0),
  );

  // Badges summarise what each tab holds: corrections to review, style
  // cards (voice consistency plus any finished tone analysis), Medium/High
  // repeated items after any LLM review and the four primary statistics cards.
  const tabs = $derived<TabInfo[]>([
    {
      id: "corrections",
      label: "Corrections",
      count: app.output.corrections.length,
      title: "Corrections",
    },
    {
      id: "style",
      label: "Style",
      count:
        (app.analysis ? 1 : 0) + (app.styleState.status === "done" ? 1 : 0),
      title: "Style",
    },
    {
      id: "repetition",
      label: "Repetition",
      count: repetitionReviewCount,
      title: "Repetition",
    },
    {
      id: "consistency",
      label: "Consistency",
      count: app.analysis?.consistency.length ?? 0,
      title: "Consistency",
    },
    {
      id: "statistics",
      label: "Statistics",
      count: app.analysis ? 4 : 0,
      title: "Statistics",
    },
  ]);

  function measureOverflow(): void {
    const strip = stripEl;
    if (!strip) {
      return;
    }
    const maxScroll = strip.scrollWidth - strip.clientWidth;
    hasOverflow = maxScroll > 1;
    canScrollLeft = hasOverflow && strip.scrollLeft > 2;
    canScrollRight = hasOverflow && strip.scrollLeft < maxScroll - 2;
    if (!hasOverflow) {
      overflowOpen = false;
    }
  }

  $effect(() => {
    const strip = stripEl;
    if (!strip) {
      return;
    }
    // Re-measure when labels or badges change, and when the panel resizes.
    const signature = tabs
      .map((tab) => `${tab.label}:${tab.count}`)
      .join("|");
    if (signature.length === 0) {
      return;
    }
    measureOverflow();
    const observer = new ResizeObserver(measureOverflow);
    observer.observe(strip);
    return () => observer.disconnect();
  });

  $effect(() => {
    if (!overflowOpen) {
      return;
    }
    function onPointerDown(event: PointerEvent): void {
      const target = event.target as Node | null;
      if (target && overflowWrapEl && !overflowWrapEl.contains(target)) {
        overflowOpen = false;
      }
    }
    function onKeyDown(event: KeyboardEvent): void {
      if (event.key === "Escape") {
        overflowOpen = false;
      }
    }
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  });

  async function selectTab(tab: AnalysisTab): Promise<void> {
    overflowOpen = false;
    if (app.analysisTab !== tab) {
      app.setAnalysisTab(tab);
    }
    await tick();
    const button = stripEl?.querySelector<HTMLElement>(`[data-tab="${tab}"]`);
    button?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
</script>

{#if app.output.status === "done" || (app.output.status === "streaming" && app.output.corrections.length > 0)}
  <section
    class="analysis-panel {collapsed ? 'collapsed' : ''}"
    style={!collapsed ? `height: ${heightPct}%;` : undefined}
    bind:this={panelEl}
    aria-label="Analysis"
  >
    {#if !collapsed}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div
        class="resize-handle"
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize analysis panel"
        aria-valuenow={Math.round(heightPct)}
        aria-valuemin={MIN_ANALYSIS_HEIGHT_PCT}
        aria-valuemax={MAX_ANALYSIS_HEIGHT_PCT}
        tabindex="0"
        onpointerdown={onResizePointerDown}
        onkeydown={onResizeKeydown}
      ></div>
    {/if}
    <header class="panel-header">
      <div
        class={[
          "tab-scroll",
          canScrollLeft && "fade-left",
          canScrollRight && "fade-right",
        ]}
        bind:this={stripEl}
        onscroll={measureOverflow}
        role="tablist"
        aria-label="Analysis tabs"
      >
        {#each tabs as tab (tab.id)}
          <button
            type="button"
            role="tab"
            class="tab {app.analysisTab === tab.id ? 'active' : ''}"
            data-tab={tab.id}
            aria-selected={app.analysisTab === tab.id}
            onclick={() => void selectTab(tab.id)}
          >
            {tab.label}
            <span class="count" aria-label={`${tab.count}`}>{tab.count}</span>
          </button>
        {/each}
      </div>

      <div class="panel-controls">
        {#if hasOverflow}
          <div class="overflow-wrap" bind:this={overflowWrapEl}>
            <button
              type="button"
              class="panel-button {overflowOpen ? 'active' : ''}"
              aria-label="More analysis tabs"
              title="More tabs"
              aria-haspopup="menu"
              aria-expanded={overflowOpen}
              onclick={() => (overflowOpen = !overflowOpen)}
            >
              <svg
                viewBox="0 0 16 16"
                width="14"
                height="14"
                fill="currentColor"
                aria-hidden="true"
              >
                <circle cx="3.25" cy="8" r="1.25" />
                <circle cx="8" cy="8" r="1.25" />
                <circle cx="12.75" cy="8" r="1.25" />
              </svg>
            </button>
            {#if overflowOpen}
              <div class="overflow-menu" role="menu" aria-label="Analysis tabs">
                {#each tabs as tab (tab.id)}
                  <button
                    type="button"
                    role="menuitemradio"
                    aria-checked={app.analysisTab === tab.id}
                    class="menu-item {app.analysisTab === tab.id ? 'active' : ''}"
                    onclick={() => void selectTab(tab.id)}
                  >
                    <span>{tab.label}</span>
                    <span class="count">{tab.count}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
          <span class="control-divider" aria-hidden="true"></span>
        {/if}

        <button
          type="button"
          class="panel-button"
          aria-expanded={!collapsed}
          aria-label={collapsed ? "Expand analysis panel" : "Collapse analysis panel"}
          title={collapsed ? "Expand" : "Collapse"}
          onclick={() => setCollapsed(!collapsed)}
        >
          <svg
            viewBox="0 0 16 16"
            width="14"
            height="14"
            fill="none"
            stroke="currentColor"
            stroke-width="1.75"
            stroke-linecap="round"
            stroke-linejoin="round"
            class={collapsed ? "chevron collapsed" : "chevron"}
            aria-hidden="true"
          >
            <path d="M4 6l4 4 4-4" />
          </svg>
        </button>
      </div>
    </header>

    {#if !collapsed}
      <div class="panel-content" role="tabpanel">
        {#if app.analysisTab === "corrections"}
          <CorrectionsTab />
        {:else if app.analysisTab === "style"}
          <StyleTab />
        {:else if app.analysisTab === "repetition"}
          <RepetitionTab />
        {:else if app.analysisTab === "consistency"}
          <ConsistencyTab />
        {:else}
          <StatsTab />
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .analysis-panel {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 0 0 auto;
    min-height: 140px;
    max-height: 75%;
    border-top: 1px solid var(--border);
    background: var(--bg-raised);
  }

  .analysis-panel.collapsed {
    min-height: 0;
    height: auto;
  }

  .resize-handle {
    position: absolute;
    top: -3px;
    left: 0;
    right: 0;
    height: 6px;
    z-index: 6;
    cursor: row-resize;
    touch-action: none;
  }

  .resize-handle::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    top: 2px;
    height: 2px;
    background: transparent;
  }

  .resize-handle:hover::after,
  .resize-handle:focus-visible::after,
  .resize-handle:active::after {
    background: var(--accent);
  }

  .resize-handle:focus-visible {
    outline: none;
  }

  .panel-header {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
    height: 34px;
    padding: 0 10px 0 14px;
    border-bottom: 1px solid var(--border);
  }

  .tab-scroll {
    display: flex;
    align-items: stretch;
    gap: 12px;
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .tab-scroll.fade-right {
    mask-image: linear-gradient(to right, #000 calc(100% - 22px), transparent 100%);
    -webkit-mask-image: linear-gradient(
      to right,
      #000 calc(100% - 22px),
      transparent 100%
    );
  }

  .tab-scroll.fade-left {
    mask-image: linear-gradient(to left, #000 calc(100% - 22px), transparent 100%);
    -webkit-mask-image: linear-gradient(
      to left,
      #000 calc(100% - 22px),
      transparent 100%
    );
  }

  .tab-scroll.fade-left.fade-right {
    mask-image: linear-gradient(
      to right,
      transparent 0,
      #000 18px,
      #000 calc(100% - 22px),
      transparent 100%
    );
    -webkit-mask-image: linear-gradient(
      to right,
      transparent 0,
      #000 18px,
      #000 calc(100% - 22px),
      transparent 100%
    );
  }

  .tab-scroll::-webkit-scrollbar {
    display: none;
  }

  .tab {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
    height: 33px;
    padding: 0;
    border: none;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }

  .tab:hover {
    color: var(--text);
  }

  .tab.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }

  .count {
    display: inline-grid;
    place-items: center;
    min-width: 17px;
    height: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--bg);
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .panel-controls {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .control-divider {
    width: 1px;
    height: 14px;
    background: var(--border);
  }

  .overflow-wrap {
    position: relative;
  }

  .panel-button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .panel-button:hover,
  .panel-button.active {
    background: var(--bg);
    color: var(--text);
  }

  .chevron {
    transition: transform 120ms ease;
  }

  .chevron.collapsed {
    transform: rotate(-90deg);
  }

  @media (prefers-reduced-motion: reduce) {
    .chevron {
      transition: none;
    }
  }

  .overflow-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 20;
    min-width: 180px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg-raised);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
  }

  .menu-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;
  }

  .menu-item:hover,
  .menu-item.active {
    background: var(--bg);
    color: var(--text);
  }

  .panel-content {
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    min-height: 0;
  }

  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-radius: 3px;
  }
</style>
