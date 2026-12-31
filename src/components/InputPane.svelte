<script lang="ts">
  import { onMount } from "svelte";
  import {
    defaultKeymap,
    history,
    historyKeymap,
    isolateHistory,
  } from "@codemirror/commands";
  import {
    setDiagnostics,
    type Diagnostic as CodeMirrorDiagnostic,
  } from "@codemirror/lint";
  import { EditorState } from "@codemirror/state";
  import {
    EditorView,
    drawSelection,
    keymap,
    placeholder,
    type ViewUpdate,
  } from "@codemirror/view";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { lint } from "$lib/api";
  import { validateDroppedFile } from "$lib/file-drop";
  import { app } from "$lib/stores/app.svelte";
  import type { Diagnostic } from "$lib/types";

  const DEBOUNCE_MS = 300;

  let host: HTMLDivElement;
  let view: EditorView | null = null;
  let mounted = $state(false);
  let dragOver = $state(false);
  let lintTimer: ReturnType<typeof setTimeout> | undefined;
  let requestSequence = 0;
  let activeRequest = 0;

  const editorTheme = EditorView.theme({
    "&": {
      height: "100%",
      backgroundColor: "transparent",
      color: "var(--text)",
      fontSize: "19px",
    },
    ".cm-scroller": {
      fontFamily: "inherit",
      lineHeight: "1.6",
    },
    ".cm-content": {
      padding: "28px 32px",
      caretColor: "var(--accent)",
      minHeight: "100%",
    },
    ".cm-line": {
      padding: "0",
    },
    "&.cm-focused": {
      outline: "none",
    },
    ".cm-placeholder": {
      color: "var(--text-faint)",
    },
    ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground":
      {
        backgroundColor: "var(--selection)",
      },
    ".cm-cursor, .cm-dropCursor": {
      borderLeftColor: "var(--accent)",
    },
    ".cm-lintRange, .cm-lintRange.cm-lintRange-error, .cm-lintRange.cm-lintRange-warning, .cm-lintRange.cm-lintRange-info, .cm-lintRange.cm-lintRange-hint":
      {
        backgroundImage: "none",
        textDecorationLine: "underline",
        textDecorationStyle: "wavy",
        textDecorationSkipInk: "none",
        textUnderlineOffset: "3px",
        textDecorationThickness: "1.5px",
        paddingBottom: "0",
      },
    ".cm-lintRange-active": {
      backgroundColor: "var(--selection)",
    },
    ".cm-lintRange.cm-lp-diag-spelling": {
      textDecorationColor: "var(--lint-spelling)",
    },
    ".cm-lintRange.cm-lp-diag-grammar": {
      textDecorationColor: "var(--lint-grammar)",
    },
    ".cm-lintRange.cm-lp-diag-punctuation": {
      textDecorationColor: "var(--lint-punctuation)",
    },
    ".cm-lintRange.cm-lp-diag-style": {
      textDecorationColor: "var(--lint-style)",
    },
    ".cm-tooltip": {
      backgroundColor: "var(--bg-raised)",
      border: "1px solid var(--border)",
      borderRadius: "6px",
      color: "var(--text)",
      boxShadow: "0 4px 16px rgba(0, 0, 0, 0.25)",
      overflow: "hidden",
    },
    ".cm-tooltip-lint": {
      padding: "0",
      margin: "0",
      listStyle: "none",
    },
    ".cm-tooltip .cm-diagnostic": {
      fontFamily: "inherit",
      fontSize: "13px",
      lineHeight: "1.45",
      padding: "8px 10px",
      maxWidth: "360px",
      display: "block",
      whiteSpace: "pre-wrap",
    },
    ".cm-tooltip .cm-diagnostic-error, .cm-tooltip .cm-diagnostic-warning, .cm-tooltip .cm-diagnostic-info, .cm-tooltip .cm-diagnostic-hint":
      {
        borderLeft: "none",
      },
    ".cm-tooltip .cm-diagnosticAction": {
      fontFamily: "inherit",
      fontSize: "12px",
      lineHeight: "1.35",
      border: "1px solid var(--border)",
      padding: "3px 8px",
      marginTop: "6px",
      marginLeft: "0",
      marginRight: "6px",
      backgroundColor: "var(--bg)",
      color: "var(--text)",
      borderRadius: "5px",
      cursor: "pointer",
      whiteSpace: "normal",
      textAlign: "left",
    },
    ".cm-tooltip .cm-diagnosticAction:hover": {
      backgroundColor: "var(--selection)",
      borderColor: "var(--accent)",
    },
    ".cm-tooltip .cm-diagnosticSource": {
      fontSize: "11px",
      opacity: "0.7",
      marginTop: "6px",
    },
  });

  const updateListener = EditorView.updateListener.of((update: ViewUpdate) => {
    if (update.docChanged) {
      app.setInputText(update.state.doc.toString());
      scheduleLint();
    }
    if (update.selectionSet || update.docChanged) {
      const sel = update.state.selection.main;
      app.setInputSelection(sel.from, sel.to);
    }
  });

  function clearDiagnostics(editor: EditorView): void {
    editor.dispatch(setDiagnostics(editor.state, []));
  }

  function applyDiagnostics(editor: EditorView, diagnostics: Diagnostic[]): void {
    const docLength = editor.state.doc.length;
    const codeMirrorDiagnostics: CodeMirrorDiagnostic[] = diagnostics.map((diagnostic) => {
      const from = Math.max(0, Math.min(diagnostic.start, docLength));
      const to = Math.max(from, Math.min(diagnostic.end, docLength));
      const severity =
        diagnostic.severity === "error"
          ? "error"
          : diagnostic.severity === "warning"
            ? "warning"
            : "info";
      const source =
        diagnostic.source === "vale"
          ? diagnostic.rule
            ? `Vale · ${diagnostic.rule}`
            : "Vale"
          : diagnostic.source === "languagetool"
            ? diagnostic.rule
              ? `LanguageTool · ${diagnostic.rule}`
              : "LanguageTool"
            : "Harper";
      const actions = diagnostic.suggestions.map((suggestion) => ({
        name: suggestion.label,
        apply(targetView: EditorView, actionFrom: number, actionTo: number) {
          targetView.dispatch({
            changes: { from: actionFrom, to: actionTo, insert: suggestion.replacement },
            selection: { anchor: actionFrom + suggestion.replacement.length },
          });
          targetView.focus();
        },
      }));
      if (
        (diagnostic.source === "harper" ||
          diagnostic.source === "languagetool") &&
        diagnostic.category === "spelling"
      ) {
        const flagged = editor.state.doc.sliceString(from, to).trim();
        if (
          flagged.length >= 2 &&
          !/\s/.test(flagged) &&
          /\p{L}/u.test(flagged) &&
          !app.dictionaryHas(flagged)
        ) {
          actions.push({
            name: `Add “${flagged}” to dictionary`,
            apply() {
              void app.addToDictionary(flagged);
            },
          });
        }
      }
      return {
        from,
        to,
        severity,
        markClass: `cm-lp-diag-${diagnostic.category}`,
        source,
        message: diagnostic.message,
        actions,
      };
    });
    editor.dispatch(setDiagnostics(editor.state, codeMirrorDiagnostics));
  }

  function cancelPending(): void {
    if (lintTimer !== undefined) {
      clearTimeout(lintTimer);
      lintTimer = undefined;
    }
    activeRequest = ++requestSequence;
    app.setLinting(false);
  }

  function scheduleLint(): void {
    cancelPending();
    const token = activeRequest;
    lintTimer = setTimeout(() => {
      lintTimer = undefined;
      void runLint(token);
    }, DEBOUNCE_MS);
  }

  async function runLint(token: number): Promise<void> {
    const editor = view;
    if (!editor) {
      return;
    }

    const text = editor.state.doc.toString();
    if (text.trim().length === 0) {
      clearDiagnostics(editor);
      app.setLintCounts(0, 0);
      return;
    }

    const settings = app.settings;
    if (!settings) {
      return;
    }

    app.setLinting(true);
    try {
      const result = await lint(text, settings);
      if (token !== activeRequest || view !== editor) {
        return;
      }
      if (editor.state.doc.toString() !== text) {
        return;
      }

      applyDiagnostics(editor, result.diagnostics);
      let harperCount = 0;
      let valeCount = 0;
      let languagetoolCount = 0;
      for (const diagnostic of result.diagnostics) {
        if (diagnostic.source === "harper") {
          harperCount += 1;
        } else if (diagnostic.source === "languagetool") {
          languagetoolCount += 1;
        } else {
          valeCount += 1;
        }
      }
      app.setLintResult(
        harperCount,
        valeCount,
        result.valeNotice ?? null,
        languagetoolCount,
        result.languagetoolNotice ?? null,
      );
    } catch (error) {
      if (token !== activeRequest || view !== editor) {
        return;
      }
      console.error("Lint failed", error);
      app.setLintResult(
        0,
        0,
        "Linters couldn't run. Check the settings and try again.",
      );
    } finally {
      if (token === activeRequest) {
        app.setLinting(false);
      }
    }
  }

  function runLintNow(): void {
    if (!mounted || !view) {
      return;
    }
    cancelPending();
    const token = activeRequest;
    void runLint(token);
  }

  let handledLintNonce = app.lintNonce;
  let handledFocusNonce = app.focusInputNonce;

  $effect(() => {
    // Mirror external changes (paste button, Ctrl+Shift+V, Clear, Apply to input,
    // file drop) into the editor as one isolated undoable transaction.
    const text = app.inputText;
    if (!mounted || !view) {
      return;
    }
    if (view.state.doc.toString() === text) {
      return;
    }
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
      annotations: isolateHistory.of("full"),
    });
  });

  $effect(() => {
    const nonce = app.focusInputNonce;
    if (nonce === handledFocusNonce) {
      return;
    }
    handledFocusNonce = nonce;
    if (mounted && view) {
      view.focus();
    }
  });

  $effect(() => {
    // Re-run lint when the settings change.
    void app.settings;
    if (!mounted || !view) {
      return;
    }
    scheduleLint();
  });

  $effect(() => {
    // The Proofread button asks for an immediate lint pass.
    const nonce = app.lintNonce;
    if (nonce === handledLintNonce) {
      return;
    }
    handledLintNonce = nonce;
    runLintNow();
  });

  function onDomDragOver(event: DragEvent): void {
    if (event.dataTransfer?.types.includes("Files")) {
      event.preventDefault();
      dragOver = true;
    }
  }

  function onDomDragLeave(event: DragEvent): void {
    const related = event.relatedTarget as Node | null;
    if (!related || !(event.currentTarget as HTMLElement).contains(related)) {
      dragOver = false;
    }
  }

  async function onDomDrop(event: DragEvent): Promise<void> {
    const files = event.dataTransfer?.files;
    if (!files || files.length === 0) {
      dragOver = false;
      return;
    }
    event.preventDefault();
    dragOver = false;
    const file = files[0];
    const invalid = validateDroppedFile(file.name, file.size);
    if (invalid) {
      app.error = invalid;
      return;
    }
    try {
      const text = await file.text();
      app.pasteDroppedText(text);
    } catch {
      app.error = "Couldn't read that file.";
    }
  }

  onMount(() => {
    const editor = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: app.inputText,
        extensions: [
          history(),
          drawSelection(),
          EditorView.lineWrapping,
          keymap.of([...defaultKeymap, ...historyKeymap]),
          placeholder("Start typing some text…"),
          updateListener,
          editorTheme,
        ],
      }),
    });
    view = editor;
    mounted = true;

    let unlistenDrop: (() => void) | undefined;
    let destroyed = false;
    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          const payload = event.payload;
          if (payload.type === "enter" || payload.type === "over") {
            dragOver = true;
          } else if (payload.type === "leave") {
            dragOver = false;
          } else if (payload.type === "drop") {
            dragOver = false;
            const firstPath = payload.paths[0];
            if (firstPath) {
              void app.pasteFromDroppedFile(firstPath);
            }
          }
        })
        .then((stop) => {
          if (destroyed) {
            stop();
          } else {
            unlistenDrop = stop;
          }
        })
        .catch(() => {});
    } catch {
      // Running outside Tauri webview (e.g. vite dev in a browser): DOM drop handles it.
    }

    return () => {
      destroyed = true;
      mounted = false;
      dragOver = false;
      unlistenDrop?.();
      cancelPending();
      editor.destroy();
      view = null;
    };
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="editor {dragOver ? 'drag-over' : ''}"
  ondragover={onDomDragOver}
  ondragleave={onDomDragLeave}
  ondrop={(event) => void onDomDrop(event)}
>
  <div class="editor-host" bind:this={host}></div>
  {#if dragOver}
    <div class="drop-overlay" aria-hidden="true">
      <span class="drop-pill">Drop a .txt or .md file to paste</span>
    </div>
  {/if}
</div>

<style>
  .editor {
    position: relative;
    height: 100%;
    min-height: 0;
  }

  .editor-host {
    height: 100%;
    min-height: 0;
  }

  .editor :global(.cm-editor) {
    height: 100%;
  }

  .drop-overlay {
    position: absolute;
    inset: 10px;
    z-index: 8;
    display: grid;
    place-items: center;
    border: 1.5px dashed var(--accent);
    border-radius: 6px;
    background: var(--selection);
    pointer-events: none;
  }

  .drop-pill {
    padding: 6px 12px;
    border: 1px solid var(--accent);
    border-radius: 6px;
    background: var(--bg-raised);
    color: var(--text);
    font-size: 13px;
    font-weight: 500;
  }
</style>
