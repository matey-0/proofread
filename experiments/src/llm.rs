//! Experiment-local streaming chat client.
//!
//! This mirrors the app's OpenAI-compatible streaming call but adds
//! `max_tokens` so whole-text responses (notably `essay.txt`) can finish
//! instead of hitting FastFlowLM's default output cap, and supports optional
//! `response_format: json_schema` with fallback for variant (g). The app's own
//! client and prompt path are unchanged.

use std::time::{Duration, Instant};

use proofread_lib::llm::client::{LlmError, StreamOutcome, chat_endpoint, json_schema_format};
use proofread_lib::llm::stream::{ChatChunk, SseParser, clean_output, parse_chat_chunk};
use proofread_lib::settings::Provider;
use reqwest::StatusCode;
use serde_json::{Value, json};

/// Enough for a whole edited essay plus room for a retry; server-verified on
/// the configured FastFlowLM endpoint.
pub const EXPERIMENT_MAX_TOKENS: u64 = 16_384;

pub fn chat_request_body(
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    response_format: Option<&Value>,
) -> Value {
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_message },
        ],
        "temperature": temperature,
        "stream": true,
        "reasoning_effort": "none",
        "max_tokens": EXPERIMENT_MAX_TOKENS,
    });
    if let Some(format) = response_format {
        body["response_format"] = format.clone();
    }
    body
}

fn bearer_token(provider: &Provider) -> Option<&str> {
    provider
        .bearer_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn map_send_error(error: reqwest::Error, base_url: &str) -> LlmError {
    if error.is_timeout() {
        return LlmError::Timeout(0);
    }
    if error.is_connect() {
        return LlmError::Unreachable(format!(
            "Could not reach {} — is the server running? ({error})",
            base_url.trim()
        ));
    }
    LlmError::Unreachable(format!("Request to {} failed: {error}", base_url.trim()))
}

fn map_read_error(error: reqwest::Error, base_url: &str) -> LlmError {
    if error.is_timeout() {
        return LlmError::Timeout(0);
    }
    LlmError::Unreachable(format!(
        "Lost connection to {} while reading the reply: {error}",
        base_url.trim()
    ))
}

fn extract_error_message(body: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<Value>(body)
        && let Some(message) = value
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .or_else(|| value.get("error").and_then(Value::as_str))
            .or_else(|| value.get("message").and_then(Value::as_str))
            .or_else(|| value.get("detail").and_then(Value::as_str))
    {
        let message = message.trim();
        if !message.is_empty() {
            return Some(message.to_owned());
        }
    }
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed.chars().take(300).collect())
    }
}

fn status_error(status: StatusCode, body: &str) -> LlmError {
    let message = extract_error_message(body).unwrap_or_else(|| status.to_string());
    if status.is_redirection() {
        return LlmError::InvalidConfig(format!(
            "The server redirected the request (HTTP {}). Use the final server address in settings.",
            status.as_u16()
        ));
    }
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return LlmError::InvalidConfig(format!(
            "The server rejected the request (HTTP {}): {message}",
            status.as_u16()
        ));
    }
    let lower = message.to_ascii_lowercase();
    let mentions_model = lower.contains("model") || status == StatusCode::NOT_FOUND;
    let missing = lower.contains("not found")
        || lower.contains("does not exist")
        || lower.contains("no such model")
        || status == StatusCode::NOT_FOUND;
    if mentions_model && missing {
        return LlmError::ModelNotFound(message);
    }
    LlmError::Server(format!("HTTP {}: {message}", status.as_u16()))
}

fn is_response_format_rejection(error: &LlmError) -> bool {
    match error {
        LlmError::Server(message) => {
            let lower = message.to_ascii_lowercase();
            message.starts_with("HTTP 400:")
                || message.starts_with("HTTP 404:")
                || message.starts_with("HTTP 422:")
                || message.starts_with("HTTP 501:")
                || lower.contains("response_format")
                || lower.contains("json_schema")
                || lower.contains("json schema")
        }
        _ => false,
    }
}

async fn read_body_idle(
    mut response: reqwest::Response,
    timeout: Duration,
    base_url: &str,
) -> Result<String, LlmError> {
    let seconds = timeout.as_secs();
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::time::timeout(timeout, response.chunk())
            .await
            .map_err(|_| LlmError::Timeout(seconds))?
            .map_err(|error| map_read_error(error, base_url))?;
        let Some(chunk) = chunk else {
            break;
        };
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes)
        .map_err(|error| LlmError::Malformed(format!("the response was not valid UTF-8: {error}")))
}

fn elapsed_ms(started: Instant) -> u32 {
    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}

/// Stream one chat completion from the configured provider.
pub async fn stream_chat(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
) -> Result<StreamOutcome, LlmError> {
    stream_chat_with_format(
        provider,
        model,
        system_prompt,
        user_message,
        temperature,
        timeout,
        None,
    )
    .await
}

