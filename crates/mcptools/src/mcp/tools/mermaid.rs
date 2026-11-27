use super::JsonRpcError;
use mcptools_core::mermaid_tldraw::MermaidToTldrawArgs;

fn invalid(error: impl std::fmt::Display) -> JsonRpcError {
    JsonRpcError {
        code: -32602,
        message: error.to_string(),
        data: None,
    }
}

pub async fn handle_mermaid_to_tldraw(
    arguments: Option<serde_json::Value>,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: MermaidToTldrawArgs =
        serde_json::from_value(arguments.unwrap_or(serde_json::Value::Null)).map_err(invalid)?;
    let request = mcptools_core::mermaid_tldraw::validate(args).map_err(invalid)?;
    let output = crate::mermaid_tldraw::run(request, crate::mermaid_tldraw::op_limit())
        .await
        .map_err(|error| JsonRpcError {
            code: -32603,
            message: error.to_string(),
            data: None,
        })?;
    super::to_dual_result(output)
}
