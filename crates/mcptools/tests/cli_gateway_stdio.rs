#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(25);
const SECRET: &str = "s3cr3t-read-token";

const GH: &str = r#"
[commands."gh pr list"]
exposure = "read_only"
summary = "List pull requests"
aliases = ["gh pr ls"]
output = { json = {} }
flags = [{ name = "-L, --limit", value = { name = "N", kind = "number" } }]
[commands."gh pr close"]
exposure = "write"
summary = "Close a pull request"
aliases = ["gh pr shut"]
[commands."gh pr merge"]
summary = "Merge a pull request"
aliases = ["gh pr land"]
[commands."gh whoami"]
exposure = "read_only"
env_from = { GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }
[commands."gh ready"]
exposure = "read_only"
"#;

const GH_SCRIPT: &str = r#"
[ "$1" = --version ] && { echo "gh version 2.0.0 (today)"; exit; }
echo "$*" >> gh.log
case "$*" in
  whoami) echo "$GH_TOKEN"; echo "$GH_TOKEN" >&2; exit 3 ;;
  ready) until [ -s started ]; do sleep 0.05; done ;;
  *) printf '{"args":"%s"}' "$*" ;;
esac
"#;

const REX: &str = r#"
[commands."rex whoami"]
exposure = "read_only"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
[commands."rex hold"]
exposure = "read_only"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
"#;

const REX_SCRIPT: &str = r#"
[ "$1" = --version ] && { echo "rex 1.0.1"; exit; }
case "$1" in
  hold) echo $$ >> started; until [ -e release ]; do sleep 0.05; done ;;
esac
echo "rex $*"
"#;

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["cli", "bin", "project"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
        }
        Self { dir }
    }

    fn standard() -> Self {
        let host = Self::new();
        host.program("gh", "2.0.0", GH, GH_SCRIPT);
        host.program("rex", "1.0.1", REX, REX_SCRIPT);
        host
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn profile(&self, binary: &str, version: &str, commands: &str) {
        let root = json!(self.path("project"));
        std::fs::write(
            self.path(&format!("cli/{binary}.toml")),
            format!("binary = \"{binary}\"\nversion = \"{version}\"\n[sandbox]\nallowed_roots = [{root}]\ncwd = {root}\n{commands}"),
        )
        .unwrap();
    }

    fn script(&self, place: &str, text: &str) {
        let path = self.path(place);
        std::fs::write(&path, format!("#!/bin/sh\n{text}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn program(&self, binary: &str, version: &str, commands: &str, script: &str) {
        self.profile(binary, version, commands);
        self.script(&format!("bin/{binary}"), script);
    }

    fn upstream(&self) -> String {
        let args = json!([
            "-c",
            "exec python3 \"$@\"",
            "gateway-fixture",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/upstream.py")
        ]);
        let log = json!(self.path("calls.jsonl"));
        format!("[[gateway.upstreams]]\nprefix = 'fake'\ncommand = '/bin/sh'\nargs = {args}\nreadOnly = ['echo']\n[gateway.upstreams.env]\nFIXTURE_LOG = {log}\n")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mcptools"));
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("MCPTOOLS_") || name.starts_with("JEV_") {
                command.env_remove(&key);
            }
        }
        let inherited = std::env::var("PATH").unwrap();
        command
            .args(args)
            .env("HOME", self.dir.path())
            .env("MCPTOOLS_CONFIG", self.path("config.toml"))
            .env("MCPTOOLS_GH_READ_TOKEN", SECRET)
            .env(
                "PATH",
                format!("decoy:{}:{inherited}", self.path("bin").display()),
            )
            .current_dir(self.dir.path());
        command
    }

    fn output(&self, args: &[&str]) -> std::process::Output {
        std::fs::write(self.path("config.toml"), "").unwrap();
        self.command(args).output().unwrap()
    }

    fn serve(&self, config: &str) -> Server {
        std::fs::write(self.path("config.toml"), config).unwrap();
        let mut child = self
            .command(&["mcp", "stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(self.path("stderr")).unwrap())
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
}

struct Server {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn send(&mut self, name: &str, arguments: Value) {
        writeln!(
            self.input.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
        )
        .unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.send(name, arguments);
        self.receive()
    }

    fn execute(&mut self, code: &str) -> Value {
        let response = self.call("execute", json!({"code": code}));
        assert_ne!(response["result"]["isError"], true, "{response}");
        response["result"]["structuredContent"]["result"].clone()
    }

    fn on_all_routes(&mut self, name: &str, grants: Value) -> [Value; 3] {
        let with = |extra: Value| {
            let mut arguments = grants.clone();
            let map = arguments.as_object_mut().unwrap();
            map.extend(extra.as_object().unwrap().clone());
            arguments
        };
        [
            self.call(name, with(json!({}))),
            self.call("call_tool", with(json!({"name": name, "input": {}}))),
            self.call(
                "execute",
                with(json!({"code": format!("return await {name}({{}})")})),
            ),
        ]
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.input.take();
        let _ = self.child.wait();
    }
}

fn assert_refused(responses: &[Value], reason: &str) {
    for response in responses {
        let failed = response["result"]["isError"] == true || response["error"].is_object();
        assert!(failed, "{response}");
        assert!(
            response.to_string().contains(reason),
            "{reason}: {response}"
        );
    }
}

fn eventually(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn contains_text(folder: &Path, text: &str) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return contains_text(&path, text);
        }
        String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).contains(text)
    })
}

