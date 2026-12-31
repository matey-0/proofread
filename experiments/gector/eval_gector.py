#!/usr/bin/env python3
"""Standalone Stage 9 Track B evaluation harness for a local GECToR model.

Lives strictly outside `src-tauri/` so GECToR can be benchmarked on
`samples/eval/` before adding any runtime dependency or model weights to the
desktop app.

Evaluates two concrete roles against the Stage 7 Gemma 4 26B baseline:
  1. Fast high-recall pre-scanner / sentence router (< 500 ms target on
     `essay.txt`): measures sentence-level recall of Stage 7 Gemma edits (and
     `essay.kagi2.txt` edits), skipped-sentence fraction, and projected speedup.
  2. Second-opinion verifier: measures candidate catches on sentences Gemma
     left unchanged vs. false-positive rate on clean sentences (`gadfly.txt`,
     `trap-*`, `protected-*`, clean sentences of long drafts).

HTTP contract for `--adapter http` (`POST <url>`, JSON):
  Request:  {"sentences": ["Sentence one.", "Sentence two."]}
  Response: {"results": [{"sentence": "Sentence one.", "corrected": "Sentence one.", "changed": false, "edits": []}]}
            (or simply {"corrected": ["Sentence one.", "Sentence two."]})
"""

from __future__ import annotations

import argparse
import dataclasses
import difflib
import json
import pathlib
import re
import sys
import time
import urllib.request
from typing import Callable, Iterable, Sequence

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
EVAL_DIR = REPO_ROOT / "samples" / "eval"
STAGE7_LONG_DIR = EVAL_DIR / "out" / "stage7-long"

SHORT_CASES: list[dict[str, object]] = [
    {"id": "tiths-sentence", "text": "tiths is a sentence.", "expect_change": True},
    {"id": "tiths-sentince", "text": "tiths is a sentince.", "expect_change": True},
    {
        "id": "big-teset",
        "text": "big teset. im curious if this works well or not.",
        "expect_change": True,
    },
    {"id": "meat-noon", "text": "We will meat at noon tomorrow", "expect_change": True},
    {
        "id": "apples-pears-plums",
        "text": "We bought apples, pears, plums.",
        "expect_change": False,
    },
    {
        "id": "no-fuss",
        "text": "No fuss. No drama. Just the work.",
        "expect_change": False,
    },
    {
        "id": "trap-not-very-good",
        "text": "I looked at them and saw that they were not very good.",
        "expect_change": False,
    },
    {
        "id": "trap-noun-layout",
        "text": "The clean layout makes the dashboard easy to scan.",
        "expect_change": False,
    },
    {
        "id": "trap-later-then",
        "text": "The meeting adjourned, and a few hours later then moved online.",
        "expect_change": True,
    },
    {
        "id": "protected-quote-us",
        "text": '"The color palette feels bold," she wrote in her notebook.',
        "expect_change": False,
    },
    {
        "id": "protected-url-number",
        "text": "See https://example.com/teh-guide for 1000 samples from 2024.",
        "expect_change": False,
    },
    {
        "id": "repair-broken-parallel",
        "text": "The report aims to cut costs, improving speed, and that quality stays high.",
        "expect_change": True,
    },
    {
        "id": "repair-agreement",
        "text": "The list of items on the table were missing its final page.",
        "expect_change": True,
    },
]

LONG_SAMPLES = ["aif", "cheese", "gadfly", "spoon", "essay"]

_SENTENCE_SPLIT_RE = re.compile(r"(?<=[.!?])\s+(?=[A-Z\"'“‘(])|\n\s*\n+")


def split_sentences(text: str) -> list[str]:
    """Deterministic lightweight sentence splitter aligned for benchmarking."""
    out: list[str] = []
    for para in re.split(r"\n\s*\n+", text.strip()):
        para = para.strip()
        if not para:
            continue
        for part in re.split(r"(?<=[.!?])\s+", para):
            s = part.strip()
            if s:
                out.append(s)
    return out


def align_changed_sentence_indices(original_text: str, revised_text: str) -> set[int]:
    """Return 0-based indices of sentences in `original_text` changed in `revised_text`."""
    orig_sents = split_sentences(original_text)
    rev_sents = split_sentences(revised_text)
    matcher = difflib.SequenceMatcher(None, orig_sents, rev_sents, autojunk=False)
    changed: set[int] = set()
    for tag, i1, i2, _j1, _j2 in matcher.get_opcodes():
        if tag != "equal":
            changed.update(range(i1, i2))
    return changed


@dataclasses.dataclass
class SentencePrediction:
    original: str
    corrected: str
    changed: bool


