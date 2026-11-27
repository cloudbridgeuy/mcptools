use crate::mcp::{JsonRpcError, Tool, ToolKind};
use crate::sandbox::trace::Dispatched;
use crate::sandbox::Bindings;
use mcptools_core::sandbox::{rpc_failure_kind, tool_outcome, ToolFailure, ToolFailureKind};
use mcptools_core::trace::Outcome;
use rquickjs::function::{Async, Opt};
use rquickjs::{Ctx, Exception, Function, Value};

pub fn bound_names(tools: &[Tool], allowed: &[ToolKind]) -> Vec<String> {
    tools
        .iter()
        .filter(|tool| tool.name != "execute" && tool.name != "call_tool")
        .filter(|tool| allowed.contains(&tool.kind))
        .map(|tool| tool.name.clone())
        .collect()
}

pub fn install<'js>(ctx: &Ctx<'js>, bindings: &Bindings, code: &str) -> rquickjs::Result<()> {
    for name in &bindings.names {
        bind(ctx, bindings, name)?;
    }
    for name in mcptools_core::tool_names::called_identifiers(code) {
        if !ctx.globals().contains_key(name.as_str())? {
            bind(ctx, bindings, &name)?;
        }
    }
    Ok(())
}

fn bind<'js>(ctx: &Ctx<'js>, bindings: &Bindings, name: &str) -> rquickjs::Result<()> {
    let bound = name.to_string();
    let global = bindings.global.clone();
    let flags = bindings.flags;
    let recorder = bindings.trace.clone();
    let function = Function::new(
        ctx.clone(),
        Async(move |ctx: Ctx<'js>, input: Opt<Value<'js>>| {
            let name = bound.clone();
            let global = global.clone();
            let recorder = recorder.clone();
            async move { call(ctx, name, global, flags, recorder, input.0).await }
        }),
    )?;
    ctx.globals().set(name, function)
}

async fn call<'js>(
    ctx: Ctx<'js>,
    name: String,
    global: crate::Global,
    flags: crate::mcp::ServeFlags,
    recorder: crate::sandbox::trace::Recorder,
    input: Option<Value<'js>>,
) -> rquickjs::Result<Value<'js>> {
    let arguments = arguments(&ctx, input)?;
    let dispatched = recorder
        .dispatch("execute", &name, arguments, &global, flags)
        .await;
    settle(&ctx, &name, dispatched)
}

pub(super) fn settle<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    dispatched: Dispatched,
) -> rquickjs::Result<Value<'js>> {
    let ids = (dispatched.trace_id, dispatched.child_id);
    match dispatched.result {
        Ok(envelope) => match tool_outcome(envelope) {
            Ok(value) => to_js(ctx, &value),
            Err(failure) => Err(throw_failure(ctx, name, &ids, failure, None, None)?),
        },
        Err(err) => {
            let kind = if dispatched.outcome == Outcome::Denied {
                ToolFailureKind::Denied
            } else {
                rpc_failure_kind(err.code, &err.message)
            };
            let failure = ToolFailure {
                kind,
                message: err.message,
                details: None,
            };
            Err(throw_failure(
                ctx,
                name,
                &ids,
                failure,
                Some(err.code),
                err.data,
            )?)
        }
    }
}

fn to_js<'js>(ctx: &Ctx<'js>, value: &serde_json::Value) -> rquickjs::Result<Value<'js>> {
    let text =
        serde_json::to_string(value).map_err(|err| Exception::throw_type(ctx, &err.to_string()))?;
    ctx.json_parse(text)
}

