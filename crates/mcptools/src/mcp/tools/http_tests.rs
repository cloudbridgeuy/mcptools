use super::http_request::{
    allowed_hosts, request_with_allowlist, request_with_allowlist_and_timeout, stat,
};
use super::{execute, ServeFlags};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn global() -> crate::Global {
    crate::Global {
        verbose: false,
        execute_timeout_secs: 30,
        execute_max_timeout_secs: 1800,
        execute_memory_mb: 64,
        execute_output_kb: 256,
    }
}

fn flags() -> ServeFlags {
    ServeFlags {
        discovery: false,
        code_mode: true,
    }
}

async fn call(input: Value) -> Result<Value, super::JsonRpcError> {
    call_allowed(input, "127.0.0.1").await
}

async fn call_allowed(input: Value, allowed: &str) -> Result<Value, super::JsonRpcError> {
    request_with_allowlist(Some(input), allowed).await
}

async fn server(response: Vec<u8>, delay: u64) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut received = Vec::new();
        let mut buf = [0; 8192];
        loop {
            let n = stream.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            received.extend_from_slice(&buf[..n]);
            if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&received[..end]).to_lowercase();
                let len = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if received.len() >= end + 4 + len {
                    break;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        let _ = stream.write_all(&response).await;
        received
    });
    (url, task)
}

fn file_allowlist(text: &str, environment: Option<&str>) -> Result<String, super::JsonRpcError> {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), text).unwrap();
    allowed_hosts(
        environment.map(std::ffi::OsStr::new),
        crate::config::load(file.path()),
    )
}

#[tokio::test]
async fn file_allowlist_allows_exact_host() {
    let allowed = file_allowlist("[http]\nallowed_hosts = ['LOCALHOST']", None).unwrap();
    let (url, task) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(), 0).await;
    let result = call_allowed(
        json!({"method":"GET", "url":url.replace("127.0.0.1", "localhost")}),
        &allowed,
    )
    .await
    .unwrap();
    assert_eq!(result["structuredContent"]["status"], 200);
    task.await.unwrap();
}

#[tokio::test]
async fn environment_replaces_file_allowlist_including_empty() {
    let text = "[http]\nallowed_hosts = ['localhost']";
    for environment in ["127.0.0.1", ""] {
        let allowed = file_allowlist(text, Some(environment)).unwrap();
        let error = call_allowed(json!({"method":"GET", "url":"http://localhost/"}), &allowed)
            .await
            .unwrap_err();
        assert!(error.message.contains("not allowed"));
    }
    let allowed = file_allowlist(text, Some(" 127.0.0.1, example.org ")).unwrap();
    let (url, task) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(), 0).await;
    let result = call_allowed(json!({"method":"GET", "url":url}), &allowed)
        .await
        .unwrap();
    assert_eq!(result["structuredContent"]["status"], 200);
    task.await.unwrap();
}

#[tokio::test]
async fn missing_or_empty_allowlist_refuses_requests() {
    for text in ["", "[http]", "[http]\nallowed_hosts = []"] {
        let allowed = file_allowlist(text, None).unwrap();
        let error = call_allowed(json!({"method":"GET", "url":"http://localhost/"}), &allowed)
            .await
            .unwrap_err();
        assert!(error.message.contains("not allowed"));
    }
    let file = tempfile::NamedTempFile::new().unwrap();
    let missing = file.path().with_extension("missing");
    let allowed = allowed_hosts(None, crate::config::load(&missing)).unwrap();
    let error = call_allowed(json!({"method":"GET", "url":"http://localhost/"}), &allowed)
        .await
        .unwrap_err();
    assert!(error.message.contains("not allowed"));
}

#[test]
fn broken_config_refuses_even_with_environment_allowlist() {
    for text in [
        "[http",
        "[http]\nallowed_hosts = ['127.0.0.1', '*.com']",
        "[http]\nunknown = true",
    ] {
        let error = file_allowlist(text, Some("127.0.0.1")).unwrap_err();
        assert_eq!(
            error.message, "Cannot load HTTP host allowlist from config",
            "request used broken config: {text}"
        );
    }
}

