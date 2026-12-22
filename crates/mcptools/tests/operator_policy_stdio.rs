#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Server {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(dir: &std::path::Path, policy: &str) -> Self {
        let config = dir.join("config.toml");
        let upstream = json!([
            "-c",
            "exec python3 \"$@\"",
            "gateway-fixture",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/upstream.py")
        ]);
        std::fs::write(
            &config,
            format!("{policy}\n[[gateway.upstreams]]\nprefix = 'fake'\ncommand = '/bin/sh'\nargs = {upstream}\nreadOnly = ['echo']\n[gateway.upstreams.env]\nFIXTURE_LOG = {}\n", json!(dir.join("calls.jsonl"))),
        )
        .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mcptools"));
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("MCPTOOLS_") || name.starts_with("JEV_") {
                command.env_remove(&key);
            }
        }
        let mut child = command
            .args(["mcp", "stdio"])
            .env("HOME", dir)
            .env("MCPTOOLS_CONFIG", &config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            input,
            output,
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        writeln!(
            self.input.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
        )
        .unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.input.take();
        let _ = self.child.wait();
    }
}

fn text(response: &Value) -> &str {
    assert_eq!(response["result"]["isError"], true, "{response}");
    response["result"]["content"][0]["text"].as_str().unwrap()
}

#[test]
fn direct_tools_call_obeys_operator_policy_including_gateway_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), "[mcp]\ndeny_tools = ['fake_echo']\n");
    let response = server.call(
        "fake_echo",
        json!({"allowWrites": true, "allowSpend": true}),
    );
    assert_eq!(
        text(&response),
        "fake_echo is denied by operator configuration; it cannot be used from tools/call"
    );
    let log = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!log.contains("\"tools/call\""), "{log}");
}

#[test]
fn reclassified_gateway_tool_needs_the_grant_on_direct_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), "[mcp.tool_classes]\nfake_echo = 'spend'\n");
    let response = server.call("fake_echo", json!({"value": "a"}));
    assert_eq!(
        text(&response),
        "fake_echo is a spend tool; pass allowSpend: true in tools/call arguments"
    );
    let response = server.call("fake_echo", json!({"value": "a", "allowSpend": true}));
    assert_eq!(
        response["result"]["structuredContent"]["arguments"],
        json!({"value": "a"}),
        "{response}"
    );
}

#[test]
fn config_broken_after_startup_refuses_direct_calls_without_echoing_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), "");
    let response = server.call("fake_echo", json!({"value": "a"}));
    assert_ne!(response["result"]["isError"], true, "{response}");
    std::fs::write(
        dir.path().join("config.toml"),
        "[mcp]\nsk-SECRET-KEY = 'sk-SECRET-VALUE'\n",
    )
    .unwrap();
    let response = server.call("fake_echo", json!({"value": "a"}));
    assert_eq!(
        text(&response),
        "Operator policy could not be loaded from the config file, so the call is refused; run `mcptools config check`"
    );
}