#[test]
fn one_script_calls_two_programs_and_an_mcp_tool() {
    let host = Host::standard();
    let mut server = host.serve(&host.upstream());
    let result = server.execute(
        "const [gh, alias, rex, echo] = await Promise.all([gh_pr_list({limit: 3}), gh_pr_ls({}), rex_whoami({}), fake_echo({value: 'a'})]); return {gh, alias, rex, echo};",
    );
    assert_eq!(
        result["gh"],
        json!({"exitCode": 0, "stdout": "{\"args\":\"pr list --limit 3\"}", "stderr": ""})
    );
    assert_eq!(result["alias"]["stdout"], "{\"args\":\"pr list\"}");
    assert_eq!(result["rex"]["stdout"], "rex whoami --autostart=false\n");
    assert_eq!(result["echo"]["arguments"], json!({"value": "a"}));
    let direct = server.call("gh_pr_ls", json!({"L": 1}));
    assert_eq!(
        direct["result"]["structuredContent"]["stdout"],
        "{\"args\":\"pr list --limit 1\"}"
    );
    let called = server.call("call_tool", json!({"name": "gh_pr_list", "input": {}}));
    assert_eq!(called["result"]["structuredContent"]["exitCode"], 0);
    assert!(called["result"]["_meta"]["traceId"].is_string(), "{called}");
}

#[test]
fn disabled_commands_are_absent_and_refused() {
    let host = Host::standard();
    let catalog = host.output(&["mcp", "catalog"]);
    let catalog = String::from_utf8(catalog.stdout).unwrap();
    assert!(
        catalog.contains("gh\tgh_pr_list\tList pull requests"),
        "{catalog}"
    );
    assert!(!catalog.contains("gh_pr_merge"), "{catalog}");
    let declared = host.output(&["mcp", "declarations", "gh_pr_list"]);
    let declared = String::from_utf8(declared.stdout).unwrap();
    assert!(declared.contains("exitCode: number"), "{declared}");
    assert!(declared.contains("limit?: number"), "{declared}");
    assert!(!host
        .output(&["mcp", "declarations", "gh_pr_merge"])
        .status
        .success());
    let mut server = host.serve("");
    let found = server.call("find_tools", json!({"domain": "gh"}));
    assert!(found.to_string().contains("gh_pr_list"), "{found}");
    assert!(!found.to_string().contains("gh_pr_merge"), "{found}");
    assert_eq!(
        server.execute("return [typeof gh_pr_list, typeof gh_pr_merge, typeof gh_pr_land]"),
        json!(["function", "undefined", "undefined"])
    );
    for name in ["gh_pr_merge", "gh_pr_land"] {
        let responses = server.on_all_routes(name, json!({"allowWrites": true}));
        assert_refused(&responses, "disabled");
    }
    assert_eq!(host.read("project/gh.log"), "");
}

