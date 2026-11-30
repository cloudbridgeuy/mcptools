use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy)]
enum Mode {
    Resumes,
    NoEventIds,
    MethodNotAllowed,
    NeverCompletes,
    SlowResumes,
}

struct Outcome {
    line: String,
    gets: Vec<String>,
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buf[..n]);
        let Some(end) = bytes.windows(4).position(|x| x == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..end]).into_owned();
        let size = headers
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length: ")
                    .and_then(|n| n.parse::<usize>().ok())
            })
            .unwrap_or(0);
        if bytes.len() < end + 4 + size {
            continue;
        }
        let first = headers.lines().next().unwrap_or_default().to_owned();
        return Some((first, headers, bytes[end + 4..end + 4 + size].to_vec()));
    }
}

fn json_reply(stream: &mut TcpStream, id: &serde_json::Value, result: serde_json::Value) {
    let body = serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}).to_string();
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: session-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn sse_reply(stream: &mut TcpStream, body: &str, hold: Duration) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
    );
    let _ = stream.flush();
    thread::sleep(hold);
}

fn progress(id: &str, retry: u64) -> String {
    format!(
        "id: {id}\nretry: {retry}\ndata: {}\n\n",
        serde_json::json!({"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":"t","progress":1}})
    )
}

fn answer(id: &serde_json::Value, event_id: &str) -> String {
    format!(
        "id: {event_id}\ndata: {}\n\n",
        serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"resumed-ok"}]}})
    )
}

fn run(mode: Mode, timeout_secs: Option<u64>) -> Outcome {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let gets = Arc::new(Mutex::new(Vec::<String>::new()));
    let server = {
        let stop = stop.clone();
        let gets = gets.clone();
        thread::spawn(move || {
            let mut call_id = serde_json::Value::Null;
            while !stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let Some((first, headers, body)) = read_request(&mut stream) else {
                    continue;
                };
                if first.starts_with("DELETE ") {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"
                    );
                    continue;
                }
                if first.starts_with("GET ") {
                    let lower = headers.to_ascii_lowercase();
                    let last = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("last-event-id: ")
                                .map(|_| line["last-event-id: ".len()..].to_owned())
                        })
                        .unwrap_or_default();
                    assert!(lower.contains("mcp-session-id: session-1"), "{headers}");
                    assert!(lower.contains("text/event-stream"), "{headers}");
                    let count = {
                        let mut gets = gets.lock().unwrap();
                        gets.push(last);
                        gets.len()
                    };
                    match mode {
                        Mode::Resumes => sse_reply(
                            &mut stream,
                            &answer(&call_id, &format!("e{}", count + 1)),
                            Duration::ZERO,
                        ),
                        Mode::MethodNotAllowed => {
                            let _ = write!(stream, "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                        Mode::NeverCompletes => sse_reply(
                            &mut stream,
                            &progress(&format!("e{}", count + 1), 1),
                            Duration::ZERO,
                        ),
                        Mode::SlowResumes => sse_reply(
                            &mut stream,
                            &progress(&format!("e{}", count + 1), 40),
                            Duration::from_millis(30),
                        ),
                        Mode::NoEventIds => {}
                    }
                    continue;
                }
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                match request["method"].as_str().unwrap() {
                    "initialize" => json_reply(
                        &mut stream,
                        &request["id"],
                        serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}),
                    ),
                    "notifications/initialized" => {
                        let _ = write!(stream, "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    "tools/list" => json_reply(
                        &mut stream,
                        &request["id"],
                        serde_json::json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}),
                    ),
                    "tools/call" => {
                        call_id = request["id"].clone();
                        let (body, hold) = match mode {
                            Mode::NoEventIds => (
                                format!(
                                    "data: {}\n\n",
                                    serde_json::json!({"jsonrpc":"2.0","method":"notifications/progress","params":{}})
                                ),
                                Duration::ZERO,
                            ),
                            Mode::SlowResumes => (progress("e1", 40), Duration::from_millis(30)),
                            _ => (progress("e1", 10), Duration::ZERO),
                        };
                        sse_reply(&mut stream, &body, hold);
                    }
                    _ => {}
                }
            }
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let timeout = timeout_secs
        .map(|value| format!("timeout_secs = {value}\n"))
        .unwrap_or_default();
    std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\nreadOnly = ['echo']\n{timeout}")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("MCPTOOLS_CONFIG", &config)
        .env("MCPTOOLS_GATEWAY_TIMEOUT_UNIT_MS", "100")
        .args(["mcp", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{}", serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"remote_echo","input":{}}}})).unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    stop.store(true, Ordering::SeqCst);
    server.join().unwrap();
    let gets = gets.lock().unwrap().clone();
    Outcome { line, gets }
}

fn message(outcome: &Outcome) -> String {
    let response: serde_json::Value = serde_json::from_str(&outcome.line).unwrap();
    response["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn dropped_sse_stream_resumes_with_last_event_id() {
    let outcome = run(Mode::Resumes, None);
    assert!(outcome.line.contains("resumed-ok"), "{}", outcome.line);
    assert_eq!(outcome.gets, vec!["e1".to_owned()]);
}

#[test]
fn dropped_sse_stream_without_event_ids_is_not_resumed() {
    let outcome = run(Mode::NoEventIds, None);
    assert_eq!(
        message(&outcome),
        "Upstream remote stream dropped and could not be resumed",
        "{}",
        outcome.line
    );
    assert!(outcome.gets.is_empty());
}

#[test]
fn dropped_sse_stream_with_rejected_resume_reports_unresumable() {
    let outcome = run(Mode::MethodNotAllowed, None);
    assert_eq!(
        message(&outcome),
        "Upstream remote stream dropped and could not be resumed",
        "{}",
        outcome.line
    );
    assert_eq!(outcome.gets.len(), 1);
}

#[test]
fn dropped_sse_stream_stops_resuming_when_budget_is_exhausted() {
    let outcome = run(Mode::NeverCompletes, None);
    assert_eq!(
        message(&outcome),
        "Upstream remote stream dropped and could not be resumed",
        "{}",
        outcome.line
    );
    assert_eq!(outcome.gets.len(), 5);
    assert_eq!(outcome.gets[0], "e1");
    assert_eq!(outcome.gets[4], "e5");
}

#[test]
fn tool_timeout_applies_across_sse_resumes() {
    let started = std::time::Instant::now();
    let outcome = run(Mode::SlowResumes, Some(1));
    assert_eq!(
        message(&outcome),
        "Upstream remote timed out",
        "{}",
        outcome.line
    );
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(outcome.gets.len() < 5, "{:?}", outcome.gets);
}
