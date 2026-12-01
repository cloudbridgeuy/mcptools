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