#[test]
fn write_commands_need_the_write_grant_on_every_route() {
    let host = Host::standard();
    let mut server = host.serve("");
    for name in ["gh_pr_close", "gh_pr_shut"] {
        for grants in [json!({}), json!({"allowSpend": true})] {
            let responses = server.on_all_routes(name, grants);
            assert_refused(
                &responses,
                "gh_pr_close is a write tool; pass allowWrites: true",
            );
        }
    }
    let nested = "return await call_tool({name: 'gh_pr_close', input: {}, allowWrites: true})";
    let nested = server.call("execute", json!({"code": nested}));
    assert_refused(&[nested], "call_tool");
    let input = server.call(
        "call_tool",
        json!({"name": "gh_pr_close", "input": {"allowWrites": true}}),
    );
    assert_refused(&[input], "allowWrites");
    assert_eq!(host.read("project/gh.log"), "");
    for response in server.on_all_routes("gh_pr_shut", json!({"allowWrites": true})) {
        assert_ne!(response["result"]["isError"], true, "{response}");
    }
    assert_eq!(host.read("project/gh.log"), "pr close\n".repeat(3));
}

#[test]
fn operator_policy_applies_to_the_canonical_name_on_every_route() {
    let host = Host::standard();
    let mut server = host
        .serve("[mcp]\ndeny_tools = ['gh_pr_list']\n[mcp.tool_classes]\nrex_whoami = 'write'\n");
    for name in ["gh_pr_list", "gh_pr_ls"] {
        let responses = server.on_all_routes(name, json!({"allowWrites": true}));
        assert_refused(&responses, "gh_pr_list is denied by operator configuration");
    }
    let responses = server.on_all_routes("rex_whoami", json!({}));
    assert_refused(&responses, "rex_whoami is a write tool");
    assert_eq!(host.read("project/gh.log"), "");
}

#[test]
fn a_misspelled_program_tool_is_suggested_but_never_run() {
    let host = Host::standard();
    let mut server = host.serve("");
    let responses = server.on_all_routes("gh_pr_lst", json!({}));
    assert_refused(&responses, "did you mean gh_pr_list");
    assert_eq!(host.read("project/gh.log"), "");
}

#[test]
fn a_failing_program_is_a_result_and_its_token_is_never_kept() {
    let host = Host::standard();
    let mut server = host.serve("[mcp]\ntrace_payloads = true\n");
    for response in server.on_all_routes("gh_whoami", json!({})) {
        assert_ne!(response["result"]["isError"], true, "{response}");
        let text = response.to_string();
        assert!(text.contains("exitCode"), "{text}");
        assert!(!text.contains(SECRET), "{text}");
    }
    let bad = server.call("gh_pr_list", json!({"limit": "x"}));
    assert_eq!(bad["error"]["code"], -32602, "{bad}");
    drop(server);
    assert!(contains_text(host.dir.path(), "cli:gh"));
    assert!(!contains_text(host.dir.path(), SECRET));
}

