//! Pure metrics for the opt-in evaluation runner over `samples/eval/`.
//!
//! Sentence changes are measured with the app's own sentence splitter and a
//! Myers diff. Paragraph breaks lost compares blank-line paragraph counts.

use std::collections::BTreeSet;

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::analysis::stats::{split_paragraphs, split_sentences};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentenceComparison {
    pub original_sentences: usize,
    pub candidate_sentences: usize,
    /// Original sentence indices (0-based) that were replaced or removed.
    pub changed_original: Vec<usize>,
}

impl SentenceComparison {
    pub fn changed_count(&self) -> usize {
        self.changed_original.len()
    }

    pub fn changed_set(&self) -> BTreeSet<usize> {
        self.changed_original.iter().copied().collect()
    }
}

/// Compare the sentences of `original` and `candidate`.
///
/// A replaced or deleted original sentence counts as changed; an inserted
/// candidate sentence has no original index and does not add one here.
pub fn compare_sentences(original: &str, candidate: &str) -> SentenceComparison {
    let original_sentences = split_sentences(original);
    let candidate_sentences = split_sentences(candidate);
    let ops = capture_diff_slices(Algorithm::Myers, &original_sentences, &candidate_sentences);
    let mut changed_original = Vec::new();
    for op in ops {
        match op {
            DiffOp::Replace {
                old_index, old_len, ..
            }
            | DiffOp::Delete {
                old_index, old_len, ..
            } => {
                changed_original.extend(old_index..old_index + old_len);
            }
            DiffOp::Equal { .. } | DiffOp::Insert { .. } => {}
        }
    }
    SentenceComparison {
        original_sentences: original_sentences.len(),
        candidate_sentences: candidate_sentences.len(),
        changed_original,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphComparison {
    pub original: usize,
    pub corrected: usize,
    pub lost: usize,
}

pub fn compare_paragraphs(original: &str, corrected: &str) -> ParagraphComparison {
    let original_count = split_paragraphs(original).len();
    let corrected_count = split_paragraphs(corrected).len();
    ParagraphComparison {
        original: original_count,
        corrected: corrected_count,
        lost: original_count.saturating_sub(corrected_count),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferenceOverlap {
    pub model_changed: usize,
    pub reference_changed: usize,
    pub shared: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongCaseMetrics {
    pub sentences: SentenceComparison,
    pub reference: Option<SentenceComparison>,
    pub paragraphs: ParagraphComparison,
}

impl LongCaseMetrics {
    pub fn reference_overlap(&self) -> Option<ReferenceOverlap> {
        let reference = self.reference.as_ref()?;
        let model_changed = self.sentences.changed_set();
        let reference_changed = reference.changed_set();
        Some(ReferenceOverlap {
            model_changed: model_changed.len(),
            reference_changed: reference_changed.len(),
            shared: model_changed.intersection(&reference_changed).count(),
        })
    }
}

pub fn evaluate_long_case(
    original: &str,
    corrected: &str,
    reference: Option<&str>,
) -> LongCaseMetrics {
    LongCaseMetrics {
        sentences: compare_sentences(original, corrected),
        reference: reference.map(|text| compare_sentences(original, text)),
        paragraphs: compare_paragraphs(original, corrected),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_text_has_no_changed_sentences_or_lost_paragraphs() {
        let text = "One. Two. Three.\n\nFour.";
        let metrics = evaluate_long_case(text, text, Some(text));
        assert_eq!(metrics.sentences.original_sentences, 4);
        assert_eq!(metrics.sentences.candidate_sentences, 4);
        assert_eq!(metrics.sentences.changed_count(), 0);
        assert_eq!(metrics.paragraphs.lost, 0);
        assert_eq!(metrics.paragraphs.original, 2);
        assert_eq!(metrics.paragraphs.corrected, 2);
        let overlap = metrics.reference_overlap().unwrap();
        assert_eq!(overlap.model_changed, 0);
        assert_eq!(overlap.reference_changed, 0);
        assert_eq!(overlap.shared, 0);
    }

    #[test]
    fn sentence_changes_report_original_indices() {
        let original = "One. Two. Three. Four.";
        let corrected = "One. Two fixed. Three. Four.";
        let comparison = compare_sentences(original, corrected);
        assert_eq!(comparison.candidate_sentences, 4);
        assert_eq!(comparison.changed_original, vec![1]);
        assert_eq!(comparison.changed_count(), 1);
    }

    #[test]
    fn removed_and_split_sentences_are_counted_on_the_original_side() {
        let original = "One. Two. Three. Four.";
        let removed = compare_sentences(original, "One. Three. Four.");
        assert_eq!(removed.changed_original, vec![1]);
        assert_eq!(removed.candidate_sentences, 3);

        let split = compare_sentences("One. Two words. Three.", "One. Two. Words. Three.");
        assert_eq!(split.changed_original, vec![1]);
        assert_eq!(split.candidate_sentences, 4);
    }

    #[test]
    fn inserted_sentence_does_not_change_an_original_index() {
        let comparison = compare_sentences("One. Two.", "One. Extra. Two.");
        assert_eq!(comparison.changed_original, Vec::<usize>::new());
        assert_eq!(comparison.candidate_sentences, 3);
    }

    #[test]
    fn reference_overlap_uses_shared_original_sentence_indices() {
        let original = "One. Two. Three. Four.";
        let corrected = "One changed. Two. Three. Four.";
        let reference = "One changed. Two. Three changed. Four.";
        let metrics = evaluate_long_case(original, corrected, Some(reference));
        let overlap = metrics.reference_overlap().unwrap();
        assert_eq!(overlap.model_changed, 1);
        assert_eq!(overlap.reference_changed, 2);
        assert_eq!(overlap.shared, 1);
    }

    #[test]
    fn lost_paragraph_breaks_count_removed_blank_line_separators() {
        let comparison = compare_paragraphs("A.\n\nB.\n\nC.", "A.\n\nB. C.");
        assert_eq!(comparison.original, 3);
        assert_eq!(comparison.corrected, 2);
        assert_eq!(comparison.lost, 1);

        let added = compare_paragraphs("A.\n\nB.", "A.\n\n\nB.");
        assert_eq!(added.original, 2);
        assert_eq!(added.corrected, 2);
        assert_eq!(added.lost, 0);
    }
}
