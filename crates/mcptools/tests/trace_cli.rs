use std::process::{Command, Output};

fn run(data: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .args(args)
        .env("XDG_DATA_HOME", data)
        .env("MCPTOOLS_CONFIG", data.join("none.toml"))
        .output()
        .unwrap()
}

#[test]
fn trace_cli_lists_gets_and_rejects_bad_ids() {
    let data = tempfile::tempdir().unwrap();
    let id = "9f2c0a41d7b84e53a1c6f0e28b3d5a77";
    let dir = data.path().join("mcptools/execute-traces");
    std::fs::create_dir_all(&dir).unwrap();
    let trace = serde_json::json!({
        "traceId": id, "origin": "execute", "started_unix_ms": 5,
        "grants": {"writes": false, "spend": false}, "attempts": []
    });
    std::fs::write(dir.join(format!("{id}.json")), trace.to_string()).unwrap();

    let listed = run(data.path(), &["trace", "list", "--json"]);
    assert!(listed.status.success());
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["traces"][0]["traceId"], id);

    let got = run(data.path(), &["trace", "get", id, "--json"]);
    assert!(got.status.success());
    let got: serde_json::Value = serde_json::from_slice(&got.stdout).unwrap();
    assert_eq!(got["origin"], "execute");

    for bad in ["../x", &id.to_uppercase(), &id[..31]] {
        let rejected = run(data.path(), &["trace", "get", bad]);
        assert!(!rejected.status.success(), "{bad}");
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("32 lowercase hex"));
    }
}
