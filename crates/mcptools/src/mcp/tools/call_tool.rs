use super::{aliases, is_meta_tool, registered_tools, JsonRpcError, ServeFlags};
use crate::sandbox::trace::Recorder;
use mcptools_core::gateway::ToolSource;
use mcptools_core::trace::{Grants, Origin, Outcome};

pub const DESCRIPTION: &str = r#"For a one-off call only: calls one catalog tool by name, e.g. `await tools.mcptools.call_tool({ name: "linear_issue_list", input: { team: "GUZ" } })`. For two or more calls, loops, or waiting, use execute. Use find_tools to look up names and input shapes. Write tools need allowWrites: true, spend tools need allowSpend: true."#;

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct CallToolArgs {
    #[schemars(description = "Name of the catalog tool to call.")]
    pub name: String,
    #[serde(default)]
    #[schemars(description = "Arguments object passed to the named tool.")]
    pub input: Option<serde_json::Value>,
    #[serde(rename = "allowWrites", default)]
    #[schemars(description = "Permits calling a write tool.")]
    pub allow_writes: bool,
    #[serde(rename = "allowSpend", default)]
    #[schemars(description = "Permits calling a spend tool.")]
    pub allow_spend: bool,
}

fn invalid(message: String) -> JsonRpcError {
    JsonRpcError {
        code: -32602,
        message,
        data: None,
    }
}

fn denied(message: String) -> serde_json::Value {
    serde_json::json!({
        "content": [{"type": "text", "text": message}],
        "isError": true
    })
}

pub async fn handle_call_tool(
    arguments: Option<serde_json::Value>,
    global: &crate::Global,
    flags: ServeFlags,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: CallToolArgs = serde_json::from_value(arguments.unwrap_or(serde_json::Value::Null))
        .map_err(|e| invalid(format!("Invalid params: {e}")))?;
    let tools = registered_tools();
    let name = aliases::resolve_name(&args.name, &tools)?;
    let name = name.as_str();
    if is_meta_tool(name) {
        return Err(invalid(format!(
            "{} cannot be called through call_tool",
            name
        )));
    }
    if !tools.iter().any(|tool| tool.name == name) {
        return Err(invalid(format!("Unknown tool: {}", args.name)));
    }
    let recorder = Recorder::new(
        Origin::CallTool,
        Grants {
            writes: args.allow_writes,
            spend: args.allow_spend,
        },
    );
    let dispatched =
        Box::pin(recorder.dispatch("call_tool", &args.name, args.input, global, flags)).await;
    let trace_id = recorder.persist().await;
    let mut envelope = match (dispatched.outcome, dispatched.result) {
        (Outcome::Denied, Err(error)) => denied(error.message),
        (_, result) => result?,
    };
    let forwarded = crate::gateway::tools()
        .iter()
        .any(|tool| tool.name == name && matches!(tool.source, ToolSource::Mcp(_)));
    if let (false, Some(id), Some(object)) = (forwarded, trace_id, envelope.as_object_mut()) {
        object.insert("_meta".to_string(), serde_json::json!({"traceId": id}));
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::listed_tools;
    use serde_json::json;

    fn global() -> crate::Global {
        crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        }
    }

    fn code_mode() -> ServeFlags {
        ServeFlags {
            discovery: false,
            code_mode: true,
        }
    }

    async fn call(arguments: serde_json::Value) -> Result<serde_json::Value, JsonRpcError> {
        handle_call_tool(Some(arguments), &global(), code_mode()).await
    }

    #[test]
    fn code_mode_lists_find_tools_execute_call_tool() {
        let names: Vec<String> = listed_tools(registered_tools(), code_mode())
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert_eq!(names, ["find_tools", "execute", "call_tool"]);
    }

    #[tokio::test]
    async fn read_tool_dispatches() {
        let error = call(json!({"name": "hn_read_item", "input": {}}))
            .await
            .unwrap_err();
        assert!(
            error.message.starts_with("Invalid arguments"),
            "{}",
            error.message
        );
    }

    #[tokio::test]
    async fn http_get_requires_allow_writes() {
        let result = call(
            json!({"name":"http_request", "input":{"method":"GET", "url":"http://127.0.0.1/"}}),
        )
        .await
        .unwrap();
        assert_eq!(result["isError"], json!(true));
        assert!(result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("allowWrites"));
    }

    #[tokio::test]
    async fn write_tool_requires_allow_writes() {
        let result = call(json!({"name": "jira_create", "input": {}}))
            .await
            .unwrap();
        assert_eq!(result["isError"], json!(true));
        assert_eq!(
            result["content"][0]["text"],
            json!("jira_create is a write tool; pass allowWrites: true to call_tool")
        );
    }

    #[tokio::test]
    async fn linear_issue_delete_requires_allow_writes() {
        let result = call(json!({"name": "linear_issue_delete", "input": {"id": "GUZ-479"}}))
            .await
            .unwrap();
        assert_eq!(result["isError"], json!(true));
        assert_eq!(
            result["content"][0]["text"],
            json!("linear_issue_delete is a write tool; pass allowWrites: true to call_tool")
        );
    }

    #[tokio::test]
    async fn meta_and_unknown_names_are_rejected() {
        for name in ["call_tool", "execute", "find_tools"] {
            assert_eq!(call(json!({"name": name})).await.unwrap_err().code, -32602);
        }
        let error = call(json!({"name": "nope_tool"})).await.unwrap_err();
        assert!(
            error
                .message
                .starts_with("Unknown tool: nope_tool; did you mean "),
            "{}",
            error.message
        );
    }

    fn stored_trace(result: &serde_json::Value) -> serde_json::Value {
        let id = result["_meta"]["traceId"].as_str().unwrap();
        let path = crate::sandbox::trace::trace_dir()
            .unwrap()
            .join(format!("{id}.json"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn denied_write_is_traced_with_trace_id_in_meta() {
        let result =
            call(json!({"name": "jira_create", "input": {"summary": "x", "token": "t0k"}}))
                .await
                .unwrap();
        let trace = stored_trace(&result);
        assert_eq!(trace["origin"], "call_tool");
        let attempts = trace["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0]["decision"], "denied");
        assert_eq!(attempts[0]["outcome"], "denied");
        assert!(attempts[0].get("arguments").is_none());
        assert!(!trace.to_string().contains("t0k"));
    }

    #[tokio::test]
    async fn allowed_read_failure_is_traced() {
        let error = call(json!({"name": "pdf_info", "input": {}})).await;
        assert!(error.is_err());
        let ids = std::fs::read_dir(crate::sandbox::trace::trace_dir().unwrap())
            .unwrap()
            .count();
        assert!(ids > 0);
    }
}