#[test]
fn bad_program_files_are_skipped_with_a_warning_while_others_load() {
    let host = Host::standard();
    let enabled = |command: &str| {
        format!("[commands.\"{command}\"]\nexposure = \"read_only\"\nno_subcommands = true\n")
    };
    std::fs::write(host.path("cli/broken.toml"), format!("binary = '{SECRET}")).unwrap();
    host.profile("absent-program", "1", &enabled("absent-program"));
    host.profile("inside", "1", &enabled("inside"));
    host.script("project/inside", "echo inside\n");
    std::os::unix::fs::symlink(host.path("project/inside"), host.path("bin/inside")).unwrap();
    std::fs::create_dir(host.path("decoy")).unwrap();
    host.profile("nearby", "1", &enabled("nearby"));
    host.script("decoy/nearby", "echo nearby\n");
    host.program("linear", "1", &enabled("linear issue get"), "echo no\n");
    host.program("fake", "1", &enabled("fake echo"), "echo no\n");
    host.profile("unused", "1", "[commands.unused]\n");
    let mut server = host.serve(&host.upstream());
    let result = server.execute("return [await gh_pr_list({}), await fake_echo({value: 'b'})]");
    assert_eq!(result[0]["exitCode"], 0);
    assert_eq!(result[1]["arguments"], json!({"value": "b"}));
    let stderr = host.read("stderr");
    for name in [
        "broken",
        "absent-program",
        "inside",
        "nearby",
        "linear",
        "fake",
    ] {
        assert!(stderr.contains(&format!("{name}.toml")), "{name}: {stderr}");
    }
    for name in ["gh.toml", "rex.toml", "unused.toml", SECRET] {
        assert!(!stderr.contains(name), "{name}: {stderr}");
    }
}

#[test]
fn a_version_mismatch_only_warns() {
    let host = Host::standard();
    host.program("rex", "7.7.7", REX, REX_SCRIPT);
    let mut server = host.serve("");
    let result = server.execute("return await rex_whoami({})");
    assert_eq!(result["exitCode"], 0);
    eventually("the version warning", || {
        let stderr = host.read("stderr");
        stderr.contains("rex.toml") && stderr.contains("7.7.7")
    });
    assert!(!host.read("stderr").contains("gh.toml"));
}

#[test]
fn a_hanging_version_check_never_blocks_serving() {
    let host = Host::new();
    host.program(
        "rex",
        "1.0.1",
        REX,
        "[ \"$1\" = --version ] && { echo $$ > asked; exec sleep 600; }\necho \"rex $*\"\n",
    );
    let mut server = host.serve("");
    eventually("the version check starts", || {
        !host.read("project/asked").is_empty()
    });
    assert_eq!(server.execute("return await rex_whoami({})")["exitCode"], 0);
    let checker = host.read("project/asked").trim().to_string();
    drop(server);
    eventually("the version check stops", || !is_alive(&checker));
}

#[test]
fn a_fifth_program_waits_for_a_slot_while_other_tools_run() {
    let host = Host::standard();
    let mut server = host.serve(&host.upstream());
    server.send(
        "execute",
        json!({"code": "const held = Array.from({length: 5}, () => rex_hold({})); await fake_echo({value: 'free'}); return (await Promise.all(held)).map(r => r.exitCode)"}),
    );
    let started = || host.read("project/started").lines().count();
    eventually("four programs start", || started() == 4);
    eventually("the MCP tool runs", || {
        host.read("calls.jsonl").contains("\"free\"")
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(started(), 4);
    std::fs::write(host.path("project/release"), "").unwrap();
    let response = server.receive();
    assert_eq!(
        response["result"]["structuredContent"]["result"],
        json!([0, 0, 0, 0, 0]),
        "{response}"
    );
    assert_eq!(started(), 5);
}

#[test]
fn programs_stop_when_their_run_ends_or_times_out() {
    let host = Host::standard();
    let mut server = host.serve("");
    let result = server.execute("rex_hold({}); return await gh_ready({})");
    assert_eq!(result["exitCode"], 0);
    let first = host.read("project/started").trim().to_string();
    eventually("the abandoned program stops", || !is_alive(&first));
    std::fs::remove_file(host.path("project/started")).unwrap();
    let response = server.call(
        "execute",
        json!({"code": "return await rex_hold({})", "timeoutSecs": 2}),
    );
    assert_eq!(response["result"]["isError"], true, "{response}");
    let second = host.read("project/started").trim().to_string();
    assert!(!second.is_empty());
    eventually("the timed out program stops", || !is_alive(&second));
}

#[test]
fn a_program_stops_when_the_client_of_its_run_disconnects() {
    let host = Host::standard();
    std::fs::write(host.path("config.toml"), "").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut server = host
        .command(&["mcp", "sse", "--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    eventually("the server listens", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "execute",
        "arguments": {"code": "return await rex_hold({})", "timeoutSecs": 600},
    }})
    .to_string();
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        client,
        "POST /message HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    eventually("the program starts", || {
        host.read("project/started").ends_with('\n')
    });
    let program = host.read("project/started").trim().to_string();
    assert!(is_alive(&program));
    drop(client);
    eventually("the program stops", || !is_alive(&program));
    server.kill().unwrap();
    server.wait().unwrap();
}

