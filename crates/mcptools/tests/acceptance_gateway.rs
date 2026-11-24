#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

struct Fixture {
    dir: tempfile::TempDir,
    config: PathBuf,
    log: PathBuf,
}

impl Fixture {
    fn new(read_only: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let log = dir.path().join("calls.jsonl");
        let fixture = Self { dir, config, log };
        fixture.configure(read_only, "fake");
        fixture
    }

    fn configure(&self, read_only: bool, prefix: &str) {
        std::fs::write(
            &self.config,
            format!("[[gateway.upstreams]]\nprefix = {prefix:?}\ncommand = '/bin/sh'\nargs = {}\nreadOnly = {}\n[gateway.upstreams.env]\nFIXTURE_LOG = {}\n", json!(["-c", "sleep 0.05; exec python3 \"$@\"", "gateway-fixture", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/upstream.py")]), json!(if read_only { vec!["echo", "resolve-library-id", "query.docs"] } else { vec![] }), json!(self.log)),
        )
        .unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mcptools"));
        command.env("MCPTOOLS_CONFIG", &self.config);
        command.env_remove("JEV_PROVIDER");
        command
    }

    fn start(&self) -> Session {
        self.start_with_env(&[])
    }

    fn start_with_env(&self, extra_env: &[(&str, &str)]) -> Session {
        let mut command = self.command();
        command.envs(extra_env.iter().copied());
        let mut child = command
            .args(["mcp", "stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        Session {
            child,
            input,
            output,
        }
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

struct Session {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Session {
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        writeln!(
            self.input.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        )
        .unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.rpc("tools/call", json!({"name": name, "arguments": arguments}))["result"].clone()
    }

    fn finish(mut self) {
        self.input.take();
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn config_check_rejects_invalid_gateway_timeouts() {
    let fixture = Fixture::new(true);
    for value in ["0", "3601", "-1", "1.5", "'secret-timeout'", "true", "[]"] {
        for section in [
            "[gateway]",
            "[[gateway.upstreams]]\nprefix = 'fake'\ncommand = 'must-not-start'",
        ] {
            std::fs::write(
                &fixture.config,
                format!("{section}\ntimeout_secs = {value}\n"),
            )
            .unwrap();
            let output = fixture
                .command()
                .args(["config", "check"])
                .output()
                .unwrap();
            assert!(!output.status.success());
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                error.contains("timeout_secs") || error.contains("TOML at line"),
                "{error}"
            );
            assert!(!error.contains("secret-timeout"), "{error}");
        }
    }
    assert!(fixture.events().is_empty());
}

#[test]
fn stdio_configured_timeout_limits_calls_but_not_startup() {
    let started = Instant::now();
    std::thread::scope(|scope| {
        let handles: Vec<_> = [
            (1, None, false),
            (10, None, true),
            (1, Some(10), true),
            (10, Some(1), false),
        ]
        .into_iter()
        .map(|(shared, timeout, succeeds)| {
            scope.spawn(move || {
                let fixture = Fixture::new(true);
                let original = std::fs::read_to_string(&fixture.config).unwrap();
                let upstream = timeout.map_or_else(
                    || original.clone(),
                    |value| {
                        original.replace("prefix =", &format!("timeout_secs = {value}\nprefix ="))
                    },
                );
                std::fs::write(
                    &fixture.config,
                    format!(
                        "[gateway]\ntimeout_secs = {shared}\n{upstream}FIXTURE_START_DELAY_SECS = '0.15'\n"
                    ),
                )
                .unwrap();
                let checked = fixture
                    .command()
                    .args(["config", "check"])
                    .output()
                    .unwrap();
                assert!(
                    checked.status.success(),
                    "{}",
                    String::from_utf8_lossy(&checked.stderr)
                );
                let mut session =
                    fixture.start_with_env(&[("MCPTOOLS_GATEWAY_TIMEOUT_UNIT_MS", "100")]);
                let response = session.rpc(
                    "tools/call",
                    json!({"name":"call_tool","arguments":{"name":"fake_echo","input":{"delay_secs":0.25}}}),
                );
                if succeeds {
                    assert_eq!(
                        response["result"]["structuredContent"]["name"], "echo",
                        "{response}"
                    );
                } else {
                    assert_eq!(
                        response["error"]["message"],
                        "Upstream request timed out; outcome may be uncertain; not retried",
                        "{response}"
                    );
                }
                session.finish();
                assert_eq!(
                    fixture
                        .events()
                        .iter()
                        .filter(|event| event["method"] == "tools/call")
                        .count(),
                    1
                );
            })
        })
        .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "stdio_configured_timeout_limits_calls_but_not_startup took {:?}, expected < 10s",
        started.elapsed()
    );
}

#[test]
fn discovery_cache_and_config_invalidation() {
    let fixture = Fixture::new(false);
    let first = fixture.command().args(["mcp", "catalog"]).output().unwrap();
    assert!(first.status.success());
    assert!(String::from_utf8_lossy(&first.stdout).contains("fake\tfake_echo\t"));
    assert!(String::from_utf8_lossy(&first.stdout).contains("fake_resolve_library_id"));
    let cache: Value = serde_json::from_slice(
        &std::fs::read(fixture.dir.path().join("upstreams.cache.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cache["tools"][0][1]["name"], "resolve-library-id");
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|e| e["method"] == "tools/list")
            .count(),
        1
    );
    let second = fixture.command().args(["mcp", "catalog"]).output().unwrap();
    assert!(second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("fake_query_docs"));
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|e| e["method"] == "tools/list")
            .count(),
        2
    );
    assert!(std::fs::read_dir(fixture.dir.path()).unwrap().count() >= 3);
    fixture.configure(false, "changed");
    let changed = fixture.command().args(["mcp", "catalog"]).output().unwrap();
    assert!(changed.status.success());
    assert!(String::from_utf8_lossy(&changed.stdout).contains("changed_echo"));
    assert!(String::from_utf8_lossy(&changed.stdout).contains("changed_resolve_library_id"));
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|e| e["method"] == "tools/list")
            .count(),
        3
    );
}

fn broken_upstream_is_isolated(settings: &str, oauth: bool) {
    let fixture = Fixture::new(true);
    let content = format!(
        "{}\n[[gateway.upstreams]]\nprefix = 'broken'\n{settings}\n",
        std::fs::read_to_string(&fixture.config).unwrap()
    );
    std::fs::write(&fixture.config, &content).unwrap();
    for args in [
        vec!["mcp", "catalog"],
        vec!["mcp", "declarations", "fake_echo"],
    ] {
        let output = fixture
            .command()
            .env("XDG_DATA_HOME", fixture.dir.path().join("data"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("fake_echo"), "{stdout}");
        assert!(!stdout.contains("broken_"), "{stdout}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("secret-header-value"), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(
            stderr.contains("warning: skipping upstream broken:"),
            "{stderr}"
        );
        if oauth {
            assert!(
                stderr.contains("run mcptools gateway login broken"),
                "{stderr}"
            );
        }
        assert!(!fixture.dir.path().join("upstreams.cache.json").exists());
    }
    let config = mcptools_core::config::parse(&content).unwrap();
    let stale = json!({
        "version": 1,
        "fingerprint": mcptools_core::gateway::fingerprint(&config.gateway),
        "tools": [
            [{"name":"echo","inputSchema":{"type":"object"}}],
            [{"name":"echo","inputSchema":{"type":"object"}}]
        ]
    })
    .to_string();
    let cache_path = fixture.dir.path().join("upstreams.cache.json");
    std::fs::write(&cache_path, &stale).unwrap();
    let catalog = fixture
        .command()
        .env("XDG_DATA_HOME", fixture.dir.path().join("data"))
        .args(["mcp", "catalog"])
        .output()
        .unwrap();
    assert!(catalog.status.success());
    let stdout = String::from_utf8_lossy(&catalog.stdout);
    assert!(stdout.contains("fake_echo"));
    assert!(stdout.contains("linear_issue_list"));
    assert!(!stdout.contains("broken_echo"));
    assert_eq!(std::fs::read_to_string(&cache_path).unwrap(), stale);
    let mut child = fixture
        .command()
        .env("XDG_DATA_HOME", fixture.dir.path().join("data"))
        .args(["mcp", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut session = Session {
        input: child.stdin.take(),
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
    };
    writeln!(
        session.input.as_mut().unwrap(),
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}})
    )
    .unwrap();
    let mut line = String::new();
    assert!(
        session.output.read_line(&mut line).unwrap() > 0,
        "server exited before tools/list"
    );
    let listed: Value = serde_json::from_str(&line).unwrap();
    assert!(listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "find_tools"));
    assert!(listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "linear_issue_list"));
    assert!(session.child.try_wait().unwrap().is_none());
    let found = session.call("find_tools", json!({"domain":"fake"}));
    assert_eq!(found["structuredContent"]["tools"][0]["name"], "fake_echo");
    let missing = session.call("find_tools", json!({"domain":"broken"}));
    assert!(!missing.to_string().contains("broken_echo"));
    session.finish();
    let mut warning = String::new();
    BufReader::new(stderr).read_to_string(&mut warning).unwrap();
    assert_eq!(warning.lines().count(), 1, "{warning}");
    assert!(!warning.contains("secret-header-value"), "{warning}");
    assert!(
        warning.contains("warning: skipping upstream broken:"),
        "{warning}"
    );
    assert_eq!(std::fs::read_to_string(&cache_path).unwrap(), stale);
}

#[test]
fn exited_stdio_upstream_does_not_hide_healthy_tools() {
    broken_upstream_is_isolated("command = '/bin/sh'\nargs = ['-c', 'exit 0']", false);
}

#[test]
fn missing_oauth_login_does_not_hide_healthy_tools() {
    broken_upstream_is_isolated("url = 'http://127.0.0.1:1/mcp'\nauth = 'oauth'", true);
}

#[test]
fn missing_stdio_command_does_not_hide_healthy_tools() {
    broken_upstream_is_isolated("command = '/nonexistent/mcptools-upstream'", false);
}

#[test]
fn unreachable_http_upstream_does_not_hide_healthy_tools() {
    broken_upstream_is_isolated("url = 'http://127.0.0.1:1/mcp'", false);
}

#[test]
fn failed_catalog_fetch_does_not_hide_healthy_tools() {
    broken_upstream_is_isolated(&format!(
        "command = '/bin/sh'\nargs = {}\n[gateway.upstreams.env]\nFIXTURE_LOG = '/dev/null'\nFIXTURE_FAIL_LIST = '1'",
        json!(["-c", "sleep 0.05; exec python3 \"$@\"", "gateway-fixture", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/upstream.py")])
    ), false);
}

#[test]
fn prefixed_discovery_declarations_and_hidden_list() {
    let fixture = Fixture::new(false);
    let declarations = fixture
        .command()
        .args(["mcp", "declarations", "fake_echo"])
        .output()
        .unwrap();
    assert!(
        declarations.status.success(),
        "{}",
        String::from_utf8_lossy(&declarations.stderr)
    );
    assert!(String::from_utf8_lossy(&declarations.stdout).contains("declare function fake_echo"));
    let mut session = fixture.start();
    let found = session.call("find_tools", json!({"domain": "fake"}));
    assert_eq!(found["structuredContent"]["tools"][0]["name"], "fake_echo");
    let listed = session.rpc("tools/list", json!({}));
    assert!(!listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "fake_echo"));
    session.finish();
}

#[test]
fn forwarding_and_default_write_gate() {
    let fixture = Fixture::new(false);
    let mut session = fixture.start();
    let denied = session.call(
        "call_tool",
        json!({"name": "fake_echo", "input": {"value": "hi"}}),
    );
    assert_eq!(denied["isError"], true);
    assert!(denied["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("allowWrites"));
    assert!(!fixture.events().iter().any(|e| e["method"] == "tools/call"));
    let spend_only = session.call(
        "call_tool",
        json!({"name": "fake_echo", "input": {}, "allowSpend": true}),
    );
    assert_eq!(spend_only["isError"], true);
    let direct = session.call("fake_echo", json!({}));
    assert_eq!(direct["isError"], true);
    assert!(!fixture.events().iter().any(|e| e["method"] == "tools/call"));
    let result = session.call(
        "call_tool",
        json!({"name": "fake_echo", "input": {"value": "hi"}, "allowWrites": true}),
    );
    assert_eq!(
        result,
        json!({"content": [{"type": "text", "text": "opaque"}], "structuredContent": {"name": "echo", "arguments": {"value": "hi"}}, "_meta": {"untouched": true}})
    );
    let denied = session.call("execute", json!({"code": "return await fake_echo({})"}));
    assert!(denied["structuredContent"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("allowWrites"));
    let executed = session.call(
        "execute",
        json!({"code": "return await fake_echo({value: 'js'})", "allowWrites": true}),
    );
    assert_eq!(
        executed["structuredContent"]["result"]["arguments"]["value"],
        "js"
    );
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|e| e.get("pid").is_some())
            .count(),
        1
    );
    session.finish();
}

#[test]
fn read_only_override() {
    let fixture = Fixture::new(true);
    let warmed = fixture.command().args(["mcp", "catalog"]).output().unwrap();
    assert!(warmed.status.success());
    let mut session = fixture.start();
    let found = session.call("find_tools", json!({"domain": "fake"}));
    assert_eq!(found["structuredContent"]["tools"][0]["name"], "fake_echo");
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|event| event.get("pid").is_some())
            .count(),
        2
    );
    let result = session.call(
        "call_tool",
        json!({"name": "fake_echo", "input": {"value": "read"}}),
    );
    assert_eq!(result["structuredContent"]["arguments"]["value"], "read");
    let result = session.call(
        "execute",
        json!({"code": "return await fake_echo({value: 'read-js'})"}),
    );
    assert_eq!(
        result["structuredContent"]["result"]["arguments"]["value"],
        "read-js"
    );
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|event| event.get("pid").is_some())
            .count(),
        2
    );
    assert_eq!(
        fixture
            .events()
            .iter()
            .filter(|event| event["method"] == "tools/list")
            .count(),
        2
    );
    session.finish();
}

#[test]
fn punctuated_upstream_names_are_normalized_in_discovery() {
    let fixture = Fixture::new(true);
    let mut session = fixture.start();
    let found = session.call("find_tools", json!({"domain": "fake"}));
    let tools = found["structuredContent"]["tools"].as_array().unwrap();
    for name in ["fake_resolve_library_id", "fake_query_docs"] {
        let tool = tools.iter().find(|tool| tool["name"] == name);
        assert!(tool.is_some(), "missing normalized tool {name}: {found}");
        assert!(tool.unwrap()["declaration"]
            .as_str()
            .unwrap()
            .contains(&format!("declare function {name}(input:")));
    }
    session.finish();
}

#[test]
fn punctuated_upstream_names_have_plain_function_declarations() {
    let fixture = Fixture::new(true);
    for name in ["fake_resolve_library_id", "fake_query_docs"] {
        let output = fixture
            .command()
            .args(["mcp", "declarations", name])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout)
            .contains(&format!("declare function {name}(input:")));
    }
}

