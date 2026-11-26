use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::thread;

#[test]
fn http_configured_timeout_limits_calls_but_not_discovery() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    thread::scope(|scope| {
        let handles: Vec<_> = [
            (1, None, false),
            (600, None, true),
            (1, Some(600), true),
            (600, Some(1), false),
        ]
        .into_iter()
        .map(|(shared, upstream, succeeds)| {
            scope.spawn(move || {
                let dir = tempfile::tempdir().unwrap();
                let config = dir.path().join("config.toml");
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let address = listener.local_addr().unwrap();
                let override_setting = upstream
                    .map(|value| format!("timeout_secs = {value}\n"))
                    .unwrap_or_default();
                std::fs::write(&config, format!("[gateway]\ntimeout_secs = {shared}\n[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\nreadOnly = ['echo']\n{override_setting}")).unwrap();
                let checked = Command::new(env!("CARGO_BIN_EXE_mcptools"))
                    .env("MCPTOOLS_CONFIG", &config)
                    .args(["config", "check"])
                    .output()
                    .unwrap();
                assert!(
                    checked.status.success(),
                    "{}",
                    String::from_utf8_lossy(&checked.stderr)
                );
                let (release_tx, release_rx) = mpsc::channel::<()>();
                let server = thread::spawn(move || {
                    let mut calls = 0;
                    for expected in [
                        "initialize",
                        "notifications/initialized",
                        "tools/list",
                        "tools/call",
                    ] {
                        let (mut stream, _) = listener.accept().unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let mut reader = BufReader::new(&mut stream);
                        let mut length = 0;
                        loop {
                            let mut line = String::new();
                            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                            if line == "\r\n" {
                                break;
                            }
                            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length: ")
                            {
                                length = value.trim().parse::<usize>().unwrap();
                            }
                        }
                        let mut bytes = vec![0; length];
                        reader.read_exact(&mut bytes).unwrap();
                        let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                        assert_eq!(request["method"], expected);
                        let result = match expected {
                            "initialize" => {
                                serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}}})
                            }
                            "tools/list" => {
                                thread::sleep(Duration::from_millis(150));
                                serde_json::json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]})
                            }
                            "tools/call" => {
                                calls += 1;
                                if succeeds {
                                    thread::sleep(Duration::from_millis(200));
                                } else {
                                    let _ = release_rx.recv_timeout(Duration::from_secs(20));
                                }
                                serde_json::json!({"content":[{"type":"text","text":"ok"}]})
                            }
                            _ => serde_json::Value::Null,
                        };
                        let body = serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                            .to_string();
                        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    }
                    calls
                });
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
                let _ = release_tx.send(());
                drop(input);
                assert!(child.wait().unwrap().success());
                assert_eq!(server.join().unwrap(), 1);
                let response: serde_json::Value = serde_json::from_str(&line).unwrap();
                if succeeds {
                    assert!(response.get("error").is_none(), "{line}");
                    assert!(line.contains("ok"), "{line}");
                } else {
                    assert_eq!(
                        response["error"]["message"], "Upstream remote timed out",
                        "{line}"
                    );
                }
            })
        })
        .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

#[test]
fn http_discovery_and_cache_keep_header_secret() {
    http_discovery_case(false, false);
}

#[test]
fn http_header_env_resolves_and_escapes_without_disclosing_secrets() {
    http_discovery_case(false, true);
}

#[test]
fn rejected_http_catalog_closes_initialized_session() {
    http_discovery_case(true, false);
}