/// Stream a JSON-shaped chat completion, trying `response_format: json_schema`
/// first and falling back once to prompt-instructed JSON when the server
/// rejects structured output.
#[allow(clippy::too_many_arguments)]
pub async fn stream_json_chat(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    schema_name: &str,
    schema: &Value,
) -> Result<StreamOutcome, LlmError> {
    let format = json_schema_format(schema_name, schema);
    match stream_chat_with_format(
        provider,
        model,
        system_prompt,
        user_message,
        temperature,
        timeout,
        Some(&format),
    )
    .await
    {
        Err(error) if is_response_format_rejection(&error) => {
            stream_chat_with_format(
                provider,
                model,
                system_prompt,
                user_message,
                temperature,
                timeout,
                None,
            )
            .await
        }
        result => result,
    }
}

async fn stream_chat_with_format(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    response_format: Option<&Value>,
) -> Result<StreamOutcome, LlmError> {
    if model.trim().is_empty() {
        return Err(LlmError::InvalidConfig(
            "No model is selected. Open settings and choose one.".to_owned(),
        ));
    }
    let url = chat_endpoint(&provider.base_url)?;
    let connect_timeout = timeout.min(Duration::from_secs(10));
    let client = reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| {
            LlmError::InvalidConfig(format!("Could not prepare an HTTP client: {error}"))
        })?;
    let body = chat_request_body(
        model,
        system_prompt,
        user_message,
        temperature,
        response_format,
    );
    let mut request = client.post(&url).json(&body);
    if let Some(token) = bearer_token(provider) {
        request = request.bearer_auth(token);
    }

    let started = Instant::now();
    let seconds = timeout.as_secs();
    let response = tokio::time::timeout(timeout, request.send())
        .await
        .map_err(|_| LlmError::Timeout(seconds))?
        .map_err(|error| map_send_error(error, &provider.base_url))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_body_idle(response, timeout, &provider.base_url).await?;
        return Err(status_error(status, &body));
    }

    let mut sse = SseParser::new();
    let mut raw = String::new();
    let mut first_token_ms: Option<u32> = None;
    let mut done = false;
    let mut response = response;

    let consume = |data: &str,
                   raw: &mut String,
                   first_token_ms: &mut Option<u32>|
     -> Result<bool, LlmError> {
        let finish = |reason: &str| -> Result<bool, LlmError> {
            if reason.trim().eq_ignore_ascii_case("length") {
                Err(LlmError::Truncated)
            } else {
                Ok(false)
            }
        };
        match parse_chat_chunk(data).map_err(LlmError::Malformed)? {
            ChatChunk::Delta(delta) => {
                raw.push_str(&delta);
                if first_token_ms.is_none() {
                    *first_token_ms = Some(elapsed_ms(started));
                }
                Ok(false)
            }
            ChatChunk::DeltaWithFinish {
                content,
                finish_reason,
            } => {
                raw.push_str(&content);
                if first_token_ms.is_none() {
                    *first_token_ms = Some(elapsed_ms(started));
                }
                finish(&finish_reason)
            }
            ChatChunk::Finish(reason) => finish(&reason),
            ChatChunk::Done => Ok(true),
            ChatChunk::Error(message) => Err(LlmError::Server(message)),
            ChatChunk::Ignore => Ok(false),
        }
    };

    while !done {
        let chunk = tokio::time::timeout(timeout, response.chunk())
            .await
            .map_err(|_| LlmError::Timeout(seconds))?
            .map_err(|error| map_read_error(error, &provider.base_url))?;
        let Some(bytes) = chunk else {
            break;
        };
        for data in sse.push(&bytes) {
            if consume(&data, &mut raw, &mut first_token_ms)? {
                done = true;
                break;
            }
        }
    }
    if !done {
        for data in sse.finish() {
            if consume(&data, &mut raw, &mut first_token_ms)? {
                break;
            }
        }
    }

    let cleanup = clean_output(&raw);
    if cleanup.text.trim().is_empty() {
        return Err(LlmError::EmptyOutput);
    }
    let total_ms = elapsed_ms(started);
    let first_token_ms = first_token_ms.unwrap_or(total_ms);
    Ok(StreamOutcome {
        raw,
        cleanup,
        first_token_ms,
        total_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_sets_max_tokens_and_streaming_fields() {
        let body = chat_request_body("dummy-model", "System.", "User.", 0.0, None);
        assert_eq!(body["model"], "dummy-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["temperature"], 0.0);
        assert_eq!(body["reasoning_effort"], "none");
        assert_eq!(body["max_tokens"], EXPERIMENT_MAX_TOKENS);
        assert!(body.get("response_format").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "System.");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "User.");
    }
}
