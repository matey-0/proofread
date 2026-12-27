---
name: Local Proofread
description: A quiet, local-first proofreading desk — flat hairline surfaces, system typography, one Ink Green signal, dark and light themes as equal citizens.
colors:
  canvas: "#17181a"
  surface-input: "#17181a"
  surface-output: "#1b1c1f"
  surface-raised: "#202226"
  border: "#2c2e33"
  text: "#e8e8ea"
  text-muted: "#8b8f98"
  text-faint: "#858a94"
  accent: "#57b26a"
  on-accent: "#0b1a0f"
  on-accent-light: "#ffffff"
  backdrop: "rgba(0, 0, 0, 0.55)"
  danger: "#f08a8a"
  diff-add: "#7fd99b"
  diff-add-bg: "rgba(127, 217, 155, 0.14)"
  diff-del: "#f08a8a"
  diff-del-bg: "rgba(240, 138, 138, 0.14)"
  lint-spelling: "#e06c75"
  lint-grammar: "#e5a85c"
  lint-punctuation: "#5f9fd6"
  lint-style: "#56b6c2"
typography:
  editor:
    fontFamily: system-ui, -apple-system, "Segoe UI", Roboto, "Noto Sans", sans-serif
    fontSize: "19px"
    fontWeight: 400
    lineHeight: 1.6
  body:
    fontSize: "16px"
    fontWeight: 400
    lineHeight: 1.5
  ui:
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontSize: "12px"
    fontWeight: 600
    lineHeight: 1.4
  caption:
    fontSize: "11px"
    fontWeight: 400
    lineHeight: 1.4
  subheading:
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
  title:
    fontSize: "16px"
    fontWeight: 600
    lineHeight: 1.3
  stat:
    fontSize: "20px"
    fontWeight: 600
    lineHeight: 1.2
  voice:
    fontSize: "22px"
    fontWeight: 600
    lineHeight: 1.15
rounded:
  xs: "3px"
  sm: "5px"
  md: "6px"
  lg: "7px"
  xl: "10px"
  full: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "#0b1a0f"
    typography: "{typography.ui}"
    rounded: "{rounded.md}"
    height: "30px"
    padding: "0 14px"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.text}"
    typography: "{typography.label}"
    rounded: "{rounded.md}"
    height: "30px"
    padding: "0 10px"
  button-icon:
    backgroundColor: "transparent"
    textColor: "{colors.text-muted}"
    rounded: "{rounded.md}"
    size: "30px"
  input:
    backgroundColor: "{colors.surface-input}"
    textColor: "{colors.text}"
    typography: "{typography.ui}"
    rounded: "{rounded.sm}"
    height: "30px"
    padding: "0 8px"
  segmented-control:
    backgroundColor: "{colors.surface-raised}"
    textColor: "{colors.text}"
    typography: "{typography.ui}"
    rounded: "{rounded.lg}"
    padding: "2px"
  card-correction:
    backgroundColor: "{colors.surface-output}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    padding: "10px 10px 10px 12px"
  popover:
    backgroundColor: "{colors.surface-raised}"
    textColor: "{colors.text}"
    rounded: "{rounded.xl}"
    padding: "14px"
  dialog:
    backgroundColor: "{colors.surface-output}"
    textColor: "{colors.text}"
    rounded: "{rounded.xl}"
---

# Design System: Local Proofread

## Overview

**Creative North Star: "The Editor's Desk"**

Local Proofread is a quiet, precise, unhurried writing desk. The manuscript sits on the left (the input editor), the proofreader's marks and the corrected copy sit on the right (diff view, analysis panel), and the furniture — headers, tabs, the status bar — stays flat and recedes. The tools exist to be used repeatedly in flow; the text on the desk is always the largest and most legible thing on screen.

The visual language is flat with hairline borders and tonal steps, no shadows on anything that stays on the desk, and a single chromatic signal: Ink Green marks where the user can act, where selection lives, and where focus is. Everything else stays in the charcoal/slate family (dark theme) or neutral paper greys (light theme). Both themes are equal citizens built from the same semantic token names and switched by the system preference; neither is an afterthought.

