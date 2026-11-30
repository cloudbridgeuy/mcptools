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
    refresh_delay: Duration,
    call_delay: Duration,
    reject_old_token_on_call: bool,
    timeout_secs: u64,
}

impl Scenario {
    fn expired_token() -> Self {
        Self {
            expires_in_secs: 3,
            refresh_delay: Duration::ZERO,
            call_delay: Duration::ZERO,
            reject_old_token_on_call: false,
            timeout_secs: 30,
        }
    }
}

struct Outcome {
    line: String,
    elapsed: Duration,
    refreshes: usize,
    call_authorizations: Vec<String>,
}

#[derive(Default)]
struct Shared {
    refreshes: Mutex<usize>,
    call_authorizations: Mutex<Vec<String>>,
    listed: AtomicBool,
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

fn unauthorized(stream: &mut TcpStream) {
    let _ = write!(
        stream,
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

fn serve(mut stream: TcpStream, scenario: Scenario, shared: &Shared) {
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
        *shared.refreshes.lock().unwrap() += 1;
        thread::sleep(scenario.refresh_delay);
        let body = r#"{"access_token":"access-new","refresh_token":"refresh-2","token_type":"Bearer","expires_in":3600}"#;
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    } else if first.starts_with("POST ") {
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
            "tools/list" => {
                json_reply(
                    &mut stream,
                    &request["id"],
                    serde_json::json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]}),
                );
                shared.listed.store(true, Ordering::SeqCst);
            }
            "tools/call" => {
                shared
                    .call_authorizations
                    .lock()
                    .unwrap()
                    .push(authorization.clone());
                if scenario.reject_old_token_on_call && authorization == "Bearer access-old" {
                    unauthorized(&mut stream);
                    return;
                }
                thread::sleep(scenario.call_delay);
                json_reply(
                    &mut stream,
                    &request["id"],
                    serde_json::json!({"content":[{"type":"text","text":"call-ok"}]}),
                );
            }
            _ => {}
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn wait_until(deadline: Instant, condition: impl Fn() -> bool) {
    while !condition() {
        assert!(Instant::now() < deadline, "condition not reached in time");
        thread::sleep(Duration::from_millis(20));
    }
}

fn run(scenario: Scenario) -> Outcome {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared::default());
    let server = {
        let (stop, shared) = (stop.clone(), shared.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let Ok((stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let shared = shared.clone();
                thread::spawn(move || serve(stream, scenario, &shared));
            }
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\nauth = 'oauth'\nreadOnly = ['echo']\ntimeout_secs = {}\n", scenario.timeout_secs)).unwrap();
    let expires_at = unix_now() + scenario.expires_in_secs;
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
            "expires_at":expires_at,
        })
        .to_string(),
    )
    .unwrap();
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
    wait_until(Instant::now() + Duration::from_secs(20), || {
        shared.listed.load(Ordering::SeqCst)
    });
    if scenario.expires_in_secs > 0 && scenario.expires_in_secs < 3600 {
        wait_until(Instant::now() + Duration::from_secs(20), || {
            unix_now() > expires_at
        });
    }
    let started = Instant::now();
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
    let refreshes = *shared.refreshes.lock().unwrap();
    let call_authorizations = shared.call_authorizations.lock().unwrap().clone();
    Outcome {
        line,
        elapsed,
        refreshes,
        call_authorizations,
    }
}

fn message(outcome: &Outcome) -> String {
    let response: serde_json::Value = serde_json::from_str(&outcome.line).unwrap();
    response["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn assert_timed_out(outcome: &Outcome) {
    assert_eq!(
        message(outcome),
        "Upstream remote timed out",
        "{}",
        outcome.line
    );
}

#[test]
fn expired_token_with_stalled_refresh_times_out_within_the_limit() {
    let outcome = run(Scenario {
        refresh_delay: Duration::from_secs(4),
        timeout_secs: 10,
        ..Scenario::expired_token()
    });
    assert_timed_out(&outcome);
    assert!(
        outcome.elapsed < Duration::from_millis(2000),
        "{:?}",
        outcome.elapsed
    );
    assert!(outcome.call_authorizations.is_empty());
}

#[test]
fn unauthorized_call_with_stalled_refresh_times_out_within_the_limit() {
    let outcome = run(Scenario {
        expires_in_secs: 3600,
        refresh_delay: Duration::from_secs(4),
        timeout_secs: 10,
        reject_old_token_on_call: true,
        ..Scenario::expired_token()
    });
    assert_timed_out(&outcome);
    assert!(
        outcome.elapsed < Duration::from_millis(2000),
        "{:?}",
        outcome.elapsed
    );
    assert_eq!(outcome.call_authorizations, vec!["Bearer access-old"]);
}

#[test]
fn refresh_that_finishes_in_time_still_succeeds() {
    let outcome = run(Scenario {
        refresh_delay: Duration::from_millis(500),
        ..Scenario::expired_token()
    });
    assert!(outcome.line.contains("call-ok"), "{}", outcome.line);
    assert_eq!(outcome.refreshes, 1);
    assert_eq!(outcome.call_authorizations, vec!["Bearer access-new"]);
}

#[test]
fn request_after_refresh_gets_only_the_remaining_time() {
    let outcome = run(Scenario {
        refresh_delay: Duration::from_secs(1),
        call_delay: Duration::from_millis(2600),
        ..Scenario::expired_token()
    });
    assert_timed_out(&outcome);
    assert!(
        outcome.elapsed < Duration::from_millis(3400),
        "{:?}",
        outcome.elapsed
    );
    assert_eq!(outcome.refreshes, 1);
}