#[tokio::test]
async fn allowlist_denies_empty_and_other_hosts() {
    let (url, task) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(), 0).await;
    for allowed in ["", "example.org"] {
        let error = call_allowed(json!({"method":"GET", "url":url}), allowed)
            .await
            .unwrap_err();
        assert_eq!(
            error.message,
            "HTTP host is not allowed by [http].allowed_hosts or MCPTOOLS_HTTP_ALLOWED_HOSTS override"
        );
    }
    task.abort();
}

fn assert_streamed_request(request: &[u8], bytes: &[u8]) {
    let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
    assert!(headers.contains("content-length: 7"));
    assert!(headers.contains("x-size: 7"));
    assert_eq!(&request[end + 4..], bytes);
}

#[tokio::test]
async fn streams_file_with_exact_length() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let bytes = [0, 255, 128, 1, 2, 13, 10];
    std::fs::write(file.path(), bytes).unwrap();
    let (url, task) = server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        0,
    )
    .await;
    let path = file.path().to_str().unwrap();
    let size = stat(Some(json!({"path":path}))).await.unwrap()["structuredContent"]["size"]
        .as_u64()
        .unwrap();
    let result = call(
        json!({"method":"POST","url":url,"headers":{"x-size":size.to_string()},"bodyPath":path}),
    )
    .await
    .unwrap();
    assert_eq!(result["structuredContent"]["status"], 200);
    assert_streamed_request(&task.await.unwrap(), &bytes);
}

#[tokio::test]
async fn execute_chain_streams_file_with_exact_length() {
    // This must stay the only test in this file that reads or writes MCPTOOLS_HTTP_ALLOWED_HOSTS.
    std::env::set_var("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1");
    let file = tempfile::NamedTempFile::new().unwrap();
    let bytes = [0, 255, 128, 1, 2, 13, 10];
    std::fs::write(file.path(), bytes).unwrap();
    for (domain, name) in [("http", "http_request"), ("file", "file_stat")] {
        let found = super::find_tools::handle_find_tools(
            Some(json!({"domain":domain})),
            &global(),
            flags(),
        )
        .await
        .unwrap();
        assert!(found["structuredContent"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == name));
    }
    let (url, task) = server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        0,
    )
    .await;
    let code = format!("const s = await file_stat({{path:{}}}); await http_request({{method:'POST',url:{},headers:{{'x-size':String(s.size)}},bodyPath:{}}})", json!(file.path().to_str().unwrap()), json!(url), json!(file.path().to_str().unwrap()));
    let result = execute::handle_execute(
        Some(json!({"code":code, "allowWrites":true})),
        &global(),
        flags(),
    )
    .await
    .unwrap();
    assert_eq!(result["structuredContent"]["result"]["status"], 200);
    assert_eq!(result["structuredContent"]["result"]["body"], "ok");
    assert_streamed_request(&task.await.unwrap(), &bytes);
}

#[tokio::test]
async fn foreign_redirect_is_not_followed() {
    let (url, task) = server(
        b"HTTP/1.1 302 Found\r\nLocation: http://localhost:1/\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
        0,
    )
    .await;
    let result = call(json!({"method":"GET", "url":url})).await.unwrap();
    assert_eq!(result["structuredContent"]["status"], 302);
    task.await.unwrap();
}

#[tokio::test]
async fn response_is_capped() {
    let mut response = b"HTTP/1.1 200 OK\r\nContent-Length: 2097152\r\n\r\n".to_vec();
    response.extend(vec![b'x'; 2097152]);
    let (url, task) = server(response, 0).await;
    let error = call(json!({"method":"GET", "url":url})).await.unwrap_err();
    assert_eq!(error.message, "HTTP response exceeds 1 MiB");
    task.await.unwrap();
}