The typography is the operating system's own UI face — no bundled or display fonts — with hierarchy carried by size, weight, color role and spacing. Chrome runs 11–13px; the writing itself runs at 19px/1.6. Explicit anti-references: SaaS dashboard chrome (KPI tiles, gradients, marketing headers), AI-chat styling (bubbles, sparkles, typing dots), and dense pro-IDE chrome (icon sprawl, overloaded toolbars).

**Key Characteristics:**
- Flat, hairline-separated surfaces: shadows only on floating overlays, never on in-flow content.
- One accent hue (Ink Green) plus semantic colors used only for diffs, lint categories, and errors.
- System font stack only; 19px/1.6 writing surface against 11–13px toolbar chrome.
- Dark and light themes as equal citizens driven by semantic tokens; 4px spacing rhythm; 6px radius workhorse.
- Purposeful, minimal motion: 120ms ease state transitions and a single blinking streaming caret, both reduced under `prefers-reduced-motion`.

## Colors

A near-neutral charcoal desk with one clear green signal and semantic tints reserved for corrections and linting.

### Primary
- **Ink Green** (#57b26a dark / #1f7a3a light): the only accent. Fills the Proofread button, links, active tab underline, selected segments and cards, focus outlines, sliders and meters, the text caret, and the "checking" endpoint dot. Ink Green carries `--on-accent` text: #0b1a0f on dark, #ffffff on light.

### Neutral
- **Desk Charcoal** (#17181a): application canvas and input pane background (`--bg`, `--bg-input`).
- **Output Slate** (#1b1c1f): output pane, analysis cards, settings dialog, preset popover (`--bg-output`).
- **Raised Slate** (#202226): hover wells, popover/menu and banner surfaces, provider cards, segmented-control wells (`--bg-raised`).
- **Hairline** (#2c2e33): every 1px border and divider (`--border`).
- **Paper Ink** (#e8e8ea): primary text (`--text`).
- **Muted Ink** (#8b8f98): secondary labels, status bar, helper copy (`--text-muted`).
- **Faint Ink** (#858a94 dark / #656a72 light): placeholders, quiet metadata, low-emphasis counts (`--text-faint`).

Light theme overrides (same semantic token names under `:root[data-theme="light"]`):

| Token | Dark (default) | Light |
|---|---|---|
| `--bg` | #17181a | #f4f4f5 |
| `--bg-input` | #17181a | #ffffff |
| `--bg-output` | #1b1c1f | #fafafa |
| `--bg-raised` | #202226 | #ececee |
| `--border` | #2c2e33 | #d9d9dd |
| `--text` | #e8e8ea | #1c1d20 |
| `--text-muted` | #8b8f98 | #646872 |
| `--text-faint` | #858a94 | #656a72 |
| `--accent` | #57b26a | #1f7a3a |
| `--on-accent` | #0b1a0f | #ffffff |
| `--selection` | rgba(87, 178, 106, 0.26) | rgba(31, 122, 58, 0.2) |
| `--danger` | #f08a8a | #b42318 |
| `--diff-add` | #7fd99b | #15803d |
| `--diff-add-bg` | rgba(127, 217, 155, 0.14) | rgba(21, 128, 61, 0.12) |
| `--diff-del` | #f08a8a | #b42318 |
| `--diff-del-bg` | rgba(240, 138, 138, 0.14) | rgba(180, 35, 24, 0.1) |
| `--lint-spelling` | #e06c75 | #c0392b |
| `--lint-grammar` | #e5a85c | #8a5100 |
| `--lint-punctuation` | #5f9fd6 | #2b6f9e |
| `--lint-style` | #56b6c2 | #0f7b7b |

### Semantic
- **Correction Green** (#7fd99b dark / #15803d light; `--diff-add-bg` tint): additions in the diff, accept controls, "ok" endpoint dot.
- **Correction Red** (#f08a8a / #b42318; `--diff-del-bg` tint): deletions, reject controls, errors, danger borders.
- **Lint categories:** spelling #e06c75 / #c0392b, grammar #e5a85c / #8a5100, punctuation #5f9fd6 / #2b6f9e, style #56b6c2 / #0f7b7b — category dots, pills, wavy underlines in the editor, and lint severity accents.

### Named Rules
**The Single Ink Rule.** Ink Green is the only non-semantic color in the interface; every other surface stays in the neutral family. Never introduce a second accent hue.

**The Tint-Not-Fill Rule.** Selection and semantic states are low-alpha tints (0.10–0.26 alpha) laid over neutral surfaces, paired with a 1px accent-colored border or inset underline. Never flood a large panel with saturated color.

## Typography

**Editor / Body Font:** `system-ui, -apple-system, "Segoe UI", Roboto, "Noto Sans", sans-serif` — no bundled webfonts. **Label Font:** the same stack, with `font-variant-numeric: tabular-nums` for counts, timers, and latency.

The OS-native face is deliberate: the app is a desktop instrument that belongs on the desktop. Hierarchy comes from scale, weight, color role, and spacing rather than any display face; there is no serif, no display type, and no brand typography.

### Hierarchy
- **Editor / Output** (weight 400, 19px, line-height 1.6): the manuscript in the input editor and the corrected text; padded 28px 32px.
- **Dialog Title / Stat Value** (weight 600, 16px dialog title, 19–20px stat values): Settings dialog title is the largest chrome heading; analysis stat figures use tabular-nums.
- **UI / Control** (weight 400–600, 13px): buttons, inputs, selects, menu rows; analysis tabs are 12px/600.
- **Label** (weight 600, 12–13px; settings section headings are 13px/600 muted, sentence case): status bar 12px, pills/counters 11px, helper copy 11–12px muted.

## Layout

A full-viewport desktop window (`100vh`, page scroll disabled). The workspace is a CSS grid: columns `minmax(0, 1fr) 1px minmax(0, 1fr)`, rows `minmax(0, 1fr) auto`. Left pane (input, `--bg-input`) holds the LeftHeader and editor body; the middle column is a 1px `--border` divider; right pane (output, `--bg-output`) holds the RightHeader, scrollable output view, and the collapsible AnalysisPanel (max-height 46% of the pane, top hairline border); a 28px StatusBar spans both columns along the bottom.

Headers use 8px 12px padding, flex rows with 6–8px gaps and wrapping allowed; regions are marked `data-tauri-drag-region` to drag the window. Controls are 30px tall in headers (24–28px in compact toolbars). Editor and output bodies pad 28px 32px; analysis tab bodies pad 12px 16px 16px with 8–10px gaps between cards.

Overlays: the Preset popover is `min(520px, calc(100vw - 32px))` wide, max-height `min(600px, calc(100vh - 72px))`, anchored 8px below its trigger. The Settings dialog is `min(680px, 100%)` wide, max-height 88vh, with 14px 18px header/footer, 16px 18px body, and 20px between sections; its provider and mode grids collapse to one column below 620px. Spacing follows a 4px rhythm (4 / 6 / 8 / 10 / 12 / 16 / 24 / 32px).

## Elevation & Depth

Flat by default; floating exceptions only. In-flow surfaces separate by 1px hairline borders and tonal steps: canvas #17181a → output #1b1c1f → raised #202226 in dark (and #f4f4f5 → #fafafa → #ececee in light). No shadows on panes, headers, cards, tabs, banners, or inputs. Shadows exist solely on overlays that temporarily float above the desk, and scale with the overlay's size and prominence.

**Shadow Vocabulary**
- **Menu / inline popover** — `0 4px 14px rgba(0, 0, 0, 0.28)` (export menu uses `0 6px 18px rgba(0, 0, 0, 0.3)`): dropdown menus, filter/sort popovers, WPM popover, hunk action popover.
- **Floating popover** — `0 12px 32px rgba(0, 0, 0, 0.35)`: the Preset popover.
- **Modal dialog** — `0 18px 48px rgba(0, 0, 0, 0.4)` over a `rgba(0, 0, 0, 0.55)` backdrop: Settings.
- **Tooltip** — `0 4px 16px rgba(0, 0, 0, 0.25)`: CodeMirror lint tooltips.

**The One-Step-Off-The-Desk Rule.** If an element stays in the flow and cannot be dismissed or covered, it gets no shadow — depth is a border and a tonal step. Only overlays step off the desk.

## Shapes

Radii are restrained and consistent: 6px is the workhorse (buttons, inputs, selects, cards, inline forms, popovers/menus); 5px for compact controls and menu items; 4px for the smallest buttons; 7px for segmented-control wells and export menus; 10px for large popovers and the Settings dialog; pills use 9–10px or full round; 50% for circular controls (accept/reject buttons, dots, slider thumbs, toggle switch thumb). Text highlights, diff marks, and meter bars use 2–3px so they hug the glyphs.

Borders are always 1px hairlines, emphasized by color shift (`--border` → `--text-faint` → `--accent`), not thickness. Exceptions: the 2px Ink Green underline on active tabs and the active view segment; the 3px left state stripe on correction cards (transparent → green accepted / red rejected); 2px focus outlines; and the 2px danger left stripe on output warnings. The toggle switch is a 34×20px pill track with a 16px circular thumb translating 14px over 120ms ease.

## Components

**Buttons.** Compact and quiet at 30px height. Primary (Proofread): Ink Green fill and border, on-accent ink text (#0b1a0f dark, #ffffff light), 13px/600, 6px radius, 0 14px padding; hover brightness 1.08, disabled opacity 0.45. Stop: raised fill, hairline border, `--danger` text; hover border turns danger. Ghost/secondary: transparent fill with 1px hairline border, 12–13px text, 5–6px radius; hover border-color turns Ink Green. Icon buttons: 26–30px squares, transparent fill, muted icon, 6px radius; hover turns text color, raised fill, hairline border; disabled opacity 0.4; the Presets button carries a 6px Ink Green dot badge when the preset is non-default or dirty. Link buttons: accent text, no border, underline on hover. Focus: `2px solid var(--accent)` outline with 1px offset (2px on text links).

**Inputs & Selects.** 30px tall, 1px hairline border, 5–6px radius, `--bg-input` fill, 13px text; 12px muted labels above. Focus draws an inset 2px Ink Green outline (`outline-offset: -1px`). The header language select is borderless and transparent with a muted single chevron, gaining a raised well and border on hover. The context textarea has 68px min-height, 13px/1.4 text, vertical resize, and an 11px tabular counter that turns `--danger` at the 500-character limit.

**Segmented Controls.** Rounded wells (raised fill, 1px border, 7px radius, 2px padding) holding 5px-radius segments; the active segment receives the selection tint and full text color, inactive segments stay muted and lighten on hover. Used for mode (Basic / Standard / Best, 26px segments), the Diff / Clean view toggle (24px), and the stats source toggle.

**Tabs (Analysis Panel).** 33px-tall text tabs, 12px/600, muted; active tab is full text color with a 2px Ink Green bottom border. Counts are 16px-tall rounded capsules on `--bg` with 11px tabular numerals. Overflow menus are 6px-radius raised floating menus with 28px rows.

**Cards (Corrections).** Output-surface fill, 1px hairline border, 6px radius, 3px transparent left state stripe, 10px 10px 10px 12px padding, 8px stack gap. Hover shifts the border to `--text-faint`; selected gets the Ink Green border and selection tint; accepted sets a green left stripe, a green state label and dims the body to 55% opacity; rejected sets a red left stripe and strikes the suggestion. Before/after spans use diff tokens (red strikethrough on `--diff-del-bg`, green insertion on `--diff-add-bg`). Category pills are 19px tall (11px text, 9px radius, `--bg` fill, category color). State buttons are 26px circular hairline buttons with SVG check/cross icons (green/red), filled with their tint when active; Undo is a 26px ghost button. Bulk actions are scoped to the corrections visible under the active category/state filters and read `Accept shown (N)` / `Reject shown (N)` when a filter narrows the list.

**Popovers & Menus.** Raised fill, 1px hairline border, 6px radius for menus (10px for large popovers), 3–14px padding, floating shadow per Elevation, anchored 4–8px from the trigger. The preset popover traps Tab within itself while open. Rows are 26–28px tall with 12px text and 4–5px radius; hover is the `--bg` fill (or the selection tint inside header popovers). Checkboxes use `accent-color: var(--accent)`. Toggle rows use the 34×20px switch described in Shapes.

**Dialog (Settings).** `min(680px, 100%)` modal over a 55% black backdrop, output-surface fill, 10px radius, 1px hairline border, floating dialog shadow. Header and footer pad 14px 18px with a 16px/600 title; body pads 16px 18px with a 20px section gap; section headings are 13px/600 muted, sentence case. The dialog takes focus on open (`tabindex="-1"`), traps Tab, and returns focus to its opener on close. Provider cards sit in raised wells with 7px radius and 10px padding. Provider load errors render as a muted sentence with the raw error behind a Details disclosure; the primary action button uses `--on-accent`.

**Diff View.** Inline word-level hunks within 19px/1.6 output text. Hunks are 3px-radius clickable spans: hover raised fill, selected selection tint plus 1px accent ring, focus-visible 2px accent ring. Removed text is `--diff-del` with strikethrough and `--diff-del-bg`; added text is `--diff-add` on `--diff-add-bg`. A contextual action popover (6px radius, raised fill, floating shadow) offers accept (green), reject (red), and Undo (muted). Streaming cursor is a 2px × 1.1em Ink Green bar blinking 1s `steps(2, start)`, disabled under reduced motion. A `<mark>` highlight uses the selection tint with a 1.5px inset Ink Green underline.

**Status Bar.** 28px tall, 12px muted text, 1px top border, two-column grid: label/value pairs on the left (Harper count, Vale count, model, latency with tabular numerals), endpoint health on the right as an 8px dot with a text state label (Up / Checking… / Down / Unknown / Unused) — green ok, yellow (lint-grammar) checking, red error — clickable to recheck with a 2px accent focus outline.

**Meters & Histogram (Analysis).** 5px-tall 3px-radius meters on `--bg` with an Ink Green fill; histogram bars stand on a 68px track with a hairline baseline, Ink Green at 85% opacity and 3px top radius. Stat cards use output-surface fill, 1px hairline, 6px radius, 10px 12px padding; values are 20px/600 tabular numerals on the floor of the output pane.

## Do's and Don'ts

### Do:
- **Do** use Ink Green (#57b26a dark / #1f7a3a light) only for primary action, focus, selection, links, and active states — the Single Ink Rule.
- **Do** separate in-flow surfaces with 1px hairline borders and the tonal steps #17181a → #1b1c1f → #202226 (dark) and #f4f4f5 → #fafafa → #ececee (light).
- **Do** keep writing surfaces at 19px/1.6 with 28px 32px padding, and chrome at 11–13px with 30px-tall controls.
- **Do** default to the 6px radius and reserve 10px for dialogs and large popovers; use the system font stack with tabular numerals for counts and latency.
- **Do** pair every diff and lint color with a second cue — strikethrough for deletions, a 3px left state stripe plus opacity for card state, a 2px accent underline for active tabs — so meaning never rests on hue alone.
- **Do** express theming through the semantic tokens (`--bg`, `--bg-input`, `--bg-output`, `--bg-raised`, `--border`, `--text*`, `--accent`, `--selection`, `--danger`, `--diff-*`, `--lint-*`); keep both themes in sync and let the system preference pick.
- **Do** honor `prefers-reduced-motion` by disabling the caret blink and state transitions.

### Don't:
- **Don't** add shadows to cards, panes, headers, tabs, or anything that stays in the flow — only overlays float.
- **Don't** introduce a second accent hue, gradients, glows, glass/blur backdrops, or decorative illustrations. (The one gradient — the range-slider track fill, `linear-gradient(to right, var(--accent) 0 var(--progress), var(--border) var(--progress) 100%)` — is functional state, not decoration.)
- **Don't** drift toward SaaS dashboard chrome (KPI tiles, marketing headers), AI-chat styling (bubbles, sparkles, typing dots), or dense pro-IDE toolbars.
- **Don't** use serif, display, or branded typefaces anywhere in the app chrome or writing surfaces.
- **Don't** flood large surfaces with saturated color; keep `--selection` and the diff/lint tints as 0.10–0.26 alpha layers.
- **Don't** use radii above 10px except pills and circles (50%).
- **Don't** use borders thicker than 1px except the active-tab 2px underline, card state 3px left stripe, and 2px focus outline.
