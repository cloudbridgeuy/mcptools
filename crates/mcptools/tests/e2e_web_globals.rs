mod common;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn read_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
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

async fn one_shot_server(response: Vec<u8>) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let received = read_request(&mut stream).await;
        let _ = stream.write_all(&response).await;
        received
    });
    (url, task)
}

async fn silent_listener() -> (String, tokio::net::TcpListener) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    (url, listener)
}

async fn untouched(listener: &tokio::net::TcpListener) -> bool {
    tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
        .await
        .is_err()
}

async fn run(env: &[(&str, &str)], code: &str, allow_writes: bool) -> Value {
    let mut mcp = common::spawn_server(env).expect("spawn mcptools");
    let executed = if allow_writes {
        mcp.tools_call("execute", json!({"code": code, "allowWrites": true}))
            .await
    } else {
        mcp.tools_call("execute", json!({"code": code})).await
    };
    executed["structuredContent"].clone()
}

const LOCAL: &[(&str, &str)] = &[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "127.0.0.1")];

#[tokio::test(flavor = "multi_thread")]
async fn globals_are_defined() {
    let out = run(
        &[],
        "return ['URL','URLSearchParams','Headers','Request','Response','AbortController','AbortSignal','TextEncoder','TextDecoder'].map(n => typeof globalThis[n]);",
        false,
    )
    .await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(out["result"], json!(vec!["function"; 9]));
}

