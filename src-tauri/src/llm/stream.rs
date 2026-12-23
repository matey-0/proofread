//! SSE parsing and output cleanup for OpenAI-compatible chat streams.
//!
//! The parser works on bytes so a multi-byte UTF-8 character split across two
//! network chunks is never corrupted. Lines are only decoded once a newline
//! (an ASCII byte) completes them.

use serde::Deserialize;
use serde_json::Value;

use crate::presets::CorrectionLevel;

/// Incremental Server-Sent Events parser.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a network chunk and return the `data` payload of every event that
    /// completed in this chunk.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();

        while let Some(newline) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = self.buffer.drain(..=newline).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.handle_line(&line, &mut events);
        }

        events
    }

    /// Dispatch a trailing event when the connection closes without a final
    /// blank line. Some servers omit it.
    pub fn finish(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let mut line = std::mem::take(&mut self.buffer);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.handle_line(&line, &mut events);
        }
        self.dispatch(&mut events);
        events
    }

    fn handle_line(&mut self, line: &[u8], events: &mut Vec<String>) {
        let Ok(line) = std::str::from_utf8(line) else {
            // Invalid UTF-8 cannot be a valid SSE field; drop the line rather
            // than poisoning the rest of the stream.
            return;
        };

        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let Some((field, value)) = line.split_once(':') else {
            return;
        };
        if field != "data" {
            return;
        }
        let value = value.strip_prefix(' ').unwrap_or(value);
        self.data_lines.push(value.to_owned());
    }

    fn dispatch(&mut self, events: &mut Vec<String>) {
        if self.data_lines.is_empty() {
            return;
        }
        events.push(self.data_lines.join("\n"));
        self.data_lines.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatChunk {
    Delta(String),
    /// A delta that also carried a `finish_reason` in the same SSE event.
    DeltaWithFinish {
        content: String,
        finish_reason: String,
    },
    /// A `finish_reason` with no content delta.
    Finish(String),
    Done,
    Error(String),
    Ignore,
}

#[derive(Debug, Deserialize)]
struct StreamResponse {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamMessage>,
    #[serde(default)]
    message: Option<StreamMessage>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StreamMessage {
    #[serde(default)]
    content: Option<String>,
}

/// Interpret one SSE `data` payload from `/v1/chat/completions`.
pub fn parse_chat_chunk(data: &str) -> Result<ChatChunk, String> {
    let data = data.trim();
    if data.is_empty() {
        return Ok(ChatChunk::Ignore);
    }
    if data == "[DONE]" {
        return Ok(ChatChunk::Done);
    }

    let response: StreamResponse = serde_json::from_str(data)
        .map_err(|error| format!("the server sent malformed JSON: {error}"))?;

    if let Some(error) = response.error {
        let message = match error {
            Value::String(message) => message,
            Value::Object(map) => map
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            other => other.to_string(),
        };
        let message = message.trim();
        return Ok(ChatChunk::Error(if message.is_empty() {
            "the server reported an error".to_owned()
        } else {
            message.to_owned()
        }));
    }

    let Some(choice) = response.choices.into_iter().next() else {
        return Ok(ChatChunk::Ignore);
    };
    let finish_reason = choice
        .finish_reason
        .map(|reason| reason.trim().to_owned())
        .filter(|reason| !reason.is_empty());
    let content = choice
        .delta
        .and_then(|delta| delta.content)
        .or_else(|| choice.message.and_then(|message| message.content))
        .filter(|content| !content.is_empty());

    Ok(match (content, finish_reason) {
        (Some(content), Some(finish_reason)) => ChatChunk::DeltaWithFinish {
            content,
            finish_reason,
        },
        (Some(content), None) => ChatChunk::Delta(content),
        (None, Some(finish_reason)) => ChatChunk::Finish(finish_reason),
        (None, None) => ChatChunk::Ignore,
    })
}

/// Facts about what had to be stripped from a raw model response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleanup {
    pub text: String,
    pub had_think: bool,
    pub had_fence: bool,
    pub had_preamble: bool,
}

/// Remove ` thinking...</think>` blocks, including an unterminated block that
/// runs to the end of the response.
pub fn strip_think_blocks(text: &str) -> (String, bool) {
    const OPEN: &str = concat!("<", "think>");
    const CLOSE: &str = concat!("</", "think>");
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    let mut stripped = false;

    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(open) = lower.find(OPEN) else {
            output.push_str(rest);
            break;
        };
        output.push_str(&rest[..open]);
        let after_open = open + OPEN.len();
        let close = lower[after_open..].find(CLOSE);
        stripped = true;
        match close {
            Some(close) => {
                rest = &rest[after_open + close + CLOSE.len()..];
            }
            None => {
                break;
            }
        }
    }

    (output, stripped)
}