pub(super) fn arguments<'js>(
    ctx: &Ctx<'js>,
    input: Option<Value<'js>>,
) -> rquickjs::Result<Option<serde_json::Value>> {
    let value = match input {
        None => return Ok(None),
        Some(value) if value.is_undefined() => return Ok(None),
        Some(value) => value,
    };
    let replacer = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, _key: String, value: Value<'js>| {
            if value.as_number().is_some_and(|number| !number.is_finite()) {
                return Err(Exception::throw_type(
                    &ctx,
                    "Tool arguments must not contain non-finite numbers",
                ));
            }
            Ok(value)
        },
    )?;
    match ctx.json_stringify_replacer(value, replacer)? {
        None => Ok(None),
        Some(text) => {
            let text = text.to_string()?;
            serde_json::from_str(&text)
                .map(Some)
                .map_err(|err| Exception::throw_type(ctx, &err.to_string()))
        }
    }
}

fn throw_failure<'js>(
    ctx: &Ctx<'js>,
    tool: &str,
    (trace_id, child_id): &(String, String),
    failure: ToolFailure,
    code: Option<i32>,
    data: Option<serde_json::Value>,
) -> rquickjs::Result<rquickjs::Error> {
    let exception = Exception::from_message(ctx.clone(), &failure.message)?;
    let object = exception.as_object();
    object.set("tool", tool)?;
    object.set("traceId", trace_id.as_str())?;
    object.set("childId", child_id.as_str())?;
    object.set("kind", failure.kind.as_str())?;
    if let Some(code) = code {
        object.set("code", code)?;
    }
    if let Some(data) = data {
        object.set("data", to_js(ctx, &data)?)?;
    }
    if let Some(details) = failure.details {
        object.set("details", to_js(ctx, &details)?)?;
    }
    Ok(exception.throw())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::{dispatch_tool_call, registered_tools, CallToolParams};
    use crate::sandbox::run;
    use crate::sandbox::trace::Recorder;
    use clap::Parser;
    use mcptools_core::sandbox::Limits;
    use mcptools_core::trace::{Decision, Grants, Origin, PermissionKind};
    use serde_json::json;

    fn test_global() -> crate::Global {
        #[derive(Parser)]
        struct Args {
            #[command(flatten)]
            global: crate::Global,
        }
        Args::parse_from(["mcptools"]).global
    }

    fn test_flags() -> crate::mcp::ServeFlags {
        crate::mcp::ServeFlags {
            discovery: false,
            code_mode: false,
        }
    }

    fn read_bindings() -> Bindings {
        Bindings {
            names: bound_names(&registered_tools(), &[ToolKind::Read]),
            global: test_global(),
            flags: test_flags(),
            trace: Recorder::new(Origin::Execute, Grants::default()),
        }
    }

    fn traced(names: &[&str], grants: Grants) -> (Bindings, Recorder) {
        let recorder = Recorder::new(Origin::Execute, grants);
        let bindings = Bindings {
            names: names.iter().map(|name| name.to_string()).collect(),
            global: test_global(),
            flags: test_flags(),
            trace: recorder.clone(),
        };
        (bindings, recorder)
    }

    fn clear_offline_env() {
        for key in [
            "ATLASSIAN_BASE_URL",
            "ATLASSIAN_EMAIL",
            "ATLASSIAN_API_TOKEN",
            "JIRA_BASE_URL",
            "JIRA_EMAIL",
            "JIRA_API_TOKEN",
        ] {
            std::env::remove_var(key);
        }
        crate::mcp::tools::find_tools::isolate_jev_env();
    }

    #[test]
    fn arguments_reject_nonfinite_numbers_before_json_conversion() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            for number in ["NaN", "Infinity", "-Infinity"] {
                for source in [
                    number.to_string(),
                    format!("({{nested: {{number: {number}}}}})"),
                    format!("[0, {{nested: [null, {number}]}}]"),
                ] {
                    let value = ctx.eval::<Value, _>(source).unwrap();
                    assert!(arguments(&ctx, Some(value)).is_err());
                    let error = ctx.catch().into_object().unwrap();
                    assert_eq!(error.get::<_, String>("name").unwrap(), "TypeError");
                    assert_eq!(
                        error.get::<_, String>("message").unwrap(),
                        "Tool arguments must not contain non-finite numbers"
                    );
                }
            }
        });
    }

    #[test]
    fn arguments_preserve_json_semantics_and_serialization_errors() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            assert_eq!(arguments(&ctx, None).unwrap(), None);
            for source in [
                "undefined",
                "null",
                "-1.5",
                "({number: 1e308, nil: null, omitted: undefined, values: [0, -1.5, null, undefined]})",
                "({toJSON() { return {number: 2, nil: null}; }})",
            ] {
                let value = ctx.eval::<Value, _>(source).unwrap();
                let expected = ctx
                    .json_stringify(value.clone())
                    .unwrap()
                    .map(|text| serde_json::from_str::<serde_json::Value>(&text.to_string().unwrap()).unwrap());
                assert_eq!(arguments(&ctx, Some(value)).unwrap(), expected);
            }
            for source in [
                "(() => { const value = {}; value.self = value; return value; })()",
                "1n",
                "({get value() { throw new Error('getter failed'); }})",
            ] {
                let value = ctx.eval::<Value, _>(source).unwrap();
                assert!(ctx.json_stringify(value.clone()).is_err());
                let expected = ctx.catch().into_object().unwrap();
                assert!(arguments(&ctx, Some(value)).is_err());
                let actual = ctx.catch().into_object().unwrap();
                for field in ["name", "message"] {
                    assert_eq!(
                        actual.get::<_, String>(field).unwrap(),
                        expected.get::<_, String>(field).unwrap()
                    );
                }
            }
        });
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn execute_rejects_nonfinite_milestone_order_before_dispatch() {
        for number in ["NaN", "Infinity", "-Infinity"] {
            let result = dispatch_tool_call(
                CallToolParams {
                    name: "execute".to_string(),
                    arguments: Some(json!({
                        "code": format!("return await linear_project_milestone_create({{project: '12345678-1234-1234-1234-123456789abc', name: ' ', sortOrder: {number}}})"),
                        "allowWrites": true,
                    })),
                },
                &test_global(),
                test_flags(),
            )
            .await
            .unwrap();
            assert_eq!(result["isError"], true);
            assert_eq!(result["structuredContent"]["error"]["name"], "TypeError");
            assert_eq!(
                result["structuredContent"]["error"]["message"],
                "Tool arguments must not contain non-finite numbers"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn read_only_set_has_expected_names_and_no_writes() {
        let read = bound_names(&registered_tools(), &[ToolKind::Read]);
        assert_eq!(read.len(), 66);
        assert!(read.contains(&"linear_status_list".to_string()));
        assert!(read.contains(&"file_stat".to_string()));
        assert!(!read.contains(&"http_request".to_string()));
        assert!(read.contains(&"plan_png".to_string()));
        assert!(read.contains(&"trace_get".to_string()));
        assert!(read.contains(&"trace_list".to_string()));
        assert!(!read.contains(&"plan_diff".to_string()));
        assert!(read.contains(&"plan_url".to_string()));
        assert!(!read.contains(&"plan_write".to_string()));
        assert!(read.contains(&"find_tools".to_string()));
        assert!(read.contains(&"jira_status_list".to_string()));
        assert!(read.contains(&"work_status".to_string()));
        assert!(!read.contains(&"work_status_snapshot_save".to_string()));
        assert!(read.contains(&"jira_search".to_string()));
        assert!(read.contains(&"jira_field_list".to_string()));
        assert!(read.contains(&"jira_transition_list".to_string()));
        assert!(read.contains(&"jira_link_list".to_string()));
        assert!(read.contains(&"jira_link_type_list".to_string()));
        assert!(read.contains(&"jira_board_list".to_string()));
        assert!(read.contains(&"confluence_page_get".to_string()));
        assert!(read.contains(&"linear_issue_graph".to_string()));
        assert!(read.contains(&"linear_project_status_list".to_string()));
        assert!(read.contains(&"linear_initiative_list".to_string()));
        assert!(read.contains(&"linear_initiative_get".to_string()));
        assert!(read.contains(&"linear_document_get".to_string()));
        assert!(read.contains(&"linear_document_list".to_string()));
        assert!(!read.contains(&"linear_document_create".to_string()));
        assert!(!read.contains(&"linear_document_update".to_string()));
        assert!(read.contains(&"linear_project_milestone_list".to_string()));
        assert!(read.contains(&"linear_project_update_list".to_string()));
        assert!(!read.contains(&"jira_create".to_string()));
        assert!(!read.contains(&"linear_project_create".to_string()));
        assert!(!read.contains(&"linear_project_update".to_string()));
        assert!(!read.contains(&"linear_project_update_create".to_string()));
        assert!(!read.contains(&"linear_initiative_project_add".to_string()));
        assert!(!read.contains(&"linear_issue_delete".to_string()));
        assert!(!read.contains(&"linear_comment_update".to_string()));
        assert!(!read.contains(&"linear_comment_delete".to_string()));
        assert!(!read.contains(&"bitbucket_pr_comment_add".to_string()));
        assert!(read.contains(&"bitbucket_pr_comment_list".to_string()));
        assert!(!read.contains(&"bitbucket_pr_comment_update".to_string()));
        assert!(!read.contains(&"bitbucket_pr_comment_delete".to_string()));
        assert!(!read.contains(&"bitbucket_repo_branch_create".to_string()));
        assert!(!read.contains(&"bitbucket_repo_branch_delete".to_string()));
        assert!(read.contains(&"bitbucket_deploy_key_list".to_string()));
        assert!(!read.contains(&"bitbucket_deploy_key_add".to_string()));
        assert!(!read.contains(&"bitbucket_deploy_key_remove".to_string()));
        assert!(!read.contains(&"images_generate".to_string()));
        assert!(!read.contains(&"mermaid_to_tldraw".to_string()));
        let all = bound_names(
            &registered_tools(),
            &[ToolKind::Read, ToolKind::Write, ToolKind::Spend],
        );
        assert_eq!(all.len(), 119);
        assert!(all.contains(&"http_request".to_string()));
        assert!(all.contains(&"file_stat".to_string()));
        assert!(!read.contains(&"md_render".to_string()));
        assert!(all.contains(&"md_render".to_string()));
        assert!(all.contains(&"plan_diff".to_string()));
        assert!(all.contains(&"plan_write".to_string()));
        assert!(all.contains(&"linear_document_create".to_string()));
        assert!(all.contains(&"linear_document_update".to_string()));
        assert!(!read.contains(&"linear_project_milestone_update".to_string()));
        assert!(all.contains(&"linear_project_milestone_update".to_string()));
        assert!(all.contains(&"linear_project_create".to_string()));
        assert!(all.contains(&"linear_project_update".to_string()));
        assert!(all.contains(&"linear_project_update_create".to_string()));
        assert!(all.contains(&"linear_initiative_project_add".to_string()));
        assert!(all.contains(&"linear_issue_delete".to_string()));
        assert!(all.contains(&"linear_comment_update".to_string()));
        assert!(all.contains(&"linear_comment_delete".to_string()));
        assert!(all.contains(&"jira_link_create".to_string()));
        assert!(all.contains(&"jira_link_delete".to_string()));
        assert!(all.contains(&"bitbucket_pr_comment_add".to_string()));
        assert!(all.contains(&"bitbucket_pr_comment_update".to_string()));
        assert!(all.contains(&"bitbucket_pr_comment_delete".to_string()));
        assert!(all.contains(&"bitbucket_repo_branch_create".to_string()));
        assert!(all.contains(&"bitbucket_repo_branch_delete".to_string()));
        assert!(all.contains(&"bitbucket_deploy_key_add".to_string()));
        assert!(all.contains(&"bitbucket_deploy_key_remove".to_string()));
        assert!(all.contains(&"linear_issue_restore".to_string()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn excluded_tool_is_undefined() {
        let run = run(
            "return [typeof jira_create, typeof jira_search]",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), json!(["undefined", "function"]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn success_returns_structured_content() {
        clear_offline_env();
        let first = run(
            "const r = await find_tools({ task: 'search jira issues' }); return Array.isArray(r.tools)",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(first.outcome.unwrap(), json!(true));
        let second = run(
            "return 'content' in (await find_tools({ task: 'x' }))",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(second.outcome.unwrap(), json!(false));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn error_rejects_with_code_and_message() {
        clear_offline_env();
        let global = test_global();
        let bindings = Bindings {
            names: bound_names(&registered_tools(), &[ToolKind::Read]),
            global: global.clone(),
            flags: test_flags(),
            trace: Recorder::new(Origin::Execute, Grants::default()),
        };
        let run = run(
            "try { await jira_search({ jql: 'x' }); return null } catch (e) { return [e.code, e.message, e instanceof Error, e.name] }",
            Limits::default(),
            bindings,
        )
        .await;
        let result = run.outcome.unwrap();
        let err = dispatch_tool_call(
            CallToolParams {
                name: "jira_search".to_string(),
                arguments: Some(json!({"jql": "x"})),
            },
            &global,
            test_flags(),
        )
        .await
        .unwrap_err();
        assert_eq!(result[0].as_i64(), Some(err.code as i64));
        assert_eq!(result[1].as_str(), Some(err.message.as_str()));
        assert_eq!(result[2], json!(true));
        assert_eq!(result[3], json!("Error"));
    }

    fn stub_function<'js>(
        ctx: &Ctx<'js>,
        outcome: Result<serde_json::Value, JsonRpcError>,
    ) -> Function<'js> {
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            let dispatched = Dispatched::stub(outcome.clone());
            settle(&ctx, "stub_tool", dispatched)
        })
        .unwrap()
    }

    fn eval_with_stub(
        outcome: Result<serde_json::Value, JsonRpcError>,
        script: &str,
    ) -> serde_json::Value {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let stub = stub_function(&ctx, outcome.clone());
            ctx.globals().set("stub", stub).unwrap();
            let value: Value = ctx.eval(script).unwrap();
            let text = ctx
                .json_stringify(value)
                .unwrap()
                .unwrap()
                .to_string()
                .unwrap();
            serde_json::from_str(&text).unwrap()
        })
    }

    const CATCH: &str = "(() => { try { return {ok: stub()} } catch (e) { return {tool: e.tool, kind: e.kind, message: e.message, details: e.details, code: e.code, name: e.name, isError: e instanceof Error} } })()";

    #[test]
    fn is_error_envelope_with_structured_content_throws_tool_error() {
        let envelope = json!({
            "isError": true,
            "content": [{"type": "text", "text": "quota exceeded"}],
            "structuredContent": {"code": "QUOTA"},
        });
        let caught = eval_with_stub(Ok(envelope), CATCH);
        assert_eq!(caught["tool"], "stub_tool");
        assert_eq!(caught["kind"], "tool_error");
        assert_eq!(caught["message"], "quota exceeded");
        assert_eq!(caught["details"], json!({"code": "QUOTA"}));
        assert_eq!(caught["isError"], true);
    }

    #[test]
    fn timeout_error_has_timeout_unknown_kind() {
        let err = JsonRpcError {
            code: -32603,
            message: "Upstream request timed out; outcome may be uncertain; not retried"
                .to_string(),
            data: None,
        };
        let caught = eval_with_stub(Err(err), CATCH);
        assert_eq!(caught["tool"], "stub_tool");
        assert_eq!(caught["kind"], "timeout_unknown");
        assert_eq!(caught["code"], -32603);
    }

    #[test]
    fn transport_error_has_transport_kind() {
        let err = JsonRpcError {
            code: -32603,
            message: "connection reset".to_string(),
            data: None,
        };
        let caught = eval_with_stub(Err(err), CATCH);
        assert_eq!(caught["kind"], "transport");
        assert_eq!(caught["message"], "connection reset");
        assert_eq!(caught["tool"], "stub_tool");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bad_arguments_reject_with_invalid_input_kind() {
        let err = dispatch_tool_call(
            CallToolParams {
                name: "pdf_info".to_string(),
                arguments: None,
            },
            &test_global(),
            test_flags(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, -32602);
        let caught = eval_with_stub(Err(err), CATCH);
        assert_eq!(caught["tool"], "stub_tool");
        assert_eq!(caught["kind"], "invalid_input");
        assert_eq!(caught["code"], -32602);
        let run = run(
            "try { await pdf_info(); return null } catch (e) { return e.kind }",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), json!("invalid_input"));
    }

    #[test]
    fn success_envelope_still_unwraps() {
        let envelope = json!({"content": [], "structuredContent": {"a": 1}});
        assert_eq!(eval_with_stub(Ok(envelope), CATCH), json!({"ok": {"a": 1}}));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uncaught_tool_failure_is_reported_by_execute() {
        clear_offline_env();
        let run = run("await pdf_info()", Limits::default(), read_bindings()).await;
        let output = mcptools_core::sandbox::execute_output(run);
        let error = output.error.unwrap();
        assert_eq!(error.name, "Error");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_arguments_reject_with_invalid_params() {
        let run = run(
            "try { await pdf_info(); return null } catch (e) { return e.code }",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), json!(-32602));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn concurrent_calls_resolve() {
        clear_offline_env();
        let run = run(
            "const r = await Promise.all([find_tools({task:'a'}), find_tools({task:'b'})]); return r.length",
            Limits::default(),
            read_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), json!(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn trace_covers_two_reads_one_write_and_a_caught_failure() {
        clear_offline_env();
        let dir = tempfile::tempdir().unwrap();
        let source = serde_json::to_string(dir.path().to_str().unwrap()).unwrap();
        let output = serde_json::to_string(dir.path().join("out.html").to_str().unwrap()).unwrap();
        let writes = Grants {
            writes: true,
            spend: false,
        };
        let (bindings, recorder) = traced(
            &["find_tools", "file_stat", "md_render", "pdf_info"],
            writes,
        );
        let code = format!(
            "await find_tools({{task: 'jira'}}); await file_stat({{path: {source}}}); await md_render({{markdown: '# hi', path: {output}}}); let caught; try {{ await pdf_info() }} catch (e) {{ caught = {{kind: e.kind, childId: e.childId, traceId: e.traceId}} }} return caught"
        );
        let result = run(&code, Limits::default(), bindings)
            .await
            .outcome
            .unwrap();
        let trace = recorder.snapshot();
        assert_eq!(trace.origin, Origin::Execute);
        assert_eq!(trace.grants, writes);
        let tools: Vec<&str> = trace.attempts.iter().map(|a| a.tool.as_str()).collect();
        assert_eq!(tools, ["find_tools", "file_stat", "md_render", "pdf_info"]);
        let kinds: Vec<PermissionKind> = trace.attempts.iter().map(|a| a.required).collect();
        assert_eq!(
            kinds,
            [
                PermissionKind::Read,
                PermissionKind::Read,
                PermissionKind::Write,
                PermissionKind::Read
            ]
        );
        let outcomes: Vec<Outcome> = trace.attempts.iter().map(|a| a.outcome).collect();
        assert_eq!(
            outcomes,
            [Outcome::Ok, Outcome::Ok, Outcome::Ok, Outcome::InvalidInput]
        );
        for attempt in &trace.attempts {
            assert_eq!(attempt.decision, Decision::Allowed);
            assert_eq!(attempt.grants, writes);
            assert_eq!(attempt.upstream, "builtin");
            assert!(attempt.duration_micros > 0);
            assert!(attempt.result_bytes > 0);
            assert!(attempt.child_id.starts_with(&trace.trace_id));
        }
        let failed = &trace.attempts[3];
        assert!(failed.error.is_some());
        assert_eq!(result["kind"], "invalid_input");
        assert_eq!(result["childId"], json!(failed.child_id));
        assert_eq!(result["traceId"], json!(trace.trace_id));
        let mut ids: Vec<&str> = trace.attempts.iter().map(|a| a.child_id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn denied_write_is_recorded_and_throws_denied() {
        let (bindings, recorder) = traced(&["jira_create"], Grants::default());
        let code = "try { await jira_create({summary: 'x'}); return null } catch (e) { return {kind: e.kind, message: e.message, childId: e.childId} }";
        let result = run(code, Limits::default(), bindings)
            .await
            .outcome
            .unwrap();
        let trace = recorder.snapshot();
        assert_eq!(trace.attempts.len(), 1);
        let attempt = &trace.attempts[0];
        assert_eq!(attempt.tool, "jira_create");
        assert_eq!(attempt.required, PermissionKind::Write);
        assert_eq!(attempt.decision, Decision::Denied);
        assert_eq!(attempt.outcome, Outcome::Denied);
        assert_eq!(attempt.grants, Grants::default());
        assert_eq!(attempt.result_bytes, 0);
        assert_eq!(attempt.arguments, json!({"summary": "x"}));
        assert_eq!(result["kind"], "denied");
        assert_eq!(
            result["message"],
            "jira_create is a write tool; pass allowWrites: true to execute"
        );
        assert_eq!(result["childId"], json!(attempt.child_id));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn operator_restrictions_deny_and_tighten_per_call() {
        let mcp = mcptools_core::config::parse(
            "[mcp]\ndeny_tools = ['pdf_info']\n[mcp.tool_classes]\nfind_tools = 'write'\n",
        )
        .unwrap()
        .mcp;
        let recorder = Recorder::with_restrictions(Origin::Execute, Grants::default(), mcp);
        let bindings = Bindings {
            names: vec!["find_tools".into(), "pdf_info".into()],
            global: test_global(),
            flags: test_flags(),
            trace: recorder.clone(),
        };
        let code = "const out = []; for (const f of [find_tools, pdf_info]) { try { await f({task: 'a', path: 'x'}) } catch (e) { out.push([e.kind, e.message]) } } return out";
        let result = run(code, Limits::default(), bindings)
            .await
            .outcome
            .unwrap();
        assert_eq!(
            result,
            json!([
                [
                    "denied",
                    "find_tools is a write tool; pass allowWrites: true to execute"
                ],
                [
                    "denied",
                    "pdf_info is denied by operator configuration; it cannot be used from execute"
                ]
            ])
        );
        let trace = recorder.snapshot();
        let decisions: Vec<Decision> = trace.attempts.iter().map(|a| a.decision).collect();
        assert_eq!(decisions, [Decision::Denied, Decision::Denied]);
        assert_eq!(trace.attempts[0].required, PermissionKind::Write);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn secret_arguments_are_redacted_but_counted_in_full() {
        let (bindings, recorder) = traced(&["pdf_info"], Grants::default());
        let original = json!({
            "path": "x.pdf",
            "api_key": "sk-SECRET-123",
            "headers": {"Authorization": "Bearer tok999"}
        });
        let code = format!("try {{ await pdf_info({original}) }} catch (e) {{}}");
        run(&code, Limits::default(), bindings)
            .await
            .outcome
            .unwrap();
        let trace = recorder.snapshot();
        let attempt = &trace.attempts[0];
        assert_eq!(attempt.arguments["api_key"], "[redacted]");
        assert_eq!(attempt.arguments["headers"]["Authorization"], "[redacted]");
        assert_eq!(attempt.arguments["path"], "x.pdf");
        assert_eq!(attempt.argument_bytes, original.to_string().len());
        let stored = serde_json::to_string(&trace).unwrap();
        assert!(!stored.contains("sk-SECRET-123"));
        assert!(!stored.contains("tok999"));
    }
}