#[test]
fn default_http_timeout_is_ten_seconds() {
    assert_eq!(crate::tool_timeout(10), std::time::Duration::from_secs(10));
}

#[tokio::test]
async fn response_times_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = [0; 4096];
        let _ = stream.read(&mut buf).await;
        let late_answer_after = std::time::Duration::from_secs(5);
        if tokio::time::timeout(late_answer_after, release_rx)
            .await
            .is_err()
        {
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let started = std::time::Instant::now();
    let error = request_with_allowlist_and_timeout(
        Some(json!({"method":"GET", "url":url})),
        "127.0.0.1",
        std::time::Duration::from_millis(150),
    )
    .await
    .unwrap_err();
    assert_eq!(error.message, "HTTP request failed or timed out");
    assert!(started.elapsed() >= std::time::Duration::from_millis(100));
    let _ = release_tx.send(());
    task.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn fifo_body_is_rejected_without_waiting_for_a_writer() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("body");
    assert!(std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .unwrap()
        .success());
    let mut request = tokio::spawn(request_with_allowlist(
        Some(json!({"method":"POST", "url":"http://127.0.0.1:9", "bodyPath":path})),
        "127.0.0.1",
    ));
    let result = tokio::time::timeout(std::time::Duration::from_secs(1), &mut request).await;
    let result = match result {
        Ok(result) => result.unwrap(),
        Err(_) => {
            let _release = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let _ = request.await.unwrap();
            panic!("FIFO body waited for a writer");
        }
    };
    assert!(result.unwrap_err().message.contains("not a regular file"));
}

#[tokio::test]
async fn request_bodies_are_capped_before_connecting() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(32 * 1024 * 1024 + 1).unwrap();
    for body in [
        json!({"body": "x".repeat(32 * 1024 * 1024 + 1)}),
        json!({"bodyPath": file.path()}),
    ] {
        let mut input = json!({"method":"POST", "url":"http://127.0.0.1:1/"});
        input
            .as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        assert_eq!(
            call(input).await.unwrap_err().message,
            "HTTP request body exceeds 32 MiB"
        );
    }
}

#[tokio::test]
async fn file_stat_reports_size_and_regular_file_status() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"bytes").unwrap();
    let output = super::http_request::stat(Some(json!({"path":file.path()})))
        .await
        .unwrap();
    assert_eq!(output["structuredContent"], json!({"size":5,"isFile":true}));
    let directory = tempfile::tempdir().unwrap();
    let output = super::http_request::stat(Some(json!({"path":directory.path()})))
        .await
        .unwrap();
    assert_eq!(output["structuredContent"]["isFile"], false);
}

#[tokio::test]
async fn unset_allowlist_and_input_cannot_grant_access_or_connect() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    assert!(call_allowed(json!({"method":"GET", "url":url}), "")
        .await
        .unwrap_err()
        .message
        .contains("not allowed"));
    for field in ["allowedHosts", "allowlist", "MCPTOOLS_HTTP_ALLOWED_HOSTS"] {
        let mut input = json!({"method":"GET", "url":url});
        input[field] = json!(["127.0.0.1"]);
        assert!(call_allowed(input, "")
            .await
            .unwrap_err()
            .message
            .contains("Invalid http_request arguments"));
    }
    assert!(
        call_allowed(json!({"method":"GET", "url":url}), "localhost")
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn response_headers_are_selected_without_cookies() {
    let (url, task) = server(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: secret=value\r\nContent-Length: 2\r\n\r\nok".to_vec(), 0).await;
    let result = call(json!({"method":"GET", "url":url})).await.unwrap();
    assert_eq!(
        result["structuredContent"]["headers"]["content-type"],
        "text/plain"
    );
    assert!(result["structuredContent"]["headers"]
        .get("set-cookie")
        .is_none());
    task.await.unwrap();
}