#[tokio::test(flavor = "multi_thread")]
async fn url_parses_and_serializes() {
    let code = r#"
        const u = new URL('https://user:pw@Example.com:8443/a/b/../c?x=1&y=a%20b#frag');
        const rel = new URL('../up?q=1', 'https://example.com/a/b/c');
        u.searchParams.append('z', 'é &');
        let invalid;
        try { new URL('not a url'); invalid = false; } catch (e) { invalid = e instanceof TypeError; }
        return {
            protocol: u.protocol, host: u.host, hostname: u.hostname, port: u.port,
            pathname: u.pathname, hash: u.hash, username: u.username, password: u.password,
            origin: u.origin, y: u.searchParams.get('y'),
            search: u.search, href: u.href, str: String(u), json: JSON.stringify({ u }),
            rel: rel.href, invalid,
        };
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "protocol": "https:",
            "host": "example.com:8443",
            "hostname": "example.com",
            "port": "8443",
            "pathname": "/a/c",
            "hash": "#frag",
            "username": "user",
            "password": "pw",
            "origin": "https://example.com:8443",
            "y": "a b",
            "search": "?x=1&y=a+b&z=%C3%A9+%26",
            "href": "https://user:pw@example.com:8443/a/c?x=1&y=a+b&z=%C3%A9+%26#frag",
            "str": "https://user:pw@example.com:8443/a/c?x=1&y=a+b&z=%C3%A9+%26#frag",
            "json": "{\"u\":\"https://user:pw@example.com:8443/a/c?x=1&y=a+b&z=%C3%A9+%26#frag\"}",
            "rel": "https://example.com/a/up?q=1",
            "invalid": true,
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn url_setters_update_href() {
    let code = r#"
        const u = new URL('http://example.com/a');
        u.pathname = '/x y';
        u.search = 'k=v';
        u.hash = 'h';
        u.searchParams.set('k', '2');
        return u.href;
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(out["result"], json!("http://example.com/x%20y?k=2#h"));
}

#[tokio::test(flavor = "multi_thread")]
async fn url_search_params_behave() {
    let code = r#"
        const p = new URLSearchParams('?a=1&b=2&a=3');
        const built = new URLSearchParams({ q: 'x y', r: '&=' });
        const pairs = new URLSearchParams([['k', 'v'], ['k', 'w']]);
        p.delete('b');
        return {
            all: p.getAll('a'), has: p.has('a'), missing: p.get('zz'), str: p.toString(),
            built: built.toString(), pairs: [...pairs].map(([k, v]) => k + v),
            keys: [...built.keys()], size: [...built].length,
        };
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "all": ["1", "3"], "has": true, "missing": null, "str": "a=1&a=3",
            "built": "q=x+y&r=%26%3D", "pairs": ["kv", "kw"], "keys": ["q", "r"], "size": 2,
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn headers_request_response_classes() {
    let code = r#"
        const h = new Headers({ 'Content-Type': 'text/plain', 'X-A': '1' });
        h.append('x-a', '2');
        h.set('X-B', 'b');
        h.delete('x-b');
        const fromPairs = new Headers([['A', '1']]);
        const copy = new Headers(h);
        const req = new Request('http://example.com/p?q=1', { method: 'post', headers: { A: 'b' }, body: 'hi' });
        const clone = new Request(req, { method: 'PUT' });
        const res = new Response('{"a":1}', { status: 201, statusText: 'Created', headers: { 'X-R': 'r' } });
        return {
            ct: h.get('content-type'), xa: h.get('X-A'), hasB: h.has('x-b'),
            entries: [...h].map(([k, v]) => k + '=' + v), copy: copy.get('x-a'), pairs: fromPairs.get('a'),
            reqMethod: req.method, reqUrl: req.url, reqHeader: req.headers.get('a'), reqBody: await req.text(),
            cloneMethod: clone.method, cloneUrl: clone.url,
            resOk: res.ok, resStatus: res.status, resText: res.statusText, resHeader: res.headers.get('x-r'),
            resJson: await res.json(), isHeaders: res.headers instanceof Headers,
            defaultStatus: new Response('x').status, defaultMethod: new Request('http://e.com').method,
        };
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "ct": "text/plain", "xa": "1, 2", "hasB": false,
            "entries": ["content-type=text/plain", "x-a=1, 2"], "copy": "1, 2", "pairs": "1",
            "reqMethod": "POST", "reqUrl": "http://example.com/p?q=1", "reqHeader": "b", "reqBody": "hi",
            "cloneMethod": "PUT", "cloneUrl": "http://example.com/p?q=1",
            "resOk": true, "resStatus": 201, "resText": "Created", "resHeader": "r",
            "resJson": {"a": 1}, "isHeaders": true,
            "defaultStatus": 200, "defaultMethod": "GET",
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn fetch_returns_real_response_and_accepts_url() {
    let (url, task) = one_shot_server(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}"
            .to_vec(),
    )
    .await;
    let code = format!(
        r#"
        const res = await fetch(new URL({url}));
        return {{
            isResponse: res instanceof Response, isHeaders: res.headers instanceof Headers,
            ok: res.ok, status: res.status, statusText: res.statusText,
            ct: res.headers.get('content-type'), json: await res.json(),
        }};
        "#,
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "isResponse": true, "isHeaders": true, "ok": true, "status": 200, "statusText": "OK",
            "ct": "application/json", "json": {"a": 1},
        })
    );
    assert_eq!(out["toolCalls"], json!(1));
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn request_object_get_is_fetched() {
    let (url, task) =
        one_shot_server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()).await;
    let code = format!(
        "const res = await fetch(new Request({url}, {{ headers: {{ 'X-Req': 'yes' }} }})); return await res.text();",
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(out["result"], json!("ok"), "{out}");
    assert_eq!(out["toolCalls"], json!(1));
    let received = String::from_utf8(task.await.unwrap())
        .unwrap()
        .to_lowercase();
    assert!(received.contains("x-req: yes"), "{received}");
}

#[tokio::test(flavor = "multi_thread")]
async fn request_post_without_allow_writes_is_denied() {
    let (url, listener) = silent_listener().await;
    let code = format!(
        "try {{ await fetch(new Request({url}, {{ method: 'POST', body: 'x' }})); return null; }} catch (e) {{ return e.kind; }}",
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(out["result"], json!("denied"), "{out}");
    assert_eq!(out["toolCalls"], json!(1));
    assert!(untouched(&listener).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn request_method_override_in_init_is_denied_without_allow_writes() {
    let (url, listener) = silent_listener().await;
    let code = format!(
        "try {{ await fetch(new Request({url}), {{ method: 'DELETE' }}); return null; }} catch (e) {{ return e.kind; }}",
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(out["result"], json!("denied"), "{out}");
    assert_eq!(out["toolCalls"], json!(1));
    assert!(untouched(&listener).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn request_post_with_allow_writes_sends_body() {
    let (url, task) =
        one_shot_server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()).await;
    let code = format!(
        "const res = await fetch(new Request({url}, {{ method: 'POST', body: 'payload', headers: {{ 'X-W': '1' }} }})); return res.status;",
        url = json!(url)
    );
    let out = run(LOCAL, &code, true).await;
    assert_eq!(out["result"], json!(200), "{out}");
    assert_eq!(out["toolCalls"], json!(1));
    let received = String::from_utf8(task.await.unwrap()).unwrap();
    assert!(received.starts_with("POST / HTTP/1.1"), "{received}");
    assert!(received.to_lowercase().contains("x-w: 1"), "{received}");
    assert!(received.ends_with("payload"), "{received}");
}

#[tokio::test(flavor = "multi_thread")]
async fn request_and_url_to_unlisted_host_are_refused() {
    let (url, listener) = silent_listener().await;
    let code = format!(
        r#"
        const results = [];
        for (const input of [new Request({url}), new URL({url}), new Request(new URL({url}))]) {{
            try {{ await fetch(input); results.push(null); }} catch (e) {{ results.push({{ kind: e.kind, message: e.message }}); }}
        }}
        return results;
        "#,
        url = json!(url)
    );
    let out = run(
        &[("MCPTOOLS_HTTP_ALLOWED_HOSTS", "example.org")],
        &code,
        false,
    )
    .await;
    let results = out["result"].as_array().expect("array result");
    assert_eq!(results.len(), 3, "{out}");
    for entry in results {
        assert_eq!(entry["kind"], json!("denied"), "{out}");
        assert!(
            entry["message"]
                .as_str()
                .unwrap_or_default()
                .contains("not allowed"),
            "{out}"
        );
    }
    assert_eq!(out["toolCalls"], json!(3));
    assert!(untouched(&listener).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn request_redirect_to_unlisted_host_is_refused() {
    let (url, task) = one_shot_server(
        b"HTTP/1.1 302 Found\r\nLocation: http://localhost:1/secret\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
    )
    .await;
    let code = format!(
        "try {{ await fetch(new Request({url})); return null; }} catch (e) {{ return {{ kind: e.kind, message: e.message }}; }}",
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(out["result"]["kind"], json!("denied"), "{out}");
    assert!(
        out["result"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not allowed"),
        "{out}"
    );
    assert_eq!(out["toolCalls"], json!(1));
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn already_aborted_signal_rejects_without_a_request() {
    let (url, listener) = silent_listener().await;
    let code = format!(
        r#"
        const c = new AbortController();
        c.abort();
        try {{ await fetch({url}, {{ signal: c.signal }}); return null; }}
        catch (e) {{ return {{ name: e.name, aborted: c.signal.aborted }}; }}
        "#,
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(
        out["result"],
        json!({"name": "AbortError", "aborted": true}),
        "{out}"
    );
    assert!(untouched(&listener).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn abort_from_timeout_rejects_pending_fetch() {
    let (url, listener) = silent_listener().await;
    let hold = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        drop(stream);
    });
    let code = format!(
        r#"
        const c = new AbortController();
        setTimeout(() => c.abort(), 50);
        const started = Date.now();
        try {{ await fetch({url}, {{ signal: c.signal }}); return null; }}
        catch (e) {{ return {{ name: e.name, fast: Date.now() - started < 3000 }}; }}
        "#,
        url = json!(url)
    );
    let out = run(LOCAL, &code, false).await;
    assert_eq!(
        out["result"],
        json!({"name": "AbortError", "fast": true}),
        "{out}"
    );
    assert_eq!(out["toolCalls"], json!(1));
    hold.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn abort_signal_events_and_reason() {
    let code = r#"
        const c = new AbortController();
        const seen = [];
        c.signal.addEventListener('abort', () => seen.push('listener'));
        c.signal.onabort = () => seen.push('onabort');
        const before = c.signal.aborted;
        c.abort();
        c.abort();
        let thrown;
        try { c.signal.throwIfAborted(); } catch (e) { thrown = e.name; }
        return { before, after: c.signal.aborted, seen, thrown, isSignal: c.signal instanceof AbortSignal,
                 pre: AbortSignal.abort().aborted };
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "before": false, "after": true, "seen": ["listener", "onabort"],
            "thrown": "AbortError", "isSignal": true, "pre": true,
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn text_encoder_and_decoder_are_utf8() {
    let code = r#"
        const enc = new TextEncoder();
        const bytes = enc.encode('héllo €😀');
        const dec = new TextDecoder();
        let unsupported;
        try { new TextDecoder('utf-16'); unsupported = false; } catch (e) { unsupported = e instanceof RangeError; }
        return {
            encoding: enc.encoding, decEncoding: dec.encoding, isU8: bytes instanceof Uint8Array,
            bytes: Array.from(bytes), round: dec.decode(bytes),
            fromBuffer: dec.decode(bytes.buffer),
            bad: dec.decode(new Uint8Array([0x68, 0xff, 0x69])),
            empty: dec.decode(), unsupported,
        };
    "#;
    let out = run(&[], code, false).await;
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!({
            "encoding": "utf-8", "decEncoding": "utf-8", "isU8": true,
            "bytes": [104, 195, 169, 108, 108, 111, 32, 226, 130, 172, 240, 159, 152, 128],
            "round": "héllo €😀", "fromBuffer": "héllo €😀",
            "bad": "h\u{fffd}i", "empty": "", "unsupported": true,
        })
    );
}