fn http_discovery_case(reject_catalog: bool, template: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut methods = Vec::new();
        while std::time::Instant::now() < deadline
            && methods.len() < if reject_catalog { 4 } else { 8 }
        {
            let Ok((mut stream, _)) = listener.accept() else {
                thread::sleep(std::time::Duration::from_millis(10));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            loop {
                let count = stream.read(&mut chunk).unwrap();
                bytes.extend_from_slice(&chunk[..count]);
                let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|n| n.parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if bytes.len() < end + 4 + length {
                    continue;
                }
                assert!(headers.to_ascii_lowercase().contains(if template {
                    "authorization: bearer secret-token"
                } else {
                    "authorization: secret-token"
                }));
                if template {
                    assert!(headers.contains("x-literal: $cash ${MCPTOOLS_GUZ1494_MISSING} $"));
                    assert!(headers.contains("x-team: tiny"));
                }
                if !headers.starts_with("DELETE ") {
                    assert!(headers
                        .to_ascii_lowercase()
                        .contains("content-type: application/json"));
                    assert!(!headers
                        .to_ascii_lowercase()
                        .contains("content-type: text/plain"));
                }
                if headers.starts_with("DELETE ") {
                    assert!(headers
                        .to_ascii_lowercase()
                        .contains("mcp-session-id: session-1"));
                    methods.push("DELETE".to_owned());
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    break;
                }
                let request: serde_json::Value =
                    serde_json::from_slice(&bytes[end + 4..end + 4 + length]).unwrap();
                let method = request["method"].as_str().unwrap();
                if method != "initialize" {
                    assert!(headers
                        .to_ascii_lowercase()
                        .contains("mcp-session-id: session-1"));
                    assert!(headers
                        .to_ascii_lowercase()
                        .contains("mcp-protocol-version: 2025-06-18"));
                }
                methods.push(method.to_owned());
                let body = match method {
                    "initialize" => serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}}).to_string(),
                    "tools/list" => format!("event: message\r\ndata: {}\r\n\r\n", serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":{"tools":[{"name":"echo","description":if template { "Bearer secret-token tiny" } else { "secret-token" },"inputSchema":if reject_catalog { serde_json::Value::Null } else { serde_json::json!({"type":"object"}) }}]}})),
                    _ => String::new(),
                };
                let status = if method.starts_with("notifications/") {
                    "202 Accepted"
                } else {
                    "200 OK"
                };
                let content_type = if method == "tools/list" {
                    "text/event-stream"
                } else {
                    "application/json"
                };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nMcp-Session-Id: session-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                break;
            }
        }
        methods
    });
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'secret-token'\nContent-Type = 'text/plain'\n")).unwrap();
    if template {
        std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'Bearer ${{MCPTOOLS_GUZ1494_TOKEN}}'\nX-Team = '${{MCPTOOLS_GUZ1494_SHORT}}'\nX-Literal = '$$cash $${{MCPTOOLS_GUZ1494_MISSING}} $'\nContent-Type = 'text/plain'\n")).unwrap();
    }
    for _ in 0..if reject_catalog { 1 } else { 2 } {
        let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
            .env("MCPTOOLS_CONFIG", &config)
            .env("MCPTOOLS_GUZ1494_TOKEN", "secret-token")
            .env("MCPTOOLS_GUZ1494_SHORT", "tiny")
            .args(["mcp", "catalog"])
            .output()
            .unwrap();
        assert!(
            output.status.success() != reject_catalog,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !reject_catalog {
            assert!(String::from_utf8_lossy(&output.stdout).contains("remote_echo"));
        }
        assert!(!String::from_utf8_lossy(&output.stdout).contains("secret-token"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("secret-token"));
        if template {
            assert!(!String::from_utf8_lossy(&output.stdout).contains("tiny"));
            assert!(!String::from_utf8_lossy(&output.stderr).contains("tiny"));
        }
    }
    if !reject_catalog {
        let cache = std::fs::read_to_string(dir.path().join("upstreams.cache.json")).unwrap();
        assert!(!cache.contains("secret-token"));
        if template {
            assert!(!cache.contains("tiny"));
        }
    }
    assert_eq!(
        server.join().unwrap(),
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "DELETE"
        ]
        .repeat(if reject_catalog { 1 } else { 2 })
    );
}