#[test]
fn reading_a_terminal_needs_the_write_grant() {
    let host = Host::new();
    let capture = "[commands.\"rex capture\"]\nexposure = \"write\"\nallow_restricted = true\nequals = [\"--autostart\"]\nfixed = [{ flag = \"--autostart\", value = { choice = \"false\" } }, { flag = \"--block\", value = { literal = \"logs\" } }]\n";
    host.program("rex", "1.0.1", capture, REX_SCRIPT);
    let mut server = host.serve("");
    let refused = server.on_all_routes("rex_capture", json!({}));
    assert_refused(&refused, "rex_capture is a write tool");
    for response in server.on_all_routes("rex_capture", json!({"allowWrites": true})) {
        let text = response.to_string();
        assert!(
            text.contains("rex capture --autostart=false --block logs"),
            "{text}"
        );
    }
}

#[test]
fn the_documented_rex_script_runs() {
    let docs = include_str!("../../../.claude/context/cli.md");
    let block = |language: &str, marker: &str| {
        docs.split(&format!("```{language}\n"))
            .skip(1)
            .filter_map(|block| block.split("```").next())
            .find(|block| block.contains(marker))
            .expect(marker)
            .to_string()
    };
    let host = Host::new();
    let project = host.path("project").display().to_string();
    let profile = block("toml", "binary = \"rex\"").replace("/srv/project", &project);
    std::fs::write(host.path("cli/rex.toml"), profile).unwrap();
    host.script(
        "bin/rex",
        "[ \"$*\" = version ] && { echo 'rex 1.0.1'; exit; }\nprintf '%s|' \"$HOME\" \"$@\" >> rex.log\necho >> rex.log\n",
    );
    let code = block("js", "rex_send(");
    let mut server = host.serve("");
    let refused = server.call("execute", json!({"code": code}));
    assert_refused(&[refused], "rex_send is a write tool");
    assert_eq!(host.read("project/rex.log"), "");
    let ran = server.call("execute", json!({"code": code, "allowWrites": true}));
    assert_ne!(ran["result"]["isError"], true, "{ran}");
    let home = host.path("").display().to_string();
    let home = home.trim_end_matches('/');
    let log = host.read("project/rex.log");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 3, "{log}");
    assert_eq!(
        lines[0],
        format!("{home}|send|--autostart=false|--block|logs|--|make test|")
    );
    assert_eq!(
        lines[1],
        format!("{home}|send-key|--autostart=false|--block|logs|enter|")
    );
    let object = lines[2]
        .strip_prefix(&format!(
            "{home}|api|call|session.new_layer|--autostart=false|"
        ))
        .and_then(|rest| rest.strip_suffix('|'))
        .expect(lines[2]);
    let object: Value = serde_json::from_str(object).unwrap();
    assert!(object["layout"]["block"].is_object(), "{object}");
}
