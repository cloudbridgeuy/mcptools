mod common;

use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn execute_present_table_returns_aligned_markdown() {
    let mut mcp = common::spawn_server(&[]).expect("spawn mcptools");
    let executed = mcp
        .tools_call(
            "execute",
            json!({"code": "return present.table([{name: '日本', n: 1}, {name: 'ab', n: 22}]);"}),
        )
        .await;
    let out = executed["structuredContent"].clone();
    assert_eq!(out["error"], json!(null), "{out}");
    assert_eq!(
        out["result"],
        json!("| name | n   |\n| ---- | --- |\n| 日本 | 1   |\n| ab   | 22  |")
    );
}

const SPEC: &str = "{type: 'bar', data: {a: 3, b: 1}, title: 'Sales', width: 320, height: 200}";

#[tokio::test(flavor = "multi_thread")]
async fn execute_present_chart_writes_a_png_and_returns_markdown() {
    let state = tempfile::tempdir().expect("state dir");
    let mut mcp = common::spawn_server(&[("XDG_DATA_HOME", state.path().to_str().unwrap())])
        .expect("spawn mcptools");
    let executed = mcp
        .tools_call(
            "execute",
            json!({"code": format!("return await present.chart({SPEC});")}),
        )
        .await;
    let out = executed["structuredContent"].clone();
    assert_eq!(out["error"], json!(null), "{out}");
    let path = out["result"]["path"].as_str().expect("path");
    assert!(path.starts_with(state.path().to_str().unwrap()), "{path}");
    assert_eq!(
        out["result"]["markdown"],
        json!(format!("![Sales]({path})"))
    );
    let bytes = std::fs::read(path).expect("png file");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 320);
}

#[tokio::test(flavor = "multi_thread")]
async fn execute_present_mermaid_without_chrome_fails_fast_with_a_clear_error() {
    let state = tempfile::tempdir().expect("state dir");
    let mut mcp = common::spawn_server(&[
        ("XDG_DATA_HOME", state.path().to_str().unwrap()),
        ("CHROME", "/nonexistent/chrome"),
    ])
    .expect("spawn mcptools");
    let started = std::time::Instant::now();
    let executed = mcp
        .tools_call(
            "execute",
            json!({"code": "return await present.mermaid('graph TD; A-->B');"}),
        )
        .await;
    let out = executed["structuredContent"].clone();
    let message = out["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("Chrome 156+"), "{out}");
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
}