#[test]
fn punctuated_upstream_names_execute_as_plain_globals() {
    let fixture = Fixture::new(true);
    let mut session = fixture.start();
    for (name, original) in [
        ("fake_resolve_library_id", "resolve-library-id"),
        ("fake_query_docs", "query.docs"),
    ] {
        let executed = session.call(
            "execute",
            json!({"code": format!("return await {name}({{value: 'tokio'}})")}),
        );
        assert_eq!(
            executed["structuredContent"]["error"],
            Value::Null,
            "{executed}"
        );
        assert_eq!(executed["structuredContent"]["result"]["name"], original);
        assert_eq!(
            executed["structuredContent"]["result"]["arguments"]["value"],
            "tokio"
        );
    }
    session.finish();
}

#[test]
fn normalized_call_tool_forwards_original_upstream_name() {
    let fixture = Fixture::new(true);
    let mut session = fixture.start();
    for (name, original) in [
        ("fake_resolve_library_id", "resolve-library-id"),
        ("fake_query_docs", "query.docs"),
    ] {
        let called = session.call(
            "call_tool",
            json!({"name": name, "input": {"value": "tokio"}}),
        );
        assert_eq!(called["structuredContent"]["name"], original, "{called}");
        assert!(fixture
            .events()
            .iter()
            .any(|event| event["method"] == "tools/call"
                && event["params"]["name"] == original
                && event["params"]["arguments"]["value"] == "tokio"));
    }
    session.finish();
}

