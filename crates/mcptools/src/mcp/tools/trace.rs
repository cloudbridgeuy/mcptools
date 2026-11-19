use schemars::JsonSchema;
use serde::Deserialize;

use super::JsonRpcError;

#[derive(Deserialize, JsonSchema)]
pub struct TraceGetArgs {
    #[serde(rename = "traceId")]
    pub trace_id: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TraceListArgs {
    pub limit: Option<usize>,
}

fn invalid(message: String) -> JsonRpcError {
    JsonRpcError {
        code: -32602,
        message,
        data: None,
    }
}

fn parse<T: serde::de::DeserializeOwned>(
    arguments: Option<serde_json::Value>,
) -> Result<T, JsonRpcError> {
    serde_json::from_value(arguments.unwrap_or(serde_json::Value::Null))
        .map_err(|e| invalid(format!("Invalid arguments: {e}")))
}

fn internal(message: String) -> JsonRpcError {
    JsonRpcError {
        code: -32603,
        message: format!("Tool execution error: {message}"),
        data: None,
    }
}

pub async fn handle_trace_get(
    arguments: Option<serde_json::Value>,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: TraceGetArgs = parse(arguments)?;
    let id = mcptools_core::trace::TraceId::parse(&args.trace_id).map_err(invalid)?;
    let dir = crate::sandbox::trace::trace_dir().map_err(|e| internal(e.to_string()))?;
    let trace = crate::trace::read_trace(&dir, &id).map_err(|e| {
        let message = e.to_string();
        if message.contains("not found") {
            invalid(message)
        } else {
            internal(message)
        }
    })?;
    super::to_dual_result(trace)
}

pub async fn handle_trace_list(
    arguments: Option<serde_json::Value>,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: TraceListArgs = parse(arguments)?;
    let dir = crate::sandbox::trace::trace_dir().map_err(|e| internal(e.to_string()))?;
    let list = crate::trace::list_traces(&dir, args.limit.unwrap_or(20))
        .map_err(|e| internal(e.to_string()))?;
    super::to_dual_result(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcptools_core::trace::{Grants, Origin};
    use serde_json::json;

    fn saved(started: u64) -> String {
        let recorder = crate::sandbox::trace::Recorder::new(Origin::CallTool, Grants::default());
        let mut trace = recorder.snapshot();
        trace.started_unix_ms = started;
        crate::sandbox::trace::save_trace(&crate::sandbox::trace::trace_dir().unwrap(), &trace)
            .unwrap();
        trace.trace_id
    }

    #[tokio::test]
    async fn get_returns_the_stored_trace() {
        let id = saved(111);
        let result = handle_trace_get(Some(json!({"traceId": id})))
            .await
            .unwrap();
        assert_eq!(result["structuredContent"]["traceId"], json!(id));
        assert_eq!(result["structuredContent"]["started_unix_ms"], json!(111));
    }

    #[tokio::test]
    async fn get_rejects_malformed_ids_as_invalid_params() {
        for bad in ["../x", "ABCDEF0123456789ABCDEF0123456789", "abc123", ""] {
            let error = handle_trace_get(Some(json!({"traceId": bad})))
                .await
                .unwrap_err();
            assert_eq!(error.code, -32602, "{bad}");
        }
        let missing = handle_trace_get(Some(json!({}))).await.unwrap_err();
        assert_eq!(missing.code, -32602);
        let unknown = handle_trace_get(Some(json!({"traceId": "0".repeat(32)})))
            .await
            .unwrap_err();
        assert_eq!(unknown.code, -32602);
        assert!(unknown.message.contains("not found"));
    }

    #[tokio::test]
    async fn list_is_newest_first_and_honors_limit() {
        let older = saved(u64::MAX - 1);
        let newest = saved(u64::MAX);
        let result = handle_trace_list(Some(json!({"limit": 2}))).await.unwrap();
        let ids: Vec<&str> = result["structuredContent"]["traces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["traceId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [newest.as_str(), older.as_str()]);
        let one = handle_trace_list(Some(json!({"limit": 1}))).await.unwrap();
        assert_eq!(
            one["structuredContent"]["traces"].as_array().unwrap().len(),
            1
        );
    }
}