/// Remove markdown fence lines. If the whole response is a single fenced
/// block, this leaves the block's contents; an inline ```like this``` line
/// keeps its inner text.
pub fn strip_fences(text: &str) -> (String, bool) {
    let mut output = Vec::new();
    let mut stripped = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            stripped = true;
            if let Some(end) = rest.find("```") {
                let inner = &rest[..end];
                if !inner.trim().is_empty() {
                    output.push(inner);
                }
            }
            continue;
        }
        output.push(line);
    }
    let mut joined = output.join("\n");
    if text.ends_with('\n') && !joined.is_empty() {
        joined.push('\n');
    }
    (joined, stripped)
}

/// If the model echoed the `<text>` wrapper, keep only its contents.
pub fn strip_text_tags(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(inner) = trimmed.strip_prefix("<text>")
        && let Some(end) = inner.rfind("</text>")
    {
        return inner[..end].to_owned();
    }
    text.replace("<text>", "").replace("</text>", "")
}

fn looks_like_preamble(line: &str) -> bool {
    let line = line.trim().to_ascii_lowercase();
    if line.is_empty() || line.len() > 160 {
        return false;
    }
    const MARKERS: &[&str] = &[
        "here is the corrected",
        "here's the corrected",
        "here is the edited",
        "here's the edited",
        "here is the revised",
        "here's the revised",
        "below is the corrected",
        "corrected text:",
        "proofread text:",
        "edited version:",
        "revised version:",
        "sure, here",
        "certainly, here",
        "of course, here",
        "i've corrected",
        "i have corrected",
    ];
    MARKERS.iter().any(|marker| line.contains(marker))
}

/// Drop a short "Here is the corrected text:" style line before the text.
pub fn strip_preamble(text: &str) -> (String, bool) {
    let trimmed = text.trim_start();
    let (first_line, rest) = match trimmed.split_once('\n') {
        Some((first, rest)) => (first, Some(rest)),
        None => (trimmed, None),
    };
    if !looks_like_preamble(first_line) {
        return (text.to_owned(), false);
    }
    // Some replies put the corrected text right after the label on the same
    // line, e.g. "Here is the corrected text: Hello.".
    let tail = first_line
        .split_once(':')
        .map(|(_, text)| text.trim_start())
        .unwrap_or_default();
    match rest {
        Some(rest) => {
            let rest = rest.trim_start_matches(['\r', '\n']);
            if tail.is_empty() {
                (rest.to_owned(), true)
            } else if rest.is_empty() {
                (tail.to_owned(), true)
            } else {
                (format!("{tail}\n{rest}"), true)
            }
        }
        None => (tail.to_owned(), true),
    }
}

/// Turn a raw model response into clean corrected text.
pub fn clean_output(raw: &str) -> Cleanup {
    let (without_think, had_think) = strip_think_blocks(raw);
    let without_tags = strip_text_tags(&without_think);
    let (without_fences, had_fence) = strip_fences(&without_tags);
    let (without_preamble, had_preamble) = strip_preamble(&without_fences);
    Cleanup {
        text: without_preamble.trim().to_owned(),
        had_think,
        had_fence,
        had_preamble,
    }
}

