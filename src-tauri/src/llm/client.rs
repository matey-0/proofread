//! OpenAI-compatible HTTP client: model listing, SSE chat streaming and the
//! optional System One decision endpoint.
//!
//! Chat uses `/v1/models` and `/v1/chat/completions`, so any compatible local
//! server (ollama, FastFlowLM, llama.cpp, ...) works; the optional decision
//! check uses `/v1/systemone`. User text is only ever sent to the provider's
//! configured base URL.

use std::fmt;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::settings::Provider;

use super::stream::{ChatChunk, Cleanup, SseParser, clean_output, parse_chat_chunk};

pub const MODELS_PATH: &str = "/v1/models";
pub const CHAT_PATH: &str = "/v1/chat/completions";
pub const SYSTEMONE_PATH: &str = "/v1/systemone";
pub const MIN_MAX_TOKENS: u64 = 1_024;
pub const MAX_MAX_TOKENS: u64 = 16_384;
pub const JSON_ANALYSIS_MAX_TOKENS: u64 = 4_096;

/// Compute generous `max_tokens` headroom for a rewrite chunk so low server
/// defaults never truncate valid replies while runaway loops stay bounded.
pub fn recommended_max_tokens(text: &str) -> u64 {
    let words = text.split_whitespace().count() as u64;
    let by_words = words.saturating_mul(4).saturating_add(512);
    let by_chars = (text.chars().count() as u64 / 2).saturating_add(512);
    by_words.max(by_chars).clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    InvalidConfig(String),
    Unreachable(String),
    ModelNotFound(String),
    EmptyOutput,
    Truncated,
    Malformed(String),
    Server(String),
    Timeout(u64),
    Cancelled,
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LlmError::InvalidConfig(message) => write!(f, "{message}"),
            LlmError::Unreachable(message) => write!(f, "{message}"),
            LlmError::ModelNotFound(message) => write!(f, "Model not found: {message}"),
            LlmError::EmptyOutput => write!(f, "The model returned no text."),
            LlmError::Truncated => write!(
                f,
                "The model's reply was cut off because it reached the output token limit (finish_reason: length). Nothing was applied."
            ),
            LlmError::Malformed(message) => write!(
                f,
                "The server sent a reply that couldn't be read: {message}"
            ),
            LlmError::Server(message) => write!(f, "The model server reported an error: {message}"),
            LlmError::Timeout(seconds) if *seconds == 0 => {
                write!(f, "The model didn't answer in time.")
            }
            LlmError::Timeout(seconds) => write!(
                f,
                "The model didn't answer within {seconds} second{}.",
                if *seconds == 1 { "" } else { "s" }
            ),
            LlmError::Cancelled => write!(f, "Cancelled."),
        }
    }
}

impl std::error::Error for LlmError {}

/// Build `{base}/v1/models` or `{base}/v1/chat/completions`.
///
/// A base that already ends in `/v1` is not doubled. Trailing slashes are
/// ignored.
pub fn endpoint(base_url: &str, path: &str) -> Result<String, LlmError> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(LlmError::InvalidConfig(
            "The provider's base URL is empty. Set it in settings.".to_owned(),
        ));
    }
    if !base.starts_with("http://") {
        if base.starts_with("https://") {
            return Err(LlmError::InvalidConfig(
                "HTTPS isn't supported by this build; use the server's http:// address.".to_owned(),
            ));
        }
        return Err(LlmError::InvalidConfig(format!(
            "The provider's base URL must start with http:// (got {base:?})."
        )));
    }
    if base.ends_with("/v1") && path.starts_with("/v1/") {
        Ok(format!("{base}/{}", &path["/v1/".len()..]))
    } else {
        Ok(format!("{base}{path}"))
    }
}

pub fn models_endpoint(base_url: &str) -> Result<String, LlmError> {
    endpoint(base_url, MODELS_PATH)
}

pub fn chat_endpoint(base_url: &str) -> Result<String, LlmError> {
    endpoint(base_url, CHAT_PATH)
}

pub fn decision_endpoint(base_url: &str) -> Result<String, LlmError> {
    endpoint(base_url, SYSTEMONE_PATH)
}