#[test]
fn http_header_env_missing_or_empty_skips_with_safe_names() {
    for value in [None, Some("")] {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://127.0.0.1:1/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'Bearer ${{MCPTOOLS_GUZ1494_TOKEN}}/${{MCPTOOLS_GUZ1494_MISSING}}'\n[[gateway.upstreams]]\nprefix = 'healthy'\ncommand = '/bin/sh'\nargs = {}\n[gateway.upstreams.env]\nFIXTURE_LOG = '/dev/null'\n", serde_json::json!(["-c", "sleep 0.05; exec python3 \"$@\"", "gateway-fixture", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/upstream.py")]))).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mcptools"));
        command
            .env_remove("MCPTOOLS_GUZ1494_MISSING")
            .env("MCPTOOLS_GUZ1494_TOKEN", "secret-token");
        if let Some(value) = value {
            command.env("MCPTOOLS_GUZ1494_MISSING", value);
        }
        let output = command
            .env("MCPTOOLS_CONFIG", &config)
            .args(["mcp", "catalog"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("skipping upstream remote"), "{error}");
        assert!(error.contains("Authorization"), "{error}");
        assert!(error.contains("MCPTOOLS_GUZ1494_MISSING"), "{error}");
        assert!(!error.contains("Bearer"), "{error}");
        assert!(!error.contains("secret-token"));
        let catalog = String::from_utf8_lossy(&output.stdout);
        assert!(catalog.contains("healthy_echo"), "{catalog}");
        assert!(!catalog.contains("secret-token"));
        assert!(!dir.path().join("upstreams.cache.json").exists());
    }
}

#[test]
fn http_header_env_config_check_validates_syntax_without_environment() {
    for template in [
        "Bearer ${MCPTOOLS_GUZ1494_MISSING}",
        "Bearer ${",
        "Bearer ${1X}",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'https://example.com/mcp'\n[gateway.upstreams.headers]\nAuthorization = '{template}'\n")).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
            .env("MCPTOOLS_CONFIG", &config)
            .env_remove("MCPTOOLS_GUZ1494_MISSING")
            .args(["config", "check"])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            template.ends_with("MISSING}"),
            "malformed header template accepted"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!error.contains("Bearer"));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("Bearer"));
        if output.status.success() {
            assert!(error.contains("MCPTOOLS_GUZ1494_MISSING"), "{error}");
        } else {
            assert!(error.contains("remote"), "{error}");
            assert!(error.contains("Authorization"), "{error}");
        }
    }
}

#[test]
fn http_errors_skip_upstream_without_response_secrets() {
    for status in [401, 404, 503] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = [0; 4096];
            let _ = stream.read(&mut bytes);
            write!(stream, "HTTP/1.1 {status} Error\r\nContent-Length: 12\r\nConnection: close\r\n\r\nsecret-token").unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'secret-token'\n")).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
            .env("MCPTOOLS_CONFIG", &config)
            .args(["mcp", "catalog"])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success());
        assert!(
            error.contains("warning: skipping upstream remote:"),
            "{error}"
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("remote_echo"));
        assert!(!dir.path().join("upstreams.cache.json").exists());
        assert!(!error.contains("secret-token"));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("secret-token"));
        server.join().unwrap();
    }
}

#[test]
fn config_check_rejects_insecure_http_without_secret_output() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://example.com/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'secret-token'\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("MCPTOOLS_CONFIG", &config)
        .args(["config", "check"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("secret-token"));
}

#[test]
fn cached_read_only_call_revalidates_live_catalog_and_accepts_open_sse() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let connections = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = connections.clone();
    let (release_sse_tx, release_sse_rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        for expected in [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
            "tools/call",
            "DELETE",
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut bytes = Vec::new();
            let mut buf = [0; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                assert_ne!(n, 0);
                bytes.extend_from_slice(&buf[..n]);
                let Some(end) = bytes.windows(4).position(|x| x == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&bytes[..end]);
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
                if expected == "DELETE" {
                    assert!(headers.starts_with("DELETE "));
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"
                    )
                    .unwrap();
                    break;
                }
                let request: serde_json::Value =
                    serde_json::from_slice(&bytes[end + 4..end + 4 + size]).unwrap();
                assert_eq!(request["method"], expected);
                let result = match expected {
                    "initialize" => {
                        serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}}})
                    }
                    "tools/call" => {
                        assert_eq!(request["params"]["name"], "echo");
                        serde_json::json!({"content":[{"type":"text","text":"ok"}]})
                    }
                    "tools/list" => {
                        serde_json::json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}},{"name":"write","inputSchema":{"type":"object"}}]})
                    }
                    _ => serde_json::Value::Null,
                };
                if expected == "notifications/initialized" {
                    write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                } else if expected == "tools/call" && request["id"] == 4 {
                    let event = format!(
                        "data: {}\n\n",
                        serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                    );
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n", event.len(), event).unwrap();
                    stream.flush().unwrap();
                    release_sse_rx
                        .recv_timeout(std::time::Duration::from_secs(20))
                        .expect("client must answer while the SSE stream is still open");
                } else {
                    let body =
                        serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                            .to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: session-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
                break;
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let config_text = format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\nreadOnly = ['echo']\n");
    std::fs::write(&config_path, &config_text).unwrap();
    let config = mcptools_core::config::parse(&config_text).unwrap();
    std::fs::write(dir.path().join("upstreams.cache.json"), serde_json::json!({"version":1,"fingerprint":mcptools_core::gateway::fingerprint(&config.gateway),"tools":[[{"name":"echo","inputSchema":{"type":"object"}},{"name":"write","inputSchema":{"type":"object"}}]]}).to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("MCPTOOLS_CONFIG", &config_path)
        .args(["mcp", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    writeln!(input, "{}", serde_json::json!({"jsonrpc":"2.0","id":0,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"remote_write","input":{}}}})).unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("allowWrites"), "{line}");
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 3);
    writeln!(input, "{}", serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"remote_echo","input":{}}}})).unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("ok"), "{line}");
    writeln!(input, "{}", serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"call_tool","arguments":{"name":"remote_echo","input":{}}}})).unwrap();
    let started = std::time::Instant::now();
    line.clear();
    output.read_line(&mut line).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(line.contains("ok"), "{line}");
    let _ = release_sse_tx.send(());
    drop(input);
    assert!(child.wait().unwrap().success());
    server.join().unwrap();
}

