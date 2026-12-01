use super::{aliases, registered_tools, to_dual_result, JsonRpcError, ToolKind};
use crate::sandbox;
use mcptools_core::sandbox::execute_output;
use mcptools_core::trace::{Grants, Origin};

pub const DESCRIPTION: &str = r#"Default runner, one script per task: chaining, loops, polling (`await new Promise(r => setTimeout(r, 2e4))`), and allowlisted `fetch(url|URL|Request)` (GET/HEAD read; others need allowWrites). Also URL, Headers, Request, Response, AbortController, TextEncoder, present.*. Each find_tools tool is an async global, e.g. `await jira_search({ jql: "..." })`; fresh sandbox per call. toolCalls (alias attempts) counts calls, not reruns. console.log -> logs; final value -> result. timeoutSecs raises limit. Writes need allowWrites, spend allowSpend; refusals throw kind "denied". Typos run a unique read match; others throw did-you-mean."#;

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct ExecuteArgs {
    #[schemars(description = "JavaScript source to run in the sandbox.")]
    pub code: String,
    #[serde(rename = "allowWrites", default)]
    #[schemars(description = "Permits write tools to run.")]
    pub allow_writes: bool,
    #[serde(rename = "allowSpend", default)]
    #[schemars(description = "Permits spend tools to run.")]
    pub allow_spend: bool,
    #[serde(rename = "timeoutSecs", default)]
    #[schemars(description = "Run limit in seconds (min 1), capped by the server maximum.")]
    pub timeout_secs: Option<u64>,
}