#[test]
fn normalization_collision_fails_startup() {
    for cached in [false, true] {
        let fixture = Fixture::new(false);
        let content = format!(
            "{}FIXTURE_TOOLS = '[\"a-b\", \"a_b\"]'\n",
            std::fs::read_to_string(&fixture.config).unwrap()
        );
        std::fs::write(&fixture.config, &content).unwrap();
        if cached {
            let config = mcptools_core::config::parse(&content).unwrap();
            let cache = json!({
                "version": 1,
                "fingerprint": mcptools_core::gateway::fingerprint(&config.gateway),
                "tools": [[
                    {"name": "a-b", "inputSchema": {"type": "object"}},
                    {"name": "a_b", "inputSchema": {"type": "object"}}
                ]]
            });
            std::fs::write(
                fixture.dir.path().join("upstreams.cache.json"),
                serde_json::to_vec(&cache).unwrap(),
            )
            .unwrap();
        }
        let output = fixture.command().args(["mcp", "catalog"]).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate tool name: fake_a_b"));
        assert!(!fixture.events().is_empty());
    }
}

#[test]
fn upstream_stopped_on_exit_and_abrupt_owner_death() {
    for abrupt in [false, true, true, true, true] {
        let fixture = Fixture::new(true);
        let mut session = fixture.start();
        let result = session.call("call_tool", json!({"name": "fake_echo", "input": {}}));
        assert!(result.get("structuredContent").is_some());
        let events = fixture.events();
        let process = events
            .iter()
            .find(|event| event.get("pid").is_some())
            .unwrap();
        let pids = [
            process["pid"].as_u64().unwrap(),
            process["descendant"].as_u64().unwrap(),
        ];
        if abrupt {
            session.child.kill().unwrap();
            session.child.wait().unwrap();
        } else {
            session.finish();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        for pid in pids {
            loop {
                let status = Command::new("ps")
                    .args(["-p", &pid.to_string(), "-o", "stat="])
                    .output()
                    .unwrap();
                if !status.status.success()
                    || String::from_utf8_lossy(&status.stdout)
                        .trim_start()
                        .starts_with('Z')
                {
                    break;
                }
                assert!(Instant::now() < deadline, "upstream {pid} orphaned");
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}
