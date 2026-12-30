//! Sentence-indexed sparse editing for Stage 3 variant (g).
//!
//! Splits a chunk into exact byte-range sentences, numbers them `[1]`, `[2]`,
//! ..., asks the model for JSON `{"edits":[{"id":1,"text":"..."}]}`, and
//! applies only the edited sentences back onto the original chunk string so
//! every untouched sentence and every separator byte stays identical.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::chunking::sentence_byte_spans;
use proofread_lib::llm::stream::{strip_fences, strip_think_blocks};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedSentence {
    /// 1-based sentence id presented to the model.
    pub id: usize,
    /// Exact byte range inside the original chunk text.
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedChunk {
    pub original: String,
    pub sentences: Vec<IndexedSentence>,
}

impl IndexedChunk {
    /// Split `chunk` into numbered sentence spans, preserving paragraph breaks
    /// when rendering the numbered prompt block.
    pub fn from_chunk(chunk: &str) -> Self {
        let mut raw_spans = sentence_byte_spans(chunk);
        if raw_spans.is_empty() && !chunk.trim().is_empty() {
            let trimmed_start = chunk.trim_start();
            let start = chunk.len() - trimmed_start.len();
            let core = trimmed_start.trim_end();
            raw_spans.push(start..start + core.len());
        }
        let sentences = raw_spans
            .into_iter()
            .enumerate()
            .map(|(index, range)| IndexedSentence {
                id: index + 1,
                text: chunk[range.clone()].to_owned(),
                range,
            })
            .collect();
        Self {
            original: chunk.to_owned(),
            sentences,
        }
    }

    /// Format the numbered editable text for the `<text>` block, keeping blank
    /// lines where the original had paragraph breaks.
    pub fn render_numbered(&self) -> String {
        let mut out = String::new();
        for (index, sentence) in self.sentences.iter().enumerate() {
            if index > 0 {
                let between = &self.original[self.sentences[index - 1].range.end..sentence.range.start];
                if between.contains("\n\n") || between.contains("\r\n\r\n") {
                    out.push_str("\n\n");
                } else {
                    out.push('\n');
                }
            }
            out.push_str(&format!("[{}] {}", sentence.id, sentence.text));
        }
        out
    }

    /// Reconstruct the chunk with only the specified sentence replacements
    /// applied. Untouched sentences and all separators remain byte-identical.
    pub fn apply_edits(&self, edits: &BTreeMap<usize, String>) -> Result<String, String> {
        let mut out = String::with_capacity(self.original.len());
        let mut cursor = 0usize;
        for sentence in &self.sentences {
            out.push_str(&self.original[cursor..sentence.range.start]);
            if let Some(replacement) = edits.get(&sentence.id) {
                out.push_str(replacement);
            } else {
                out.push_str(&self.original[sentence.range.clone()]);
            }
            cursor = sentence.range.end;
        }
        out.push_str(&self.original[cursor..]);
        Ok(out)
    }
}

/// JSON schema for `response_format: json_schema` in variant (g).
pub fn sparse_edits_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["edits"],
        "properties": {
            "edits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "text"],
                    "properties": {
                        "id": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "1-based sentence number from <text>."
                        },
                        "text": {
                            "type": "string",
                            "description": "The full corrected sentence without the [id] prefix."
                        }
                    }
                }
            }
        }
    })
}

#[derive(Debug, Deserialize)]
struct SparseEditsPayload {
    edits: Vec<SparseEditEntry>,
}

#[derive(Debug, Deserialize)]
struct SparseEditEntry {
    id: usize,
    text: String,
}

fn extract_first_json_object(raw: &str) -> Option<&str> {
    let start = raw.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in raw[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&raw[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Strip an accidentally echoed `[N] ` prefix if the model copied the number tag
/// into `edit.text`.
fn strip_echoed_id_prefix(id: usize, text: &str) -> String {
    let trimmed = text.trim();
    let tag = format!("[{id}]");
    if let Some(rest) = trimmed.strip_prefix(&tag) {
        return rest.trim_start().to_owned();
    }
    trimmed.to_owned()
}

/// Parse and validate a sparse-edits JSON reply against `sentence_count`.
pub fn parse_sparse_edits(raw: &str, sentence_count: usize) -> Result<BTreeMap<usize, String>, String> {
    let (without_think, _) = strip_think_blocks(raw);
    let (without_fences, _) = strip_fences(&without_think);
    let candidate = extract_first_json_object(&without_fences).unwrap_or(without_fences.trim());
    let payload: SparseEditsPayload = serde_json::from_str(candidate)
        .map_err(|error| format!("sparse edits reply was not valid JSON: {error}"))?;

    let mut edits = BTreeMap::new();
    for entry in payload.edits {
        if entry.id == 0 || entry.id > sentence_count {
            return Err(format!(
                "sparse edits reply referenced out-of-range sentence id {} (expected 1..={sentence_count})",
                entry.id
            ));
        }
        let cleaned = strip_echoed_id_prefix(entry.id, &entry.text);
        if cleaned.is_empty() {
            return Err(format!(
                "sparse edits reply returned an empty replacement for sentence {}",
                entry.id
            ));
        }
        if edits.insert(entry.id, cleaned).is_some() {
            return Err(format!(
                "sparse edits reply included duplicate sentence id {}",
                entry.id
            ));
        }
    }
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_edits_roundtrip_preserves_every_byte() {
        let chunk = "First sentence.  Second sentence!\n\nThird paragraph sentence.";
        let indexed = IndexedChunk::from_chunk(chunk);
        assert_eq!(indexed.sentences.len(), 3);
        let rendered = indexed.render_numbered();
        assert_eq!(
            rendered,
            "[1] First sentence.\n[2] Second sentence!\n\n[3] Third paragraph sentence."
        );
        let edits = parse_sparse_edits(r#"{"edits":[]}"#, indexed.sentences.len()).unwrap();
        assert_eq!(indexed.apply_edits(&edits).unwrap(), chunk);
    }

    #[test]
    fn editing_one_sentence_preserves_all_others_and_separators() {
        let chunk = "One.\n\nTwo has a typo.  Three stays untouched.";
        let indexed = IndexedChunk::from_chunk(chunk);
        let raw = "```json\n{\"edits\":[{\"id\":2,\"text\":\"[2] Two is fixed.\"}]}\n```";
        let edits = parse_sparse_edits(raw, indexed.sentences.len()).unwrap();
        let rebuilt = indexed.apply_edits(&edits).unwrap();
        assert_eq!(rebuilt, "One.\n\nTwo is fixed.  Three stays untouched.");
    }

    #[test]
    fn invalid_ids_duplicates_and_empty_text_are_rejected() {
        assert!(parse_sparse_edits(r#"{"edits":[{"id":0,"text":"x"}]}"#, 2).is_err());
        assert!(parse_sparse_edits(r#"{"edits":[{"id":3,"text":"x"}]}"#, 2).is_err());
        assert!(parse_sparse_edits(r#"{"edits":[{"id":1,"text":"   "}]}"#, 2).is_err());
        assert!(
            parse_sparse_edits(
                r#"{"edits":[{"id":1,"text":"a"},{"id":1,"text":"b"}]}"#,
                2
            )
            .is_err()
        );
        assert!(parse_sparse_edits("not json at all", 2).is_err());
    }
}
