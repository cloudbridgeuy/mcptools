use std::time::Duration;

pub struct Limits {
    pub timeout: Duration,
    pub memory_bytes: usize,
    pub output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(crate::config::DEFAULT_EXECUTE_TIMEOUT_SECS),
            memory_bytes: 64 * 1024 * 1024,
            output_bytes: 256 * 1024,
        }
    }
}

#[derive(Debug)]
pub struct LogBuffer {
    lines: Vec<String>,
    bytes: usize,
    cap: usize,
}

impl LogBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            lines: Vec::new(),
            bytes: 0,
            cap,
        }
    }

    pub fn push(&mut self, line: String) -> Result<(), OutputLimit> {
        if self.bytes + line.len() > self.cap {
            return Err(OutputLimit(self.cap));
        }
        self.bytes += line.len();
        self.lines.push(line);
        Ok(())
    }

    pub fn into_lines(self) -> Vec<String> {
        self.lines
    }
}

#[derive(Debug, PartialEq)]
pub struct OutputLimit(pub usize);

pub struct Run {
    pub logs: Vec<String>,
    pub outcome: Result<serde_json::Value, SandboxError>,
}

#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ExecuteOutput {
    pub logs: Vec<String>,
    pub result: serde_json::Value,
    pub error: Option<ExecuteError>,
    #[serde(rename = "traceId", default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<usize>,
    #[serde(rename = "toolCalls", default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<usize>,
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ExecuteError {
    pub message: String,
    pub name: String,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum SandboxError {
    #[error("execution timed out after {0:?}")]
    Timeout(Duration),
    #[error("output limit exceeded: {0} bytes")]
    OutputLimit(usize),
    #[error("{name}: {message}")]
    Js { name: String, message: String },
}

impl From<OutputLimit> for SandboxError {
    fn from(OutputLimit(cap): OutputLimit) -> Self {
        Self::OutputLimit(cap)
    }
}

pub fn check_size(
    logs: &[String],
    result: &serde_json::Value,
    cap: usize,
) -> Result<(), OutputLimit> {
    let log_bytes: usize = logs.iter().map(String::len).sum();
    if log_bytes + result.to_string().len() > cap {
        Err(OutputLimit(cap))
    } else {
        Ok(())
    }
}

pub fn execute_output(run: Run) -> ExecuteOutput {
    let Run { logs, outcome } = run;
    match outcome {
        Ok(result) => ExecuteOutput {
            logs,
            result,
            error: None,
            ..Default::default()
        },
        Err(err) => {
            let error = match &err {
                SandboxError::Timeout(_) => ExecuteError {
                    name: "TimeoutError".to_string(),
                    message: err.to_string(),
                },
                SandboxError::OutputLimit(_) => ExecuteError {
                    name: "OutputLimitError".to_string(),
                    message: err.to_string(),
                },
                SandboxError::Js { name, message } => ExecuteError {
                    name: name.clone(),
                    message: message.clone(),
                },
            };
            ExecuteOutput {
                logs,
                result: serde_json::Value::Null,
                error: Some(error),
                ..Default::default()
            }
        }
    }
}

pub fn tool_result(envelope: serde_json::Value) -> serde_json::Value {
    envelope
        .get("structuredContent")
        .cloned()
        .unwrap_or(envelope)
}

const FAILURE_MESSAGE_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolFailureKind {
    ToolError,
    TimeoutUnknown,
    InvalidInput,
    Transport,
    Denied,
}

impl ToolFailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToolError => "tool_error",
            Self::TimeoutUnknown => "timeout_unknown",
            Self::InvalidInput => "invalid_input",
            Self::Transport => "transport",
            Self::Denied => "denied",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolFailure {
    pub kind: ToolFailureKind,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

pub(crate) fn redact_bearer(text: &str) -> String {
    let mut words = text.split(' ').peekable();
    let mut out = Vec::new();
    while let Some(word) = words.next() {
        out.push(word.to_string());
        if word.eq_ignore_ascii_case("bearer") && words.peek().is_some() {
            words.next();
            out.push("[redacted]".to_string());
        }
    }
    out.join(" ")
}

fn safe_message(text: &str) -> String {
    let redacted = redact_bearer(text);
    match redacted.char_indices().nth(FAILURE_MESSAGE_CHARS) {
        Some((cut, _)) => format!("{}...", &redacted[..cut]),
        None => redacted,
    }
}

pub fn tool_outcome(envelope: serde_json::Value) -> Result<serde_json::Value, ToolFailure> {
    if envelope.get("isError") != Some(&serde_json::Value::Bool(true)) {
        return Ok(tool_result(envelope));
    }
    let text = envelope
        .get("content")
        .and_then(serde_json::Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(serde_json::Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let message = if text.is_empty() {
        "Tool reported an error".to_string()
    } else {
        safe_message(&text)
    };
    Err(ToolFailure {
        kind: ToolFailureKind::ToolError,
        message,
        details: envelope.get("structuredContent").cloned(),
    })
}

const JSON_RPC_INVALID_PARAMS: i32 = -32602;

pub fn rpc_failure_kind(code: i32, message: &str) -> ToolFailureKind {
    if crate::http_request::is_allowlist_denial(message) {
        ToolFailureKind::Denied
    } else if code == JSON_RPC_INVALID_PARAMS {
        ToolFailureKind::InvalidInput
    } else if message.contains("timed out") {
        ToolFailureKind::TimeoutUnknown
    } else {
        ToolFailureKind::Transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_at_cap_is_accepted() {
        let mut buffer = LogBuffer::new(4);
        assert!(buffer.push("abcd".to_string()).is_ok());
    }

    #[test]
    fn push_over_cap_is_rejected() {
        let mut buffer = LogBuffer::new(4);
        assert_eq!(buffer.push("abcde".to_string()), Err(OutputLimit(4)));
    }

    #[test]
    fn check_size_boundary() {
        let at_logs = vec!["xx".to_string()];
        assert_eq!(check_size(&at_logs, &serde_json::json!(""), 4), Ok(()));
        let over_logs = vec!["xxx".to_string()];
        assert_eq!(
            check_size(&over_logs, &serde_json::json!(""), 4),
            Err(OutputLimit(4))
        );
    }

    #[test]
    fn execute_output_ok_passes_logs_through() {
        let output = execute_output(Run {
            logs: vec!["a".to_string()],
            outcome: Ok(serde_json::json!(2)),
        });
        assert_eq!(
            output,
            ExecuteOutput {
                logs: vec!["a".to_string()],
                result: serde_json::json!(2),
                error: None,
                ..Default::default()
            }
        );
    }

    #[test]
    fn execute_output_timeout_names_timeout_error() {
        let err = SandboxError::Timeout(Duration::from_secs(1));
        let message = err.to_string();
        let output = execute_output(Run {
            logs: vec!["a".to_string()],
            outcome: Err(err),
        });
        assert_eq!(
            output,
            ExecuteOutput {
                logs: vec!["a".to_string()],
                result: serde_json::Value::Null,
                error: Some(ExecuteError {
                    name: "TimeoutError".to_string(),
                    message,
                }),
                ..Default::default()
            }
        );
    }

    #[test]
    fn execute_output_limit_names_output_limit_error() {
        let err = SandboxError::OutputLimit(4);
        let message = err.to_string();
        let output = execute_output(Run {
            logs: vec!["a".to_string()],
            outcome: Err(err),
        });
        assert_eq!(
            output,
            ExecuteOutput {
                logs: vec!["a".to_string()],
                result: serde_json::Value::Null,
                error: Some(ExecuteError {
                    name: "OutputLimitError".to_string(),
                    message,
                }),
                ..Default::default()
            }
        );
    }

    #[test]
    fn execute_output_js_passes_name_and_message_through() {
        let output = execute_output(Run {
            logs: vec!["a".to_string()],
            outcome: Err(SandboxError::Js {
                name: "TypeError".to_string(),
                message: "x".to_string(),
            }),
        });
        assert_eq!(
            output,
            ExecuteOutput {
                logs: vec!["a".to_string()],
                result: serde_json::Value::Null,
                error: Some(ExecuteError {
                    name: "TypeError".to_string(),
                    message: "x".to_string(),
                }),
                ..Default::default()
            }
        );
    }

    #[test]
    fn tool_result_prefers_structured_content() {
        let envelope = serde_json::json!({
            "content": [{"type": "text", "text": "{}"}],
            "structuredContent": {"tools": []},
        });
        assert_eq!(tool_result(envelope), serde_json::json!({"tools": []}));
    }

    #[test]
    fn tool_result_falls_back_to_envelope() {
        let envelope = serde_json::json!({
            "content": [{"type": "text", "text": "{}"}],
        });
        assert_eq!(tool_result(envelope.clone()), envelope);
    }

    #[test]
    fn tool_outcome_passes_success_through() {
        let envelope = serde_json::json!({"content": [], "structuredContent": {"a": 1}});
        assert_eq!(tool_outcome(envelope), Ok(serde_json::json!({"a": 1})));
    }

    #[test]
    fn tool_outcome_is_error_fails_with_text_and_details() {
        let envelope = serde_json::json!({
            "isError": true,
            "content": [{"type": "text", "text": "denied: Bearer abc123 rejected"}],
            "structuredContent": {"code": "E1"},
        });
        let failure = tool_outcome(envelope).unwrap_err();
        assert_eq!(failure.kind, ToolFailureKind::ToolError);
        assert_eq!(failure.message, "denied: Bearer [redacted] rejected");
        assert_eq!(failure.details, Some(serde_json::json!({"code": "E1"})));
    }

    #[test]
    fn tool_outcome_truncates_long_messages() {
        let envelope = serde_json::json!({
            "isError": true,
            "content": [{"type": "text", "text": "x".repeat(5000)}],
        });
        let failure = tool_outcome(envelope).unwrap_err();
        assert_eq!(failure.message.chars().count(), FAILURE_MESSAGE_CHARS + 3);
    }

    #[test]
    fn rpc_failure_kind_separates_timeout_from_transport() {
        assert_eq!(
            rpc_failure_kind(
                -32603,
                "Upstream request timed out; outcome may be uncertain; not retried"
            ),
            ToolFailureKind::TimeoutUnknown
        );
        assert_eq!(
            rpc_failure_kind(-32603, "connection reset"),
            ToolFailureKind::Transport
        );
    }

    #[test]
    fn rpc_failure_kind_maps_invalid_params_to_invalid_input() {
        assert_eq!(
            rpc_failure_kind(-32602, "Missing required parameter: path"),
            ToolFailureKind::InvalidInput
        );
        assert_eq!(ToolFailureKind::InvalidInput.as_str(), "invalid_input");
        assert_eq!(
            rpc_failure_kind(-32603, "connection reset"),
            ToolFailureKind::Transport
        );
        assert_eq!(
            rpc_failure_kind(-32603, "Upstream request timed out"),
            ToolFailureKind::TimeoutUnknown
        );
    }

    #[test]
    fn rpc_failure_kind_maps_allowlist_refusals_to_denied() {
        assert_eq!(
            rpc_failure_kind(-32603, crate::http_request::HOST_NOT_ALLOWED_ERROR),
            ToolFailureKind::Denied
        );
        assert_eq!(
            rpc_failure_kind(-32603, crate::http_request::REDIRECT_HOST_NOT_ALLOWED_ERROR),
            ToolFailureKind::Denied
        );
        assert_eq!(
            rpc_failure_kind(-32603, crate::http_request::send_error_message(false)),
            ToolFailureKind::Transport
        );
        assert_eq!(
            rpc_failure_kind(-32603, crate::http_request::send_error_message(true)),
            ToolFailureKind::TimeoutUnknown
        );
    }
}