pub async fn handle_execute(
    arguments: Option<serde_json::Value>,
    global: &crate::Global,
    flags: super::ServeFlags,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: ExecuteArgs = serde_json::from_value(arguments.unwrap_or(serde_json::Value::Null))
        .map_err(|e| JsonRpcError {
            code: -32602,
            message: format!("Invalid params: {e}"),
            data: None,
        })?;
    if args.timeout_secs == Some(0) {
        return Err(JsonRpcError {
            code: -32602,
            message: "Invalid params: timeoutSecs must be at least 1".into(),
            data: None,
        });
    }
    let tools = registered_tools();
    let names = aliases::extend_bindings(
        sandbox::bindings::bound_names(&tools, &[ToolKind::Read, ToolKind::Write, ToolKind::Spend]),
        &tools,
    )?;
    let recorder = sandbox::trace::Recorder::new(
        Origin::Execute,
        Grants {
            writes: args.allow_writes,
            spend: args.allow_spend,
        },
    );
    let run = sandbox::run(
        &args.code,
        global.sandbox_limits(args.timeout_secs),
        sandbox::Bindings {
            names,
            global: global.clone(),
            flags,
            trace: recorder.clone(),
        },
    )
    .await;
    let mut output = execute_output(run);
    let attempts = recorder.attempt_count();
    output.trace_id = recorder.persist().await;
    output.attempts = output.trace_id.as_ref().map(|_| attempts);
    output.tool_calls = output.attempts;
    let failed = output.error.is_some();
    let mut envelope = to_dual_result(&output)?;
    if failed {
        envelope["isError"] = serde_json::json!(true);
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::{handle_tools_call, listed_tools};
    use serde_json::json;

    fn global_with(extra: &[&str]) -> crate::Global {
        use clap::Parser;
        #[derive(clap::Parser)]
        struct Args {
            #[command(flatten)]
            global: crate::Global,
        }
        let mut argv = vec!["mcptools"];
        argv.extend_from_slice(extra);
        Args::parse_from(argv).global
    }

    fn clear_offline_env() {
        let keys: Vec<String> = std::env::vars()
            .map(|(key, _)| key)
            .filter(|key| key.starts_with("ATLASSIAN_") || key.starts_with("JIRA_"))
            .collect();
        for key in keys {
            std::env::remove_var(key);
        }
        crate::mcp::tools::find_tools::isolate_jev_env();
    }

    async fn call(
        name: &str,
        arguments: serde_json::Value,
        global: &crate::Global,
    ) -> Result<serde_json::Value, JsonRpcError> {
        handle_tools_call(
            Some(json!({"name": name, "arguments": arguments})),
            global,
            serve_flags(false),
        )
        .await
    }

    fn serve_flags(discovery: bool) -> crate::mcp::ServeFlags {
        crate::mcp::ServeFlags {
            discovery,
            code_mode: false,
        }
    }

    const KIND_PROBE: &str =
        "return [typeof jira_search, typeof jira_create, typeof images_generate, typeof execute]";

    #[tokio::test(flavor = "multi_thread")]
    async fn find_tools_then_execute_reaches_unlisted_tool() {
        clear_offline_env();
        let global = global_with(&[]);
        let found = call("find_tools", json!({"task": "search jira issues"}), &global)
            .await
            .unwrap();
        let names: Vec<&str> = found["structuredContent"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"jira_search"));
        assert!(!listed_tools(registered_tools(), serve_flags(true))
            .iter()
            .any(|tool| tool.name == "jira_search"));
        let executed = call(
            "execute",
            json!({"code": "try { await jira_search({ jql: \"x\" }); return null } catch (e) { return e.message }"}),
            &global,
        )
        .await
        .unwrap();
        let result = executed["structuredContent"]["result"].clone();
        let err = handle_tools_call(
            Some(json!({"name": "jira_search", "arguments": {"jql": "x"}})),
            &global,
            serve_flags(false),
        )
        .await
        .unwrap_err();
        assert_eq!(result, json!(err.message));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn every_tool_is_bound_and_gated_per_call() {
        let global = global_with(&[]);
        for args in [
            json!({"code": KIND_PROBE}),
            json!({"code": KIND_PROBE, "allowWrites": true}),
            json!({"code": KIND_PROBE, "allowSpend": true}),
        ] {
            let executed = call("execute", args, &global).await.unwrap();
            assert_eq!(
                executed["structuredContent"]["result"],
                json!(["function", "function", "function", "undefined"])
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn caught_denial_is_still_traced_as_denied() {
        clear_offline_env();
        let global = global_with(&[]);
        let code = "let kind; try { await jira_create({summary: 'x'}) } catch (e) { kind = e.kind } return kind";
        let executed = call("execute", json!({"code": code}), &global)
            .await
            .unwrap();
        let structured = &executed["structuredContent"];
        assert_eq!(structured["result"], json!("denied"));
        assert_eq!(structured["attempts"], json!(1));
        let id = structured["traceId"].as_str().unwrap();
        let trace = call("trace_get", json!({"traceId": id}), &global)
            .await
            .unwrap();
        let attempt = &trace["structuredContent"]["attempts"][0];
        assert_eq!(attempt["tool"], json!("jira_create"));
        assert_eq!(attempt["decision"], json!("denied"));
        assert_eq!(attempt["outcome"], json!("denied"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tool_calls_field_counts_calls_not_runs() {
        clear_offline_env();
        let global = global_with(&[]);
        let code = "await find_tools({task: 'jira'}); await find_tools({task: 'linear'}); await find_tools({task: 'pdf'}); return 1";
        let executed = call("execute", json!({"code": code}), &global)
            .await
            .unwrap();
        let structured = &executed["structuredContent"];
        assert_eq!(structured["toolCalls"], json!(3));
        assert_eq!(structured["attempts"], structured["toolCalls"]);
        let trace = stored_trace(&executed);
        assert_eq!(trace["attempts"].as_array().unwrap().len(), 3);
        let silent = call("execute", json!({"code": "return 1"}), &global)
            .await
            .unwrap();
        assert!(silent["structuredContent"].get("toolCalls").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn success_returns_logs_and_result() {
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "console.log(1); return {n: 2}"}),
            &global,
        )
        .await
        .unwrap();
        let structured = &executed["structuredContent"];
        assert_eq!(structured["logs"], json!(["1"]));
        assert_eq!(structured["result"], json!({"n": 2}));
        assert_eq!(structured["error"], json!(null));
        assert!(structured.get("attempts").is_none());
        assert!(structured.get("traceId").is_none());
        assert!(executed.get("isError").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn throw_returns_error_and_prior_logs() {
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "console.log('a'); throw new TypeError('b')"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(executed["structuredContent"]["logs"], json!(["a"]));
        assert_eq!(executed["structuredContent"]["result"], json!(null));
        assert_eq!(
            executed["structuredContent"]["error"],
            json!({"message": "b", "name": "TypeError"})
        );
        assert_eq!(executed["isError"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_returns_timeout_error_and_prior_logs() {
        let global = global_with(&["--execute-timeout-secs", "1"]);
        let executed = call(
            "execute",
            json!({"code": "console.log('a'); while (true) {}"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(executed["structuredContent"]["logs"], json!(["a"]));
        assert_eq!(
            executed["structuredContent"]["error"]["name"],
            json!("TimeoutError")
        );
        assert_eq!(executed["isError"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn output_cap_keeps_lines_that_fit() {
        let global = global_with(&["--execute-output-kb", "1"]);
        let executed = call(
            "execute",
            json!({"code": "console.log('a'); console.log('x'.repeat(2000))"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(executed["structuredContent"]["logs"], json!(["a"]));
        assert_eq!(
            executed["structuredContent"]["error"]["name"],
            json!("OutputLimitError")
        );
        assert_eq!(executed["isError"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn memory_exhaustion_returns_internal_error() {
        let global = global_with(&["--execute-memory-mb", "1"]);
        let executed = call(
            "execute",
            json!({"code": "const a=[]; while(true) a.push('x'.repeat(1<<20))"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"]["name"],
            json!("InternalError")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_code_is_invalid_params() {
        let global = global_with(&[]);
        let err = handle_tools_call(
            Some(json!({"name": "execute", "arguments": {}})),
            &global,
            serve_flags(false),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, -32602);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn write_tool_names_allow_writes_flag() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "console.log('a'); await jira_update({})"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(executed["structuredContent"]["logs"], json!(["a"]));
        assert_eq!(
            executed["structuredContent"]["error"],
            json!({
                "message": "jira_update is a write tool; pass allowWrites: true to execute",
                "name": "Error"
            })
        );
        assert_eq!(executed["structuredContent"]["result"], json!(null));
        assert_eq!(executed["isError"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn linear_issue_delete_requires_allow_writes() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "await linear_issue_delete({id: 'GUZ-479'})"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"],
            json!({
                "message": "linear_issue_delete is a write tool; pass allowWrites: true to execute",
                "name": "Error"
            })
        );
        assert_eq!(executed["isError"], json!(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn spend_tool_names_allow_spend_flag() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "await images_generate({})"}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"],
            json!({
                "message": "images_generate is a spend tool; pass allowSpend: true to execute",
                "name": "Error"
            })
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn allow_writes_does_not_cover_spend() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call(
            "execute",
            json!({"code": "await images_generate({})", "allowWrites": true}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"]["message"],
            json!("images_generate is a spend tool; pass allowSpend: true to execute")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn execute_reference_stays_plain() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call("execute", json!({"code": "execute({})"}), &global)
            .await
            .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"]["message"],
            json!("execute is not defined")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unknown_global_throws_did_you_mean() {
        clear_offline_env();
        let global = global_with(&[]);
        let executed = call("execute", json!({"code": "no_such_tool_175({})"}), &global)
            .await
            .unwrap();
        let message = executed["structuredContent"]["error"]["message"]
            .as_str()
            .unwrap();
        assert!(
            message.starts_with("Unknown tool: no_such_tool_175; did you mean "),
            "{message}"
        );
    }

    fn stored_trace(executed: &serde_json::Value) -> serde_json::Value {
        let id = executed["structuredContent"]["traceId"].as_str().unwrap();
        let path = crate::sandbox::trace::trace_dir()
            .unwrap()
            .join(format!("{id}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn execute_returns_trace_id_and_persists_the_full_trace() {
        clear_offline_env();
        let dir = tempfile::tempdir().unwrap();
        let source = serde_json::to_string(dir.path().to_str().unwrap()).unwrap();
        let output = serde_json::to_string(dir.path().join("o.html").to_str().unwrap()).unwrap();
        let code = format!(
            "await find_tools({{task: 'jira'}}); await file_stat({{path: {source}}}); await md_render({{markdown: '# hi', path: {output}}}); try {{ await pdf_info() }} catch (e) {{ return e.kind }}"
        );
        let executed = call(
            "execute",
            json!({"code": code, "allowWrites": true}),
            &global_with(&[]),
        )
        .await
        .unwrap();
        let structured = &executed["structuredContent"];
        assert_eq!(structured["result"], json!("invalid_input"));
        assert_eq!(structured["attempts"], json!(4));
        let mut keys: Vec<&str> = structured
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "attempts",
                "error",
                "logs",
                "result",
                "toolCalls",
                "traceId"
            ]
        );
        let trace = stored_trace(&executed);
        assert_eq!(trace["traceId"], structured["traceId"]);
        assert_eq!(trace["origin"], "execute");
        let attempts = trace["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 4);
        let outcomes: Vec<&str> = attempts
            .iter()
            .map(|a| a["outcome"].as_str().unwrap())
            .collect();
        assert_eq!(outcomes, ["ok", "ok", "ok", "invalid_input"]);
        assert_eq!(attempts[2]["required_permission"], "write");
        assert_eq!(attempts[2]["decision"], "allowed");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gated_write_reference_is_traced_as_denied() {
        clear_offline_env();
        let executed = call(
            "execute",
            json!({"code": "jira_update({})"}),
            &global_with(&[]),
        )
        .await
        .unwrap();
        let trace = stored_trace(&executed);
        let attempts = trace["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0]["tool"], "jira_update");
        assert_eq!(attempts[0]["decision"], "denied");
        assert_eq!(attempts[0]["outcome"], "denied");
        assert_eq!(attempts[0]["required_permission"], "write");
    }

    #[test]
    fn description_makes_execute_the_default_and_mentions_waiting() {
        assert!(!DESCRIPTION.contains("for a single call use call_tool"));
        assert!(DESCRIPTION.contains("setTimeout"));
        assert!(DESCRIPTION.contains("fetch"));
        assert!(DESCRIPTION.contains("timeoutSecs"));
        assert!(DESCRIPTION.to_lowercase().contains("default"));
        assert!(super::super::call_tool::DESCRIPTION.contains("one-off"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_secs_overrides_default_timeout() {
        let global = global_with(&["--execute-timeout-secs", "30"]);
        let executed = call(
            "execute",
            json!({"code": "await new Promise(r => setTimeout(r, 4000)); 1", "timeoutSecs": 1}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"]["name"],
            json!("TimeoutError")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_secs_is_capped_by_max_timeout() {
        let global = global_with(&[
            "--execute-timeout-secs",
            "30",
            "--execute-max-timeout-secs",
            "1",
        ]);
        let executed = call(
            "execute",
            json!({"code": "await new Promise(r => setTimeout(r, 4000)); 1", "timeoutSecs": 20}),
            &global,
        )
        .await
        .unwrap();
        assert_eq!(
            executed["structuredContent"]["error"]["name"],
            json!("TimeoutError")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_secs_zero_is_invalid() {
        let global = global_with(&[]);
        let error = call("execute", json!({"code": "1", "timeoutSecs": 0}), &global)
            .await
            .unwrap_err();
        assert_eq!(error.code, -32602);
    }
}

#[cfg(test)]
mod typo_tests {
    use crate::mcp::tools::handle_tools_call;
    use crate::mcp::{JsonRpcError, ServeFlags};
    use serde_json::{json, Value};

    fn global() -> crate::Global {
        crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        }
    }

    async fn call(name: &str, arguments: Value) -> Result<Value, JsonRpcError> {
        let flags = ServeFlags {
            discovery: false,
            code_mode: false,
        };
        handle_tools_call(
            Some(json!({"name": name, "arguments": arguments})),
            &global(),
            flags,
        )
        .await
    }

    async fn run(code: &str, allow_writes: bool) -> Value {
        let executed = call(
            "execute",
            json!({"code": code, "allowWrites": allow_writes}),
        )
        .await
        .unwrap();
        executed["structuredContent"].clone()
    }

    const CATCH: &str =
        "try { await NAME({}); return null } catch (e) { return [e.kind, e.message] }";

    fn catching(name: &str) -> String {
        CATCH.replace("NAME", name)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn write_synonym_never_runs_even_with_allow_writes() {
        let out = run(&catching("linear_ticket_destroy"), true).await;
        assert_eq!(out["result"][0], "invalid_input");
        let message = out["result"][1].as_str().unwrap();
        assert!(
            message.starts_with(
                "Unknown tool: linear_ticket_destroy; did you mean linear_issue_delete"
            ),
            "{message}"
        );
        assert!(out.get("attempts").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn read_synonym_auto_resolves_and_trace_records_requested_name() {
        let out = run(&catching("linear_ticket_view"), false).await;
        let canonical = call("linear_issue_get", json!({})).await.unwrap_err();
        assert_eq!(out["result"][1], json!(canonical.message));
        let id = out["traceId"].as_str().unwrap();
        let trace = call("trace_get", json!({"traceId": id})).await.unwrap();
        let attempt = &trace["structuredContent"]["attempts"][0];
        assert_eq!(attempt["tool"], "linear_issue_get");
        assert_eq!(attempt["requested_name"], "linear_ticket_view");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nonsense_name_throws_did_you_mean_not_reference_error() {
        let out = run(&catching("zzzz_qqqq_wwww"), false).await;
        let message = out["result"][1].as_str().unwrap();
        assert!(
            message.starts_with("Unknown tool: zzzz_qqqq_wwww; did you mean "),
            "{message}"
        );
        assert_eq!(message.matches(", ").count(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_declarations_shadow_unresolved_names() {
        let out = run(
            "const my_helper = (x) => x + 1; function other_fn() { return 5 } return [my_helper(1), other_fn()]",
            false,
        )
        .await;
        assert_eq!(out["result"], json!([2, 5]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn top_level_tools_call_and_call_tool_share_resolution() {
        for request in [
            ("linear_ticket_destroy", json!({})),
            (
                "call_tool",
                json!({"name": "linear_ticket_destroy", "allowWrites": true}),
            ),
        ] {
            let error = call(request.0, request.1).await.unwrap_err();
            assert_eq!(error.code, -32602);
            assert!(
                error.message.starts_with(
                    "Unknown tool: linear_ticket_destroy; did you mean linear_issue_delete"
                ),
                "{}",
                error.message
            );
        }
        let canonical = call("linear_issue_get", json!({})).await.unwrap_err();
        for request in [
            ("linear_ticket_view", json!({})),
            (
                "call_tool",
                json!({"name": "linear_ticket_view", "input": {}}),
            ),
        ] {
            let error = call(request.0, request.1).await.unwrap_err();
            assert_eq!(error.message, canonical.message);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_field_with_one_unknown_key_names_expected_field() {
        let error = call("trace_get", json!({"id": "x"})).await.unwrap_err();
        assert!(
            error.message.contains("did you mean traceId?"),
            "{}",
            error.message
        );
        let error = call("linear_issue_get", json!({"identifier": "GUZ-1"}))
            .await
            .unwrap_err();
        assert!(
            error.message.contains("did you mean id?"),
            "{}",
            error.message
        );
        let error = call("trace_get", json!({"id": "x", "other": 1}))
            .await
            .unwrap_err();
        assert!(!error.message.contains("did you mean"), "{}", error.message);
    }
}
