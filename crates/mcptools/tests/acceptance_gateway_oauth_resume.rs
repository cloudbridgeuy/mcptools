#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
struct Scenario {
    expires_in_secs: u64,
    resume_retry_ms: u64,
    refresh_ok: bool,
    refresh_delay: Duration,
    resume_always_unauthorized: bool,
    timeout_secs: u64,
}

impl Scenario {
    fn recovers() -> Self {
        Self {
            expires_in_secs: 3600,
            resume_retry_ms: 10,
            refresh_ok: true,
            refresh_delay: Duration::ZERO,
            resume_always_unauthorized: false,
            timeout_secs: 100,
        }
    }
}

struct Outcome {
    line: String,
    elapsed: Duration,
    refreshes: usize,
    gets: Vec<(String, String)>,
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

fn header(headers: &str, name: &str) -> String {
    headers
        .lines()
        .find_map(|line| {
            let prefix = format!("{name}: ");
            line.to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
                .then(|| line[prefix.len()..].to_owned())
        })
        .unwrap_or_default()
}

fn json_reply(stream: &mut TcpStream, id: &serde_json::Value, result: serde_json::Value) {
    let body = serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}).to_string();
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: session-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn sse_reply(stream: &mut TcpStream, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
    );
    let _ = stream.flush();
}

fn unauthorized(stream: &mut TcpStream) {
    let _ = write!(
        stream,
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

fn serve(
    mut stream: TcpStream,
    scenario: Scenario,
    call_id: &Mutex<serde_json::Value>,
    refreshes: &Mutex<usize>,
    gets: &Mutex<Vec<(String, String)>>,
) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let Some((first, headers, body)) = read_request(&mut stream) else {
        return;
    };
    let authorization = header(&headers, "authorization");
    if first.starts_with("DELETE ") {
        let _ = write!(
            stream,
            "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"
        );
    } else if first.starts_with("POST /token") {
        *refreshes.lock().unwrap() += 1;
        thread::sleep(scenario.refresh_delay);
        if scenario.refresh_ok {
            let body = r#"{"access_token":"access-new","refresh_token":"refresh-2","token_type":"Bearer","expires_in":3600}"#;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        } else {
            let body = r#"{"error":"invalid_grant"}"#;
            let _ = write!(stream, "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    } else if first.starts_with("GET ") {
        gets.lock()
            .unwrap()
            .push((header(&headers, "last-event-id"), authorization.clone()));
        if scenario.resume_always_unauthorized || authorization != "Bearer access-new" {
            unauthorized(&mut stream);
            return;
        }
        let id = call_id.lock().unwrap().clone();
        let body = format!(
            "id: e2\ndata: {}\n\n",
            serde_json::json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"resumed-ok"}]}})
        );
        sse_reply(&mut stream, &body);
    } else {
        let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
        match request["method"].as_str().unwrap() {
            "initialize" => json_reply(
                &mut stream,
                &request["id"],
                serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}),
            ),
            "notifications/initialized" => {
                let _ = write!(
                    stream,
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
            "tools/list" => json_reply(
                &mut stream,
                &request["id"],
                serde_json::json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}),
            ),
            "tools/call" => {
                *call_id.lock().unwrap() = request["id"].clone();
                let body = format!(
                    "id: e1\nretry: {}\ndata: {}\n\n",
                    scenario.resume_retry_ms,
                    serde_json::json!({"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":"t","progress":1}})
                );
                sse_reply(&mut stream, &body);
            }
            _ => {}
        }
    }
}