/// Why a completed response should be retried once with the stricter prompt.
pub fn retry_reason(input: &str, cleaned: &Cleanup, level: CorrectionLevel) -> Option<String> {
    if cleaned.text.trim().is_empty() {
        return None;
    }
    if cleaned.had_preamble {
        return Some("the model added a preamble".to_owned());
    }
    if cleaned.had_fence {
        return Some("the model wrapped the text in a code fence".to_owned());
    }

    let input_len = input.chars().count();
    if input_len == 0 {
        return None;
    }
    let output_len = cleaned.text.chars().count();
    let change = (output_len as f64 - input_len as f64).abs() / input_len as f64;
    let limit = match level {
        CorrectionLevel::Light => 0.4,
        CorrectionLevel::Standard | CorrectionLevel::Comprehensive => 1.2,
    };
    if change > limit {
        return Some("the response length was very different from the input".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_parser_handles_split_chunks_and_crlf() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: {\"a\":1}\r").is_empty());
        assert_eq!(
            parser.push(b"\n\r\ndata: two\n\n"),
            vec!["{\"a\":1}", "two"]
        );
    }

    #[test]
    fn sse_parser_joins_multiline_data_and_ignores_comments() {
        let mut parser = SseParser::new();
        let events = parser.push(b": keepalive\nevent: message\ndata: one\ndata: two\n\n");
        assert_eq!(events, vec!["one\ntwo"]);
    }

    #[test]
    fn sse_parser_keeps_multibyte_characters_whole() {
        let chunk = "data: {\"text\":\"héllo 😀\"}\n\n".as_bytes();
        let split = chunk
            .iter()
            .position(|byte| *byte == 0xC3)
            .expect("utf-8 sequence");
        let mut parser = SseParser::new();
        assert!(parser.push(&chunk[..split + 1]).is_empty());
        let events = parser.push(&chunk[split + 1..]);
        assert_eq!(events, vec!["{\"text\":\"héllo 😀\"}"]);
    }

    #[test]
    fn sse_parser_dispatches_unterminated_final_event() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: last").is_empty());
        assert_eq!(parser.finish(), vec!["last"]);
    }

    #[test]
    fn chat_chunks_cover_delta_done_error_and_junk() {
        assert_eq!(
            parse_chat_chunk(r#"{"choices":[{"delta":{"content":"Hi"}}]}"#).unwrap(),
            ChatChunk::Delta("Hi".to_owned())
        );
        assert_eq!(
            parse_chat_chunk(r#"{"choices":[{"message":{"content":"Hi"}}]}"#).unwrap(),
            ChatChunk::Delta("Hi".to_owned())
        );
        assert_eq!(
            parse_chat_chunk(
                r#"{"choices":[{"delta":{"role":"assistant"},"finish_reason":null}]}"#
            )
            .unwrap(),
            ChatChunk::Ignore
        );
        assert_eq!(
            parse_chat_chunk(r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#).unwrap(),
            ChatChunk::Finish("length".to_owned())
        );
        assert_eq!(
            parse_chat_chunk(
                r#"{"choices":[{"delta":{"content":"cut"},"finish_reason":"length"}]}"#
            )
            .unwrap(),
            ChatChunk::DeltaWithFinish {
                content: "cut".to_owned(),
                finish_reason: "length".to_owned(),
            }
        );
        assert_eq!(parse_chat_chunk("[DONE]").unwrap(), ChatChunk::Done);
        assert_eq!(
            parse_chat_chunk(r#"{"error":{"message":"model not found"}}"#).unwrap(),
            ChatChunk::Error("model not found".to_owned())
        );
        assert_eq!(
            parse_chat_chunk(r#"{"error":"overloaded"}"#).unwrap(),
            ChatChunk::Error("overloaded".to_owned())
        );
        assert_eq!(
            parse_chat_chunk(r#"{"error":{}}"#).unwrap(),
            ChatChunk::Error("the server reported an error".to_owned())
        );
        assert!(parse_chat_chunk("not json").is_err());
    }

    #[test]
    fn think_blocks_are_removed_including_unterminated_ones() {
        let open = ["<", "think>"].concat();
        let close = ["</", "think>"].concat();
        let blocked = format!("a  {open}secret{close} b");
        assert_eq!(strip_think_blocks(&blocked), ("a   b".to_owned(), true));
        let unclosed = format!("before  {open}never closed");
        assert_eq!(strip_think_blocks(&unclosed), ("before  ".to_owned(), true));
        assert_eq!(strip_think_blocks("plain"), ("plain".to_owned(), false));
    }

    #[test]
    fn fences_tags_and_preamble_are_stripped() {
        let raw = "Here is the corrected text:\n\n<text>\n```text\nThe cat sat.\n```\n</text>";
        let cleaned = clean_output(raw);
        assert_eq!(cleaned.text, "The cat sat.");
        assert!(cleaned.had_preamble);
        assert!(cleaned.had_fence);

        let unterminated = clean_output("<text>\nJust text");
        assert_eq!(unterminated.text, "Just text");

        let one_line = clean_output("Sure, here is the corrected text: Hello there.");
        assert_eq!(one_line.text, "Hello there.");
        assert!(one_line.had_preamble);

        let inline = clean_output("Here is the corrected text: The cat sat.\nIt was happy.");
        assert_eq!(inline.text, "The cat sat.\nIt was happy.");
        assert!(inline.had_preamble);

        let inline_fence = clean_output("```The cat sat.```");
        assert_eq!(inline_fence.text, "The cat sat.");
        assert!(inline_fence.had_fence);
    }

    #[test]
    fn normal_prose_is_not_mistaken_for_a_preamble() {
        let text = "The report says:\n\nWe shipped on time.";
        assert_eq!(clean_output(text).text, text);
    }

    #[test]
    fn retry_reason_covers_preamble_fences_and_length_limits() {
        let clean = |text: &str| Cleanup {
            text: text.to_owned(),
            ..Cleanup::default()
        };
        assert_eq!(
            retry_reason("hello", &clean("hello"), CorrectionLevel::Light),
            None
        );
        assert_eq!(
            retry_reason("hello", &clean("h"), CorrectionLevel::Light),
            Some("the response length was very different from the input".to_owned())
        );
        assert_eq!(
            retry_reason("hello", &clean("h"), CorrectionLevel::Standard),
            None
        );
        let mut fenced = clean("hello");
        fenced.had_fence = true;
        assert_eq!(
            retry_reason("hello", &fenced, CorrectionLevel::Light),
            Some("the model wrapped the text in a code fence".to_owned())
        );
    }
}
