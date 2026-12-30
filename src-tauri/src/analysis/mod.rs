pub mod consistency;
pub mod readability;
pub mod repetition;
pub mod stats;
pub mod voice;
pub mod words;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use consistency::ConsistencyNote;
use repetition::RepetitionResult;
use stats::Statistics;
use voice::VoiceStats;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LocalAnalysis {
    pub repetition: RepetitionResult,
    pub statistics: Statistics,
    pub voice: VoiceStats,
    #[serde(default)]
    pub consistency: Vec<ConsistencyNote>,
}

/// Compute all local analysis from one text. No LLM or network is involved.
pub fn analyze(text: &str, wpm: Option<u32>) -> LocalAnalysis {
    LocalAnalysis {
        repetition: repetition::analyze(text),
        statistics: stats::statistics(text, wpm),
        voice: voice::analyze(text),
        consistency: consistency::analyze(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_analysis_is_consistent_for_empty_text() {
        let result = analyze("", None);
        assert!(result.repetition.words.is_empty());
        assert!(result.repetition.phrases.is_empty());
        assert_eq!(result.statistics.words, 0);
        assert_eq!(result.voice.passive_sentences, 0);
        assert!(result.consistency.is_empty());
    }
}