fn bearer_token(provider: &Provider) -> Option<&str> {
    provider
        .bearer_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn build_client(timeout: Duration) -> Result<reqwest::Client, LlmError> {
    let connect_timeout = timeout.min(Duration::from_secs(10));
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        // User text must only reach the configured endpoint, never a redirect
        // target, and HTTP-only builds cannot follow HTTPS redirects anyway.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| {
            LlmError::InvalidConfig(format!("Could not prepare an HTTP client: {error}"))
        })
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

fn status_error(status: StatusCode, body: &str, chat: bool) -> LlmError {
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
    if chat && mentions_model && missing {
        return LlmError::ModelNotFound(message);
    }
    LlmError::Server(format!("HTTP {}: {message}", status.as_u16()))
}

fn send_bearer(request: reqwest::RequestBuilder, provider: &Provider) -> reqwest::RequestBuilder {
    match bearer_token(provider) {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
}

/// Read an entire response body, applying the configured timeout to each idle
/// read rather than to the whole body.
async fn read_body_idle(
    response: reqwest::Response,
    timeout: Duration,
    base_url: &str,
    cancel: Option<&CancellationToken>,
) -> Result<String, LlmError> {
    let seconds = timeout.as_secs();
    let mut response = response;
    let mut bytes = Vec::new();
    loop {
        let read = if let Some(cancel) = cancel {
            tokio::select! {
                _ = cancel.cancelled() => return Err(LlmError::Cancelled),
                result = tokio::time::timeout(timeout, response.chunk()) => result,
            }
        } else {
            tokio::time::timeout(timeout, response.chunk()).await
        };
        let chunk = read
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

/// Ask a System One decision endpoint (`POST /v1/systemone`) a batch of
/// `noul` questions over `state`. Returns the raw JSON response body so the
/// caller can parse `answers.<id>.noul` defensively.
pub async fn decision(
    provider: &Provider,
    model: &str,
    state: &str,
    questions: Value,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<String, LlmError> {
    if model.trim().is_empty() {
        return Err(LlmError::InvalidConfig(
            "No decision model is selected. Open settings and choose one.".to_owned(),
        ));
    }
    let url = decision_endpoint(&provider.base_url)?;
    let client = build_client(timeout)?;
    let body = json!({
        "model": model,
        "state": state,
        "questions": questions,
    });
    let request = send_bearer(client.post(&url).json(&body), provider);
    let seconds = timeout.as_secs();

    let sent = tokio::select! {
        _ = cancel.cancelled() => return Err(LlmError::Cancelled),
        result = tokio::time::timeout(timeout, request.send()) => result,
    };
    let response = match sent {
        Ok(result) => result.map_err(|error| map_send_error(error, &provider.base_url))?,
        Err(_) => return Err(LlmError::Timeout(seconds)),
    };
    let status = response.status();
    let body = read_body_idle(response, timeout, &provider.base_url, Some(cancel)).await?;
    if !status.is_success() {
        return Err(status_error(status, &body, false));
    }
    Ok(body)
}

/// Fetch the model ids from `GET {base}/v1/models`, preserving server order.
pub async fn list_models(provider: &Provider, timeout: Duration) -> Result<Vec<String>, LlmError> {
    let url = models_endpoint(&provider.base_url)?;
    let client = build_client(timeout)?;
    let request = send_bearer(client.get(&url), provider);
    let seconds = timeout.as_secs();

    let response = tokio::time::timeout(timeout, request.send())
        .await
        .map_err(|_| LlmError::Timeout(seconds))?
        .map_err(|error| map_send_error(error, &provider.base_url))?;
    let status = response.status();
    let body = read_body_idle(response, timeout, &provider.base_url, None).await?;
    if !status.is_success() {
        return Err(status_error(status, &body, false));
    }

    let value: Value = serde_json::from_str(&body)
        .map_err(|error| LlmError::Malformed(format!("GET {url} did not return JSON: {error}")))?;
    let Some(data) = value.get("data").and_then(Value::as_array) else {
        return Err(LlmError::Malformed(format!(
            "GET {url} returned JSON without a \"data\" list."
        )));
    };

    let mut models = Vec::new();
    for entry in data {
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !id.is_empty() && !models.iter().any(|existing| existing == id) {
            models.push(id.to_owned());
        }
    }
    Ok(models)
}

/// Cancellation handle shared between the command layer and a streaming call.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    tx: watch::Sender<bool>,
    rx: watch::Receiver<bool>,
}

impl CancellationToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self { tx, rx }
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut rx = self.rx.clone();
        let _ = rx.wait_for(|cancelled| *cancelled).await;
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct StreamOutcome {
    pub raw: String,
    pub cleanup: Cleanup,
    pub first_token_ms: u32,
    pub total_ms: u32,
}

fn elapsed_ms(started: Instant) -> u32 {
    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}

/// Build a `response_format` request value for structured JSON output.
pub fn json_schema_format(name: &str, schema: &Value) -> Value {
    json!({
        "type": "json_schema",
        "json_schema": {
            "name": name,
            "strict": true,
            "schema": schema,
        }
    })
}

/// A server may reject `response_format: json_schema` with a 4xx/5xx status.
/// Only those failures should retry in prompt-instructed JSON mode.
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

/// Stream a chat completion, invoking `on_snapshot` with the cleaned text seen
/// so far whenever it changes.
#[allow(clippy::too_many_arguments)]
pub async fn stream_chat<F>(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_snapshot: F,
) -> Result<StreamOutcome, LlmError>
where
    F: FnMut(&str),
{
    stream_chat_attempt(
        provider,
        model,
        system_prompt,
        user_message,
        temperature,
        timeout,
        cancel,
        None,
        &mut on_snapshot,
    )
    .await
}

/// Stream a JSON-shaped chat completion. Requests `response_format:
/// json_schema` first and falls back once to the prompt-instructed request
/// when the endpoint rejects structured output.
#[allow(clippy::too_many_arguments)]
pub async fn stream_json_chat<F>(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    cancel: &CancellationToken,
    schema_name: &str,
    schema: &Value,
    mut on_snapshot: F,
) -> Result<StreamOutcome, LlmError>
where
    F: FnMut(&str),
{
    let format = json_schema_format(schema_name, schema);
    match stream_chat_attempt(
        provider,
        model,
        system_prompt,
        user_message,
        temperature,
        timeout,
        cancel,
        Some(&format),
        &mut on_snapshot,
    )
    .await
    {
        Err(error) if is_response_format_rejection(&error) => {
            stream_chat_attempt(
                provider,
                model,
                system_prompt,
                user_message,
                temperature,
                timeout,
                cancel,
                None,
                &mut on_snapshot,
            )
            .await
        }
        result => result,
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_chat_attempt<F>(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    cancel: &CancellationToken,
    response_format: Option<&Value>,
    on_snapshot: &mut F,
) -> Result<StreamOutcome, LlmError>
where
    F: FnMut(&str),
{
    if model.trim().is_empty() {
        return Err(LlmError::InvalidConfig(
            "No model is selected. Open settings and choose a model.".to_owned(),
        ));
    }
    let url = chat_endpoint(&provider.base_url)?;

    stream_chat_inner(
        provider,
        model,
        &url,
        system_prompt,
        user_message,
        temperature,
        timeout,
        cancel,
        response_format,
        on_snapshot,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn stream_chat_inner<F>(
    provider: &Provider,
    model: &str,
    url: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    timeout: Duration,
    cancel: &CancellationToken,
    response_format: Option<&Value>,
    on_snapshot: &mut F,
) -> Result<StreamOutcome, LlmError>
where
    F: FnMut(&str),
{
    let client = build_client(timeout)?;
    let max_tokens = if response_format.is_some() {
        JSON_ANALYSIS_MAX_TOKENS
    } else {
        recommended_max_tokens(user_message)
    };
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_message },
        ],
        "temperature": temperature,
        "stream": true,
        "reasoning_effort": "none",
        "max_tokens": max_tokens,
    });
    if let Some(format) = response_format {
        body["response_format"] = format.clone();
    }
    let request = send_bearer(client.post(url).json(&body), provider);

    let started = Instant::now();
    let seconds = timeout.as_secs();
    let sent = tokio::select! {
        _ = cancel.cancelled() => return Err(LlmError::Cancelled),
        result = tokio::time::timeout(timeout, request.send()) => result,
    };
    let mut response = match sent {
        Ok(result) => result.map_err(|error| map_send_error(error, &provider.base_url))?,
        Err(_) => return Err(LlmError::Timeout(seconds)),
    };

    let status = response.status();
    if !status.is_success() {
        let body = read_body_idle(response, timeout, &provider.base_url, Some(cancel)).await?;
        return Err(status_error(status, &body, true));
    }

    let mut sse = SseParser::new();
    let mut raw = String::new();
    let mut last_snapshot = String::new();
    let mut first_token_ms: Option<u32> = None;
    let mut done = false;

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
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
            result = tokio::time::timeout(timeout, response.chunk()) => result,
        };
        let chunk = match chunk {
            Ok(result) => result.map_err(|error| map_read_error(error, &provider.base_url))?,
            Err(_) => return Err(LlmError::Timeout(seconds)),
        };
        let Some(bytes) = chunk else {
            break;
        };
        for data in sse.push(&bytes) {
            if consume(&data, &mut raw, &mut first_token_ms)? {
                done = true;
                break;
            }
        }
        if !raw.is_empty() {
            let snapshot = clean_output(&raw).text;
            if snapshot != last_snapshot {
                on_snapshot(&snapshot);
                last_snapshot = snapshot;
            }
        }
    }

    if !done {
        for data in sse.finish() {
            if consume(&data, &mut raw, &mut first_token_ms)? {
                break;
            }
        }
        if !raw.is_empty() {
            let snapshot = clean_output(&raw).text;
            if snapshot != last_snapshot {
                on_snapshot(&snapshot);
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

fn map_read_error(error: reqwest::Error, base_url: &str) -> LlmError {
    if error.is_timeout() {
        return LlmError::Timeout(0);
    }
    LlmError::Unreachable(format!(
        "Lost connection to {} while reading the reply: {error}",
        base_url.trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_join_base_and_do_not_double_v1() {
        assert_eq!(
            models_endpoint("http://localhost:11434").unwrap(),
            "http://localhost:11434/v1/models"
        );
        assert_eq!(
            models_endpoint("http://localhost:11434/").unwrap(),
            "http://localhost:11434/v1/models"
        );
        assert_eq!(
            models_endpoint("http://localhost:8000/v1").unwrap(),
            "http://localhost:8000/v1/models"
        );
        assert_eq!(
            chat_endpoint("http://localhost:11434/v1/").unwrap(),
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(
            decision_endpoint("http://localhost:52625/v1").unwrap(),
            "http://localhost:52625/v1/systemone"
        );
        assert!(chat_endpoint("").is_err());
        assert!(chat_endpoint("localhost:11434").is_err());
        let https = chat_endpoint("https://localhost:11434").unwrap_err();
        assert!(matches!(https, LlmError::InvalidConfig(_)));
        assert!(
            https.to_string().contains("HTTPS isn't supported"),
            "{https}"
        );
    }

    #[test]
    fn status_errors_are_classified() {
        let not_found = status_error(
            StatusCode::NOT_FOUND,
            r#"{"error":{"message":"model \"missing\" not found"}}"#,
            true,
        );
        assert!(matches!(not_found, LlmError::ModelNotFound(_)));
        assert!(not_found.to_string().contains("missing"));

        let missing_400 = status_error(
            StatusCode::BAD_REQUEST,
            r#"{"error":"model 'x' does not exist"}"#,
            true,
        );
        assert!(matches!(missing_400, LlmError::ModelNotFound(_)));

        let auth = status_error(StatusCode::UNAUTHORIZED, "no token", false);
        assert!(matches!(auth, LlmError::InvalidConfig(_)));
        assert!(auth.to_string().contains("401"));

        let redirect = status_error(StatusCode::FOUND, "moved", true);
        assert!(matches!(redirect, LlmError::InvalidConfig(_)));
        assert!(redirect.to_string().contains("redirected"), "{redirect}");
    }

    use crate::llm::mock_server::{
        MockResponse, MockServer, sse_delta, sse_delta_finish, sse_done, sse_finish,
    };
    use std::sync::Arc;
    use std::sync::mpsc;

    fn provider_with(url: String, token: Option<&str>) -> Provider {
        Provider {
            id: "test".to_owned(),
            base_url: url,
            bearer_token: token.map(str::to_owned),
        }
    }

    fn ok(body: &str) -> MockResponse {
        MockResponse::json(200, body)
    }

    #[test]
    fn list_models_uses_models_endpoint_bearer_and_deduplicates() {
        let server = MockServer::start(|request| {
            assert_eq!(request.method, "GET");
            assert_eq!(request.path, "/v1/models");
            ok(r#"{"data":[{"id":"alpha"},{"id":"beta"},{"id":"alpha"}]}"#)
        });
        let provider = provider_with(server.url(), Some("secret-token"));
        let models =
            tauri::async_runtime::block_on(list_models(&provider, Duration::from_secs(2))).unwrap();
        assert_eq!(models, vec!["alpha".to_owned(), "beta".to_owned()]);

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].header("authorization"),
            Some("Bearer secret-token")
        );
    }

    #[test]
    fn decision_posts_state_and_questions_to_systemone() {
        let server = MockServer::start(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v1/systemone");
            assert_eq!(
                request.header("authorization"),
                Some("Bearer decision-token")
            );
            let body = request.json();
            assert_eq!(body["model"], "d1");
            assert_eq!(body["state"], "context state");
            assert_eq!(
                body["questions"],
                json!({
                    "hunk-1": {
                        "type": "noul",
                        "instructions": "Is this change required?"
                    }
                })
            );
            ok(r#"{"model":"d1","answers":{"hunk-1":{"type":"noul","noul":0.25}},"usage":{}}"#)
        });
        let provider = provider_with(server.url(), Some("decision-token"));
        let cancel = CancellationToken::new();
        let response = tauri::async_runtime::block_on(decision(
            &provider,
            "d1",
            "context state",
            json!({
                "hunk-1": {
                    "type": "noul",
                    "instructions": "Is this change required?"
                }
            }),
            Duration::from_secs(2),
            &cancel,
        ))
        .unwrap();
        assert!(response.contains("\"noul\":0.25"), "{response}");
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn streaming_chat_builds_request_and_strips_think_blocks_live() {
        let open = ["<", "think>"].concat();
        let close = ["</", "think>"].concat();
        let thinking = sse_delta(&format!("{open}secret plan{close}"));
        let first = sse_delta("Hello ");
        let second = sse_delta("world.");
        let done = sse_done();

        let server = MockServer::start(move |request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v1/chat/completions");
            let body = request.json();
            assert_eq!(body["model"], "custom-model");
            assert_eq!(body["stream"], true);
            assert_eq!(body["reasoning_effort"], "none");
            assert_eq!(body["temperature"], 0.3);
            assert_eq!(body["messages"][0]["role"], "system");
            assert_eq!(body["messages"][1]["role"], "user");
            assert_eq!(body["messages"][1]["content"], "<text>\nHi there.\n</text>");
            MockResponse::Sse {
                chunks: vec![
                    thinking.clone(),
                    first.clone(),
                    second.clone(),
                    done.clone(),
                ],
                delay_ms: 0,
            }
        });

        let provider = provider_with(server.url(), None);
        let cancel = CancellationToken::new();
        let mut snapshots = Vec::new();
        let outcome = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "custom-model",
            "You are a proofreader.",
            "<text>\nHi there.\n</text>",
            0.3,
            Duration::from_secs(2),
            &cancel,
            |snapshot| snapshots.push(snapshot.to_owned()),
        ))
        .unwrap();

        assert_eq!(outcome.cleanup.text, "Hello world.");
        assert_eq!(snapshots.last().map(String::as_str), Some("Hello world."));
        assert!(
            snapshots
                .iter()
                .all(|snapshot| !snapshot.contains("secret plan")),
            "{snapshots:?}"
        );
        assert!(outcome.total_ms <= 2000);
    }

    #[test]
    fn streaming_json_chat_sends_json_schema_response_format() {
        let schema = json!({
            "type": "object",
            "properties": { "summary": { "type": "string" } }
        });
        let expected_schema = schema.clone();
        let server = MockServer::start(move |request| {
            assert_eq!(request.path, "/v1/chat/completions");
            let body = request.json();
            assert_eq!(body["response_format"]["type"], "json_schema");
            assert_eq!(
                body["response_format"]["json_schema"]["name"],
                "summary_response"
            );
            assert_eq!(body["response_format"]["json_schema"]["strict"], true);
            assert_eq!(
                body["response_format"]["json_schema"]["schema"],
                expected_schema
            );
            MockResponse::Sse {
                chunks: vec![sse_delta(r#"{"summary":"Done."}"#), sse_done()],
                delay_ms: 0,
            }
        });
        let provider = provider_with(server.url(), None);
        let outcome = tauri::async_runtime::block_on(stream_json_chat(
            &provider,
            "model",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            "summary_response",
            &schema,
            |_| {},
        ))
        .unwrap();
        assert_eq!(outcome.cleanup.text, r#"{"summary":"Done."}"#);
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn streaming_json_chat_falls_back_once_when_format_is_rejected() {
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let attempts_in_server = Arc::clone(&attempts);
        let server = MockServer::start(move |request| {
            let body = request.json();
            let attempt = attempts_in_server.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if attempt == 0 {
                assert!(body.get("response_format").is_some());
                MockResponse::json(
                    400,
                    r#"{"error":{"message":"response_format is not supported"}}"#,
                )
            } else {
                assert!(body.get("response_format").is_none());
                MockResponse::Sse {
                    chunks: vec![
                        sse_delta(r#"{"summary":"Fallback.","reasons":[]}"#),
                        sse_done(),
                    ],
                    delay_ms: 0,
                }
            }
        });
        let provider = provider_with(server.url(), None);
        let schema = json!({ "type": "object" });
        let outcome = tauri::async_runtime::block_on(stream_json_chat(
            &provider,
            "model",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            "test",
            &schema,
            |_| {},
        ))
        .unwrap();
        assert_eq!(
            outcome.cleanup.text,
            r#"{"summary":"Fallback.","reasons":[]}"#
        );
        assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn streaming_chat_reports_model_not_found_and_empty_output() {
        let server = MockServer::start(|_| {
            MockResponse::json(
                404,
                r#"{"error":{"message":"model \"missing\" not found"}}"#,
            )
        });
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "missing",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert!(matches!(error, LlmError::ModelNotFound(_)), "{error}");
        assert!(error.to_string().contains("missing"), "{error}");
        drop(server);

        let server = MockServer::start(|_| MockResponse::sse(&["data: [DONE]\n\n"]));
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert_eq!(error, LlmError::EmptyOutput);
    }

    #[test]
    fn streaming_chat_reports_malformed_json_and_in_stream_errors() {
        let server = MockServer::start(|_| MockResponse::sse(&["data: not json\n\n"]));
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert!(matches!(error, LlmError::Malformed(_)), "{error}");
        drop(server);

        let server = MockServer::start(|_| {
            MockResponse::sse(&["data: {\"error\":{\"message\":\"context length exceeded\"}}\n\n"])
        });
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert!(matches!(error, LlmError::Server(_)), "{error}");
        assert!(error.to_string().contains("context length exceeded"));
    }

    #[test]
    fn unreachable_server_and_timeouts_are_clear_errors() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let provider = provider_with(format!("http://{addr}"), None);
        let error =
            tauri::async_runtime::block_on(list_models(&provider, Duration::from_millis(500)))
                .unwrap_err();
        assert!(matches!(error, LlmError::Unreachable(_)), "{error}");
        assert!(error.to_string().contains("Could not reach"), "{error}");

        let server = MockServer::start(|_| MockResponse::Slow {
            delay_ms: 400,
            status: 200,
            body: r#"{"data":[]}"#.to_owned(),
        });
        let provider = provider_with(server.url(), None);
        let error =
            tauri::async_runtime::block_on(list_models(&provider, Duration::from_millis(80)))
                .unwrap_err();
        assert!(matches!(error, LlmError::Timeout(_)), "{error}");
    }

    #[test]
    fn streaming_chat_can_be_cancelled_mid_stream() {
        let server = Arc::new(MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta("Hello "), sse_delta("world."), sse_done()],
            delay_ms: 300,
        }));
        let provider = provider_with(server.url(), None);
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let task_provider = provider.clone();
        let (tx, rx) = mpsc::channel();

        let task = tauri::async_runtime::spawn(async move {
            let mut tx = Some(tx);
            stream_chat(
                &task_provider,
                "model",
                "sys",
                "user",
                0.1,
                Duration::from_secs(5),
                &task_cancel,
                move |snapshot| {
                    if let Some(tx) = tx.take() {
                        let _ = tx.send(snapshot.to_owned());
                    }
                },
            )
            .await
        });

        let first = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first snapshot");
        assert_eq!(first, "Hello");
        cancel.cancel();
        let result = tauri::async_runtime::block_on(task).unwrap();
        assert_eq!(result.unwrap_err(), LlmError::Cancelled);
    }

    #[test]
    fn finish_reason_length_is_an_error_not_a_partial_reply() {
        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta("Partial "), sse_finish("length"), sse_done()],
            delay_ms: 0,
        });
        let provider = provider_with(server.url(), None);
        let mut snapshots = Vec::new();
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |snapshot| snapshots.push(snapshot.to_owned()),
        ))
        .unwrap_err();
        assert_eq!(error, LlmError::Truncated);
        assert!(
            error.to_string().contains("finish_reason: length"),
            "{error}"
        );
        drop(server);

        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta_finish("cut off", "length"), sse_done()],
            delay_ms: 0,
        });
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert_eq!(error, LlmError::Truncated);
    }

    #[test]
    fn streaming_timeout_is_idle_not_total() {
        // Four gaps of ~120 ms exceed the 250 ms timeout in total, but no
        // single idle gap does, so the stream must succeed.
        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![
                sse_delta("a"),
                sse_delta("b"),
                sse_delta("c"),
                sse_delta("d"),
                sse_done(),
            ],
            delay_ms: 120,
        });
        let provider = provider_with(server.url(), None);
        let outcome = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "model",
            "sys",
            "user",
            0.1,
            Duration::from_millis(250),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap();
        assert_eq!(outcome.cleanup.text, "abcd");
        assert!(outcome.total_ms >= 450, "{}", outcome.total_ms);
        drop(server);

        // A single idle gap longer than the timeout still fails.
        let server = MockServer::start(|_| MockResponse::Sse {
            chunks: vec![sse_delta("a"), sse_delta("b")],
            delay_ms: 400,
        });
        let provider = provider_with(server.url(), None);
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "model",
            "sys",
            "user",
            0.1,
            Duration::from_millis(120),
            &CancellationToken::new(),
            |_| {},
        ))
        .unwrap_err();
        assert!(matches!(error, LlmError::Timeout(_)), "{error}");
    }

    #[test]
    fn a_stream_cut_off_mid_reply_is_an_error_not_a_partial_success() {
        let server = MockServer::start(|_| MockResponse::TruncatedSse {
            chunks: vec![sse_delta("Partial reply")],
        });
        let provider = provider_with(server.url(), None);
        let mut snapshots = Vec::new();
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "any",
            "sys",
            "user",
            0.1,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |snapshot| snapshots.push(snapshot.to_owned()),
        ))
        .unwrap_err();
        assert!(error.to_string().contains("Lost connection"), "{error}");
        assert!(
            error.to_string().contains("while reading the reply"),
            "{error}"
        );
    }

    #[test]
    fn cancelled_token_exits_before_sending() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let provider = provider_with("http://127.0.0.1:9".to_owned(), None);
        let error = tauri::async_runtime::block_on(list_models(&provider, Duration::from_secs(1)))
            .unwrap_err();
        // Sanity: a bad port still produces an explicit error rather than hanging.
        assert!(matches!(
            error,
            LlmError::Unreachable(_) | LlmError::Timeout(_)
        ));
        let error = tauri::async_runtime::block_on(stream_chat(
            &provider,
            "model",
            "sys",
            "user",
            0.1,
            Duration::from_secs(1),
            &cancel,
            |_| {},
        ))
        .unwrap_err();
        assert_eq!(error, LlmError::Cancelled);
    }
}