#[test]
fn http_help_and_valid_config_check_hide_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'https://example.com/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'secret-token'\n").unwrap();
    for args in [["config", "check"], ["mcp", "--help"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
            .env("MCPTOOLS_CONFIG", &config)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("secret-token"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("secret-token"));
    }
}

#[test]
fn http_timeout_reports_prefix_without_secret() {
    use std::sync::mpsc;
    let started = std::time::Instant::now();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = [0; 4096];
        let _ = stream.read(&mut bytes);
        release_rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("startup timeout must end the catalog while the upstream is still silent");
    });
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, format!("[[gateway.upstreams]]\nprefix = 'remote'\nurl = 'http://{address}/mcp'\n[gateway.upstreams.headers]\nAuthorization = 'secret-token'\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("MCPTOOLS_CONFIG", &config)
        .env("MCPTOOLS_GATEWAY_TIMEOUT_UNIT_MS", "10")
        .args(["mcp", "catalog"])
        .output()
        .unwrap();
    let _ = release_tx.send(());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success());
    assert!(
        error.contains("warning: skipping upstream remote:"),
        "{error}"
    );
    assert!(!dir.path().join("upstreams.cache.json").exists());
    assert!(!error.contains("secret-token"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("secret-token"));
    server.join().unwrap();
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(200),
        "expected startup timeout to elapse, took {:?}",
        started.elapsed()
    );
}

#[test]
fn http_upstream_answering_with_latest_protocol_version_connects() {
    use std::io::{BufRead, BufReader};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut seen = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut headers = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let line = line.to_ascii_lowercase();
                if let Some(value) = line.strip_prefix("content-length: ") {
                    length = value.trim().parse::<usize>().unwrap();
                }
                headers.push_str(&line);
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let method = request["method"].as_str().unwrap().to_owned();
            let result = match method.as_str() {
                "initialize" => {
                    serde_json::json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"tldraw-boards","title":"tldraw boards","version":"3.10.0"},"instructions":"Start with search_boards."})
                }
                "tools/list" => {
                    serde_json::json!({"tools":[{"name":"search_boards","inputSchema":{"type":"object"}}]})
                }
                _ => serde_json::Value::Null,
            };
            let (status, body) = if request.get("id").is_some() {
                (
                    "200 OK",
                    serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                        .to_string(),
                )
            } else {
                ("202 Accepted", String::new())
            };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            let done = method == "tools/list";
            seen.push((
                method,
                request["params"]["protocolVersion"]
                    .as_str()
                    .map(str::to_owned),
                headers.contains("mcp-protocol-version: 2025-11-25"),
            ));
            if done {
                break;
            }
        }
        seen
    });
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[[gateway.upstreams]]\nprefix = 'tldraw'\nurl = 'http://{address}/mcp'\n"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .env("MCPTOOLS_CONFIG", &config)
        .args(["mcp", "catalog"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("tldraw_search_boards"));
    assert_eq!(
        server.join().unwrap(),
        [
            (
                "initialize".to_owned(),
                Some("2025-11-25".to_owned()),
                false
            ),
            ("notifications/initialized".to_owned(), None, true),
            ("tools/list".to_owned(), None, true),
        ]
    );
}