fn run(scenario: Scenario) -> Outcome {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let call_id = Arc::new(Mutex::new(serde_json::Value::Null));
    let refreshes = Arc::new(Mutex::new(0));
    let gets = Arc::new(Mutex::new(Vec::new()));
    let server = {
        let (stop, call_id, refreshes, gets) = (
            stop.clone(),
            call_id.clone(),
            refreshes.clone(),
            gets.clone(),
        );
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let Ok((stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let (call_id, refreshes, gets) = (call_id.clone(), refreshes.clone(), gets.clone());
                thread::spawn(move || serve(stream, scenario, &call_id, &refreshes, &gets));
            }
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\nauth = 'oauth'\nreadOnly = ['echo']\ntimeout_secs = {}\n", scenario.timeout_secs)).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let tokens_dir = dir.path().join("data/mcptools/oauth");
    std::fs::create_dir_all(&tokens_dir).unwrap();
    std::fs::write(
        tokens_dir.join("remote.json"),
        serde_json::json!({
            "access_token":"access-old",
            "refresh_token":"refresh-1",
            "client_id":"client",
            "client_secret":null,
            "token_endpoint":format!("http://{address}/token"),
            "resource":format!("http://{address}/mcp"),
            "expires_at":now + scenario.expires_in_secs,
        })
        .to_string(),
    )
    .unwrap();
    let started = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("HOME", dir.path())
        .env("XDG_DATA_HOME", dir.path().join("data"))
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
    let elapsed = started.elapsed();
    drop(input);
    let _ = child.wait();
    stop.store(true, Ordering::SeqCst);
    server.join().unwrap();
    let refreshes = *refreshes.lock().unwrap();
    let gets = gets.lock().unwrap().clone();
    Outcome {
        line,
        elapsed,
        refreshes,
        gets,
    }
}

fn message(outcome: &Outcome) -> String {
    let response: serde_json::Value = serde_json::from_str(&outcome.line).unwrap();
    response["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn assert_auth_error(outcome: &Outcome) {
    let message = message(outcome);
    assert!(
        message.starts_with("OAuth authentication failed for remote;"),
        "{}",
        outcome.line
    );
    assert!(message.contains("gateway_status"), "{message}");
    assert!(message.contains("gateway_login"), "{message}");
    assert!(!message.contains("stream dropped"), "{message}");
}

#[test]
fn unauthorized_resume_refreshes_once_and_replays_the_answer() {
    let outcome = run(Scenario::recovers());
    assert!(outcome.line.contains("resumed-ok"), "{}", outcome.line);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(
        outcome.gets,
        vec![
            ("e1".to_owned(), "Bearer access-old".to_owned()),
            ("e1".to_owned(), "Bearer access-new".to_owned()),
        ]
    );
}

#[test]
fn failed_refresh_on_resume_reports_an_auth_error() {
    let outcome = run(Scenario {
        refresh_ok: false,
        ..Scenario::recovers()
    });
    assert_auth_error(&outcome);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(outcome.gets.len(), 1);
}

#[test]
fn second_unauthorized_after_refresh_reports_an_auth_error() {
    let outcome = run(Scenario {
        resume_always_unauthorized: true,
        ..Scenario::recovers()
    });
    assert_auth_error(&outcome);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(outcome.gets.len(), 2);
}

#[test]
fn token_expired_during_the_stream_is_refreshed_before_resuming() {
    let outcome = run(Scenario {
        expires_in_secs: 3,
        resume_retry_ms: 3200,
        ..Scenario::recovers()
    });
    assert!(outcome.line.contains("resumed-ok"), "{}", outcome.line);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(
        outcome.gets,
        vec![("e1".to_owned(), "Bearer access-new".to_owned())]
    );
}

#[test]
fn expired_token_and_unauthorized_resume_refresh_at_most_once() {
    let outcome = run(Scenario {
        expires_in_secs: 3,
        resume_retry_ms: 3200,
        resume_always_unauthorized: true,
        ..Scenario::recovers()
    });
    assert_auth_error(&outcome);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(outcome.gets.len(), 1);
}

#[test]
fn slow_refresh_counts_against_the_call_deadline() {
    let outcome = run(Scenario {
        refresh_delay: Duration::from_secs(3),
        timeout_secs: 3,
        ..Scenario::recovers()
    });
    assert_eq!(
        message(&outcome),
        "Upstream remote timed out",
        "{}",
        outcome.line
    );
    assert!(
        outcome.elapsed < Duration::from_millis(2500),
        "{:?}",
        outcome.elapsed
    );
    assert_eq!(outcome.gets.len(), 1);
}
