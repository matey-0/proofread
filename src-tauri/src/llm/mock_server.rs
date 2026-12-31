//! Tiny HTTP/1.1 server for client tests. It binds an ephemeral localhost port
//! and speaks just enough SSE/JSON to exercise the real HTTP client.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct MockRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl MockRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("request body should be JSON")
    }
}

#[derive(Debug, Clone)]
pub enum MockResponse {
    Json {
        status: u16,
        body: String,
    },
    Sse {
        chunks: Vec<String>,
        delay_ms: u64,
    },
    /// Send the start of an SSE response with an oversized Content-Length,
    /// then drop the connection to simulate a server dying mid-stream.
    TruncatedSse {
        chunks: Vec<String>,
    },
    /// Wait before sending a normal JSON response (for timeout tests).
    Slow {
        delay_ms: u64,
        status: u16,
        body: String,
    },
}

impl MockResponse {
    pub fn json(status: u16, body: &str) -> Self {
        MockResponse::Json {
            status,
            body: body.to_owned(),
        }
    }

    pub fn sse(chunks: &[&str]) -> Self {
        MockResponse::Sse {
            chunks: chunks.iter().map(|chunk| (*chunk).to_owned()).collect(),
            delay_ms: 0,
        }
    }
}

pub struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&MockRequest) -> MockResponse + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("mock server address");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread_stop = Arc::clone(&stop);
        let thread_requests = Arc::clone(&requests);

        let handle = thread::spawn(move || {
            loop {
                if thread_stop.load(Ordering::Relaxed) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = handle_connection(stream, &handler, &thread_requests);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    /// Like [`MockServer::start`], but serves each incoming connection on its
    /// own thread so tests can verify true concurrent client requests.
    pub fn start_concurrent<F>(handler: F) -> Self
    where
        F: Fn(&MockRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("mock server address");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread_stop = Arc::clone(&stop);
        let thread_requests = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            loop {
                if thread_stop.load(Ordering::Relaxed) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        let reqs = Arc::clone(&thread_requests);
                        let h = Arc::clone(&handler);
                        thread::spawn(move || {
                            let _ = handle_connection(stream, &*h, &reqs);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<MockRequest> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the accept loop if it is sleeping between polls.
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut raw = Vec::new();
    let mut buffer = [0u8; 4096];
    let header_end;
    loop {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        raw.extend_from_slice(&buffer[..read]);
        if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            header_end = position + 4;
            break;
        }
        if raw.len() > 1024 * 1024 {
            return None;
        }
    }

    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().unwrap_or(0);
        }
        headers.push((name.trim().to_owned(), value.to_owned()));
    }

    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&buffer[..read]);
    }
    body.truncate(content_length);

    Some(MockRequest {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn handle_connection<F>(
    mut stream: TcpStream,
    handler: &F,
    requests: &Arc<Mutex<Vec<MockRequest>>>,
) -> std::io::Result<()>
where
    F: Fn(&MockRequest) -> MockResponse,
{
    let Some(request) = read_request(&mut stream) else {
        return Ok(());
    };
    let response = handler(&request);
    requests
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(request);

    match response {
        MockResponse::Json { status, body } => {
            write_json(&mut stream, status, &body)?;
        }
        MockResponse::Slow {
            delay_ms,
            status,
            body,
        } => {
            thread::sleep(Duration::from_millis(delay_ms));
            write_json(&mut stream, status, &body)?;
        }
        MockResponse::Sse { chunks, delay_ms } => {
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            )?;
            stream.flush()?;
            for (index, chunk) in chunks.iter().enumerate() {
                if index > 0 && delay_ms > 0 {
                    thread::sleep(Duration::from_millis(delay_ms));
                }
                stream.write_all(chunk.as_bytes())?;
                stream.flush()?;
            }
        }
        MockResponse::TruncatedSse { chunks } => {
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n",
            )?;
            for chunk in chunks {
                stream.write_all(chunk.as_bytes())?;
            }
            stream.flush()?;
        }
    }
    Ok(())
}

fn write_json(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

/// An SSE `data:` frame carrying a chat delta.
pub fn sse_delta(content: &str) -> String {
    format!(
        "data: {}\n\n",
        serde_json::json!({ "choices": [{ "delta": { "content": content } }] })
    )
}

pub fn sse_done() -> String {
    "data: [DONE]\n\n".to_owned()
}

/// An SSE frame carrying only a `finish_reason`.
pub fn sse_finish(reason: &str) -> String {
    format!(
        "data: {}\n\n",
        serde_json::json!({ "choices": [{ "delta": {}, "finish_reason": reason }] })
    )
}

/// An SSE frame carrying both a content delta and a `finish_reason`.
pub fn sse_delta_finish(content: &str, reason: &str) -> String {
    format!(
        "data: {}\n\n",
        serde_json::json!({
            "choices": [{ "delta": { "content": content }, "finish_reason": reason }]
        })
    )
}