def predict_http(url: str, sentences: Sequence[str], timeout: float = 60.0) -> list[SentencePrediction]:
    payload = json.dumps({"sentences": list(sentences)}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        body = json.loads(resp.read().decode("utf-8"))

    if isinstance(body, dict) and isinstance(body.get("results"), list):
        items = body["results"]
        if len(items) != len(sentences):
            raise ValueError(f"Expected {len(sentences)} results, got {len(items)}")
        preds: list[SentencePrediction] = []
        for orig, item in zip(sentences, items):
            corrected = str(item.get("corrected", orig))
            changed = bool(item.get("changed", corrected.strip() != orig.strip()))
            preds.append(SentencePrediction(orig, corrected, changed))
        return preds

    if isinstance(body, dict) and isinstance(body.get("corrected"), list):
        items = body["corrected"]
        if len(items) != len(sentences):
            raise ValueError(f"Expected {len(sentences)} corrected items, got {len(items)}")
        return [
            SentencePrediction(orig, str(corr), str(corr).strip() != orig.strip())
            for orig, corr in zip(sentences, items)
        ]

    raise ValueError("GECToR response must contain either 'results' or 'corrected' list")


def predict_mock(sentences: Sequence[str]) -> list[SentencePrediction]:
    """Deterministic toy adapter for harness self-tests only."""
    replacements = {
        "tiths": "This",
        "sentince": "sentence",
        "teset": "test",
        "meat": "meet",
        "were missing": "was missing",
        "later then": "later",
    }
    preds: list[SentencePrediction] = []
    for orig in sentences:
        corr = orig
        for bad, good in replacements.items():
            corr = re.sub(rf"\b{re.escape(bad)}\b", good, corr)
        preds.append(SentencePrediction(orig, corr, corr != orig))
    return preds


@dataclasses.dataclass
class LongSampleReport:
    name: str
    total_sentences: int
    elapsed_ms: float
    flagged_sentences: int
    gemma_changed_sentences: int
    router_recalled_gemma: int
    router_missed_gemma: list[str]
    kagi_changed_sentences: int | None
    router_recalled_kagi: int | None
    extra_verifier_flags: list[tuple[str, str]]

    @property
    def gemma_recall(self) -> float:
        if self.gemma_changed_sentences == 0:
            return 1.0
        return self.router_recalled_gemma / self.gemma_changed_sentences

    @property
    def skipped_fraction(self) -> float:
        if self.total_sentences == 0:
            return 0.0
        return 1.0 - (self.flagged_sentences / self.total_sentences)

    @property
    def projected_speedup(self) -> float:
        # Rough upper bound assuming Gemma runtime scales linearly with routed sentences.
        active = max(1, self.flagged_sentences)
        return self.total_sentences / active if self.total_sentences > 0 else 1.0


def evaluate_short_cases(
    predictor: Callable[[Sequence[str]], list[SentencePrediction]],
) -> dict[str, object]:
    sentences = [str(c["text"]) for c in SHORT_CASES]
    t0 = time.perf_counter()
    preds = predictor(sentences)
    elapsed_ms = (time.perf_counter() - t0) * 1000.0

    tp = fp = tn = fn = 0
    rows = []
    for case, pred in zip(SHORT_CASES, preds):
        expect_change = bool(case["expect_change"])
        if expect_change and pred.changed:
            tp += 1
        elif not expect_change and pred.changed:
            fp += 1
        elif not expect_change and not pred.changed:
            tn += 1
        else:
            fn += 1
        rows.append(
            {
                "id": case["id"],
                "expect_change": expect_change,
                "flagged": pred.changed,
                "corrected": pred.corrected,
            }
        )
    return {
        "elapsed_ms": elapsed_ms,
        "tp": tp,
        "fp": fp,
        "tn": tn,
        "fn": fn,
        "rows": rows,
    }


def evaluate_long_sample(
    name: str,
    predictor: Callable[[Sequence[str]], list[SentencePrediction]],
    eval_dir: pathlib.Path = EVAL_DIR,
    baseline_dir: pathlib.Path = STAGE7_LONG_DIR,
) -> LongSampleReport:
    orig_text = (eval_dir / f"{name}.txt").read_text(encoding="utf-8")
    orig_sents = split_sentences(orig_text)

    t0 = time.perf_counter()
    preds = predictor(orig_sents)
    elapsed_ms = (time.perf_counter() - t0) * 1000.0

    flagged_indices = {i for i, pred in enumerate(preds) if pred.changed}

    guarded_path = baseline_dir / f"{name}.run1.guarded.txt"
    gemma_changed: set[int] = set()
    if guarded_path.exists():
        gemma_changed = align_changed_sentence_indices(
            orig_text, guarded_path.read_text(encoding="utf-8")
        )

    kagi_path = eval_dir / f"{name}.kagi2.txt"
    kagi_changed: set[int] | None = None
    recalled_kagi: int | None = None
    if kagi_path.exists():
        kagi_changed = align_changed_sentence_indices(
            orig_text, kagi_path.read_text(encoding="utf-8")
        )
        recalled_kagi = len(flagged_indices & kagi_changed)

    recalled_gemma = len(flagged_indices & gemma_changed)
    missed_gemma = [orig_sents[i] for i in sorted(gemma_changed - flagged_indices)]
    extra_verifier_flags = [
        (orig_sents[i], preds[i].corrected)
        for i in sorted(flagged_indices - gemma_changed)
    ]

    return LongSampleReport(
        name=name,
        total_sentences=len(orig_sents),
        elapsed_ms=elapsed_ms,
        flagged_sentences=len(flagged_indices),
        gemma_changed_sentences=len(gemma_changed),
        router_recalled_gemma=recalled_gemma,
        router_missed_gemma=missed_gemma,
        kagi_changed_sentences=len(kagi_changed) if kagi_changed is not None else None,
        router_recalled_kagi=recalled_kagi,
        extra_verifier_flags=extra_verifier_flags,
    )


def format_markdown_report(
    short_summary: dict[str, object],
    long_reports: Iterable[LongSampleReport],
) -> str:
    lines: list[str] = ["# Stage 9 Track B — GECToR Standalone Trial Report", ""]
    lines.append("## 1. Short cases (13 cases)")
    lines.append(
        f"- TP={short_summary['tp']} FP={short_summary['fp']} "
        f"TN={short_summary['tn']} FN={short_summary['fn']} "
        f"({short_summary['elapsed_ms']:.1f} ms)"
    )
    lines.append("")
    lines.append("| Case | Expect change | GECToR flagged | GECToR output |")
    lines.append("| --- | --- | --- | --- |")
    for row in short_summary["rows"]:  # type: ignore[index]
        lines.append(
            f"| `{row['id']}` | {row['expect_change']} | {row['flagged']} | `{row['corrected']}` |"
        )

    lines.extend(["", "## 2. Long samples (Role 1 Router + Role 2 Verifier)", ""])
    lines.append(
        "| Sample | Sentences | Latency | Flagged | Skipped | Projected speedup | Gemma recall | Kagi2 recall | Extra verifier flags |"
    )
    lines.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for r in long_reports:
        kagi_col = (
            f"{r.router_recalled_kagi}/{r.kagi_changed_sentences} ({100.0 * r.router_recalled_kagi / max(1, r.kagi_changed_sentences):.1f}%)"
            if r.kagi_changed_sentences is not None and r.router_recalled_kagi is not None
            else "n/a"
        )
        lines.append(
            f"| `{r.name}.txt` | {r.total_sentences} | {r.elapsed_ms:.1f} ms | "
            f"{r.flagged_sentences} | {100.0 * r.skipped_fraction:.1f}% | "
            f"{r.projected_speedup:.2f}x | "
            f"{r.router_recalled_gemma}/{r.gemma_changed_sentences} ({100.0 * r.gemma_recall:.1f}%) | "
            f"{kagi_col} | {len(r.extra_verifier_flags)} |"
        )

    lines.extend(["", "## 3. Acceptance gate check", ""])
    lines.append("- **Role 1 (Router)**: requires `essay.txt` latency < 500 ms, Gemma recall ≥ 95%, and projected speedup ≥ 1.8×.")
    lines.append("- **Role 2 (Verifier)**: requires catching real Gemma misses while keeping `gadfly.txt` and `trap-*` false positives at 0.")
    return "\n".join(lines) + "\n"


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Standalone GECToR evaluation harness")
    parser.add_argument(
        "--adapter",
        choices=["http", "mock"],
        default="http",
        help="Backend adapter: 'http' (local GECToR server) or 'mock' (self-test)",
    )
    parser.add_argument(
        "--url",
        default="http://localhost:8020/check",
        help="Local GECToR HTTP endpoint for --adapter http",
    )
    parser.add_argument("--timeout", type=float, default=60.0)
    parser.add_argument("--out", type=pathlib.Path, default=None, help="Optional markdown output path")
    args = parser.parse_args(argv)

    if args.adapter == "mock":
        predictor: Callable[[Sequence[str]], list[SentencePrediction]] = predict_mock
    else:
        predictor = lambda sents: predict_http(args.url, sents, timeout=args.timeout)

    short_summary = evaluate_short_cases(predictor)
    long_reports = [evaluate_long_sample(name, predictor) for name in LONG_SAMPLES]
    report = format_markdown_report(short_summary, long_reports)

    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(report, encoding="utf-8")
    sys.stdout.write(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
