mod common;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn one_shot_server(response: Vec<u8>) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local test server");
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept connection");
        let received = read_http_request(&mut stream).await;
        let _ = stream.write_all(&response).await;
        received
    });
    (url, task)
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = stream.read(&mut buf).await.expect("read request");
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
    received
}

#[tokio::test(flavor = "multi_thread")]
async fn fetch_is_defined_in_execute() {
    let mut server = common::spawn_server(&[]).expect("spawn mcptools");
    let executed = server
        .tools_call("execute", json!({"code": "typeof fetch"}))
        .await;
    assert_eq!(
        executed["structuredContent"]["error"],
        json!(null),
        "unexpected error: {executed}"
    );
    assert_eq!(executed["structuredContent"]["result"], json!("function"));
}

#[tokio::test(flavor = "multi_thread")]
async fn allowed_get_and_head_work_against_local_server() {
    let (url, task) = one_shot_server(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 11\r\n\r\nhello world"
            .to_vec(),
    )
    .await;
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        r#"
        const res = await fetch({url});
        return {{
            ok: res.ok,
            status: res.status,
            statusText: res.statusText,
            hasCt: res.headers.has('Content-Type'),
            ct: res.headers.get('content-type'),
            hasMissing: res.headers.has('x-missing'),
            missing: res.headers.get('x-missing'),
            body: await res.text(),
        }};
        "#,
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["error"],
        json!(null),
        "unexpected error: {executed}"
    );
    assert_eq!(
        executed["structuredContent"]["result"],
        json!({
            "ok": true,
            "status": 200,
            "statusText": "OK",
            "hasCt": true,
            "ct": "text/plain",
            "hasMissing": false,
            "missing": null,
            "body": "hello world",
        })
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
    task.await.unwrap();

    let (head_url, head_task) =
        one_shot_server(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n".to_vec()).await;
    let head_code = format!(
        "const res = await fetch({{ url: {url}, method: 'HEAD' }}); return {{ ok: res.ok, status: res.status, statusText: res.statusText }};",
        url = json!(head_url)
    );
    let head_exec = mcp.tools_call("execute", json!({"code": head_code})).await;
    assert_eq!(
        head_exec["structuredContent"]["error"],
        json!(null),
        "unexpected error: {head_exec}"
    );
    assert_eq!(
        head_exec["structuredContent"]["result"],
        json!({"ok": true, "status": 204, "statusText": "No Content"})
    );
    assert_eq!(head_exec["structuredContent"]["toolCalls"], json!(1));
    head_task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn json_and_text_methods_parse_body() {
    let body = r#"{"a":1,"b":"two"}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let (url, task) = one_shot_server(response.into_bytes()).await;
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        "const res = await fetch({url}); return {{ text: await res.text(), parsed: await res.json() }};",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["error"],
        json!(null),
        "unexpected error: {executed}"
    );
    assert_eq!(
        executed["structuredContent"]["result"],
        json!({"text": body, "parsed": {"a": 1, "b": "two"}})
    );
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn host_not_on_allowlist_is_refused() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "example.org")])
        .expect("spawn mcptools");
    let code = format!(
        "try {{ await fetch({url}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("denied"),
        "expected denied kind, got: {executed}"
    );
    let message = executed["structuredContent"]["result"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.contains("not allowed")
            && message.contains("[http].allowed_hosts")
            && message.contains("MCPTOOLS_HTTP_ALLOWED_HOSTS"),
        "expected not allowed error naming allowlist, got: {executed}"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err(),
        "disallowed host should not be contacted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_allowlist_refuses_fetch() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let mut mcp =
        common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "")]).expect("spawn mcptools");
    let code = format!(
        "try {{ await fetch({url}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("denied"),
        "expected denied kind, got: {executed}"
    );
    let message = executed["structuredContent"]["result"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.contains("not allowed")
            && message.contains("[http].allowed_hosts")
            && message.contains("MCPTOOLS_HTTP_ALLOWED_HOSTS"),
        "expected not allowed error naming allowlist, got: {executed}"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err(),
        "empty allowlist should not connect"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn post_without_allow_writes_is_denied() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        "try {{ await fetch({url}, {{ method: 'POST', body: 'hi' }}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("denied"),
        "expected denied kind, got: {executed}"
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err(),
        "denied POST should not connect"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn post_with_allow_writes_succeeds() {
    let (url, task) = one_shot_server(
        b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 14\r\n\r\n{\"saved\":true}"
            .to_vec(),
    )
    .await;
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        r#"
        const res = await fetch({url}, {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json', 'X-Custom': 'yes' }},
            body: '{{"ok":true}}',
        }});
        return {{ ok: res.ok, status: res.status, statusText: res.statusText, data: await res.json() }};
        "#,
        url = json!(url)
    );
    let executed = mcp
        .tools_call("execute", json!({"code": code, "allowWrites": true}))
        .await;
    assert_eq!(
        executed["structuredContent"]["error"],
        json!(null),
        "unexpected error: {executed}"
    );
    assert_eq!(
        executed["structuredContent"]["result"],
        json!({"ok": true, "status": 201, "statusText": "Created", "data": {"saved": true}})
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
    let received = String::from_utf8(task.await.unwrap()).unwrap();
    assert!(received.starts_with("POST / HTTP/1.1"), "{received}");
    let lower = received.to_lowercase();
    assert!(lower.contains("x-custom: yes"), "{received}");
    assert!(received.ends_with("{\"ok\":true}"), "{received}");
}

#[tokio::test(flavor = "multi_thread")]
async fn redirect_to_host_not_on_allowlist_is_refused() {
    let (url, task) = one_shot_server(
        b"HTTP/1.1 302 Found\r\nLocation: http://localhost:1/secret\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
    )
    .await;
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        "try {{ await fetch({url}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("denied"),
        "expected denied kind for redirect refusal, got: {executed}"
    );
    let message = executed["structuredContent"]["result"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.contains("not allowed")
            && message.contains("[http].allowed_hosts")
            && message.contains("MCPTOOLS_HTTP_ALLOWED_HOSTS"),
        "expected redirect refusal naming allowlist, got: {executed}"
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_failure_stays_transport() {
    let closed_url = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}/", listener.local_addr().unwrap())
    };
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        "try {{ await fetch({url}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(closed_url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("transport"),
        "expected transport kind for real connection failure, got: {executed}"
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn http_request_off_list_host_throws_denied() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "example.org")])
        .expect("spawn mcptools");
    let code = format!(
        "try {{ await http_request({{ method: 'GET', url: {url} }}); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let executed = mcp
        .tools_call("execute", json!({"code": code, "allowWrites": true}))
        .await;
    assert_eq!(
        executed["structuredContent"]["result"]["kind"],
        json!("denied"),
        "expected denied kind for http_request allowlist refusal, got: {executed}"
    );
    let message = executed["structuredContent"]["result"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(
        message.contains("not allowed")
            && message.contains("[http].allowed_hosts")
            && message.contains("MCPTOOLS_HTTP_ALLOWED_HOSTS"),
        "expected not allowed error naming allowlist, got: {executed}"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err(),
        "disallowed host should not be contacted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn redirect_to_allowed_host_is_followed_as_one_tool_call() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/start");
    let task = tokio::spawn(async move {
        let (mut first, _) = listener.accept().await.unwrap();
        let _ = read_http_request(&mut first).await;
        first
            .write_all(b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        let (mut second, _) = listener.accept().await.unwrap();
        let req = read_http_request(&mut second).await;
        second
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\narrived")
            .await
            .unwrap();
        req
    });
    let mut mcp = common::spawn_server(&[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")])
        .expect("spawn mcptools");
    let code = format!(
        "const res = await fetch({url}); return {{ ok: res.ok, status: res.status, text: await res.text() }};",
        url = json!(url)
    );
    let executed = mcp.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["error"],
        json!(null),
        "unexpected error: {executed}"
    );
    assert_eq!(
        executed["structuredContent"]["result"],
        json!({"ok": true, "status": 200, "text": "arrived"})
    );
    assert_eq!(executed["structuredContent"]["toolCalls"], json!(1));
    let second_req = String::from_utf8(task.await.unwrap()).unwrap();
    assert!(
        second_req.starts_with("GET /final HTTP/1.1"),
        "{second_req}"
    );
}
