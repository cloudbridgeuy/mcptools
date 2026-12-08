mod common;

use serde_json::{json, Value};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/chain.pdf");

fn expected_sections() -> Value {
    json!([["s-1-0", "Section A", 1], ["s-1-1", "Section B", 0]])
}

fn section_summary(toc: &Value) -> Value {
    toc["sections"]
        .as_array()
        .unwrap_or_else(|| panic!("missing sections: {toc}"))
        .iter()
        .map(|section| json!([section["id"], section["title"], section["image_count"]]))
        .collect()
}

#[tokio::test]
async fn code_mode_lists_only_find_tools_execute_and_call_tool() {
    let home = tempfile::tempdir().expect("temp home");
    let mut server = common::spawn_isolated_server(&["--code-mode"], home.path())
        .expect("spawn mcptools mcp stdio --code-mode");

    let listed = server
        .request(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
        .await;
    let mut names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("missing tools: {listed}"))
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["call_tool", "execute", "find_tools"]);
}

#[tokio::test]
async fn code_mode_runs_the_discovered_tool_through_execute_and_call_tool() {
    let home = tempfile::tempdir().expect("temp home");
    let mut server = common::spawn_isolated_server(&["--code-mode"], home.path())
        .expect("spawn mcptools mcp stdio --code-mode");

    let found = server
        .tools_call("find_tools", json!({"task": "read pdf table of contents"}))
        .await;
    assert_eq!(found["structuredContent"]["backend"], "local", "{found}");
    let name = found["structuredContent"]["tools"][0]["name"]
        .as_str()
        .unwrap_or_else(|| panic!("find_tools returned no tool: {found}"));

    let input = json!({"path": FIXTURE});
    let expected = expected_sections();
    let code = format!(
        "const toc = await {name}({input});\nconst sections = toc.sections.map((s) => [s.id, s.title, s.image_count]);\nconsole.log(JSON.stringify(sections) === JSON.stringify({expected}));"
    );
    let executed = server.tools_call("execute", json!({"code": code})).await;
    assert_eq!(
        executed["structuredContent"]["logs"],
        json!(["true"]),
        "{executed}"
    );

    let called = server
        .tools_call("call_tool", json!({"name": name, "input": input}))
        .await;
    assert_ne!(called["isError"], true, "{called}");
    assert_eq!(
        section_summary(&called["structuredContent"]),
        expected,
        "{called}"
    );
}
