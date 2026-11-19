use crate::sandbox::{redact_bearer, rpc_failure_kind, tool_outcome, ToolFailureKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const REDACTED: &str = "[redacted]";
const SECRET_KEY_PARTS: [&str; 5] = ["token", "apikey", "password", "authorization", "secret"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    Read,
    Write,
    Spend,
}

impl PermissionKind {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Spend => "spend",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    pub writes: bool,
    pub spend: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    ToolError,
    TimeoutUnknown,
    Transport,
    InvalidInput,
    Denied,
}

impl From<ToolFailureKind> for Outcome {
    fn from(kind: ToolFailureKind) -> Self {
        match kind {
            ToolFailureKind::ToolError => Self::ToolError,
            ToolFailureKind::TimeoutUnknown => Self::TimeoutUnknown,
            ToolFailureKind::InvalidInput => Self::InvalidInput,
            ToolFailureKind::Transport => Self::Transport,
            ToolFailureKind::Denied => Self::Denied,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Execute,
    CallTool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub child_id: String,
    pub sequence: usize,
    pub tool: String,
    pub upstream: String,
    pub arguments: Value,
    pub argument_bytes: usize,
    #[serde(rename = "required_permission")]
    pub required: PermissionKind,
    pub grants: Grants,
    pub decision: Decision,
    pub duration_micros: u64,
    pub result_bytes: usize,
    pub outcome: Outcome,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    #[serde(rename = "traceId")]
    pub trace_id: String,
    pub origin: Origin,
    pub started_unix_ms: u64,
    pub grants: Grants,
    pub attempts: Vec<Attempt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub outcome: Outcome,
    pub result_bytes: usize,
    pub error: Option<String>,
}

pub fn decide(kind: PermissionKind, grants: Grants) -> Decision {
    let allowed = match kind {
        PermissionKind::Read => true,
        PermissionKind::Write => grants.writes,
        PermissionKind::Spend => grants.spend,
    };
    if allowed {
        Decision::Allowed
    } else {
        Decision::Denied
    }
}

pub fn denial_message(tool: &str, kind: PermissionKind, surface: &str) -> String {
    let flag = match kind {
        PermissionKind::Spend => "allowSpend",
        _ => "allowWrites",
    };
    format!(
        "{tool} is a {} tool; pass {flag}: true to {surface}",
        kind.label()
    )
}

pub fn child_id(trace_id: &str, sequence: usize) -> String {
    format!("{trace_id}-{sequence}")
}

pub fn trace_file_name(trace_id: &str) -> String {
    format!("{trace_id}.json")
}

fn is_secret_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    SECRET_KEY_PARTS
        .iter()
        .any(|part| normalized.contains(part))
}

pub fn redact_arguments(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_bearer(text)),
        Value::Array(items) => Value::Array(items.iter().map(redact_arguments).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    let item = if is_secret_key(key) {
                        Value::String(REDACTED.to_string())
                    } else {
                        redact_arguments(item)
                    };
                    (key.clone(), item)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn settle_outcome(result: Result<&Value, (i32, &str)>) -> Settled {
    match result {
        Ok(envelope) => match tool_outcome(envelope.clone()) {
            Ok(value) => Settled {
                outcome: Outcome::Ok,
                result_bytes: value.to_string().len(),
                error: None,
            },
            Err(failure) => Settled {
                outcome: failure.kind.into(),
                result_bytes: failure.message.len(),
                error: Some(failure.message),
            },
        },
        Err((code, message)) => Settled {
            outcome: rpc_failure_kind(code, message).into(),
            result_bytes: message.len(),
            error: Some(redact_bearer(message)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redact_masks_secret_keys_at_any_depth_and_bearer_text() {
        let original = json!({
            "jql": "project = X",
            "api_key": "sk-live-1",
            "nested": {"Authorization": "Bearer abc", "list": [{"accessToken": "t"}, {"password": 1}]},
            "note": "send Bearer abc123 now",
            "client-secret": "s"
        });
        let redacted = redact_arguments(&original);
        assert_eq!(redacted["jql"], "project = X");
        assert_eq!(redacted["api_key"], "[redacted]");
        assert_eq!(redacted["nested"]["Authorization"], "[redacted]");
        assert_eq!(redacted["nested"]["list"][0]["accessToken"], "[redacted]");
        assert_eq!(redacted["nested"]["list"][1]["password"], "[redacted]");
        assert_eq!(redacted["client-secret"], "[redacted]");
        assert_eq!(redacted["note"], "send Bearer [redacted] now");
        assert!(!redacted.to_string().contains("abc123"));
    }

    #[test]
    fn decide_follows_grants() {
        let none = Grants::default();
        let writes = Grants {
            writes: true,
            spend: false,
        };
        assert_eq!(decide(PermissionKind::Read, none), Decision::Allowed);
        assert_eq!(decide(PermissionKind::Write, none), Decision::Denied);
        assert_eq!(decide(PermissionKind::Write, writes), Decision::Allowed);
        assert_eq!(decide(PermissionKind::Spend, writes), Decision::Denied);
    }

    #[test]
    fn denial_message_names_the_flag_and_surface() {
        assert_eq!(
            denial_message("jira_create", PermissionKind::Write, "execute"),
            "jira_create is a write tool; pass allowWrites: true to execute"
        );
        assert_eq!(
            denial_message("images_generate", PermissionKind::Spend, "call_tool"),
            "images_generate is a spend tool; pass allowSpend: true to call_tool"
        );
    }

    #[test]
    fn child_ids_extend_the_trace_id() {
        assert_eq!(child_id("abc", 3), "abc-3");
        assert_eq!(trace_file_name("abc"), "abc.json");
    }

    #[test]
    fn settle_classifies_every_outcome() {
        let ok = json!({"content": [], "structuredContent": {"a": 1}});
        let settled = settle_outcome(Ok(&ok));
        assert_eq!(settled.outcome, Outcome::Ok);
        assert_eq!(settled.result_bytes, json!({"a": 1}).to_string().len());
        assert_eq!(settled.error, None);

        let failed = json!({"isError": true, "content": [{"type": "text", "text": "quota"}]});
        let settled = settle_outcome(Ok(&failed));
        assert_eq!(settled.outcome, Outcome::ToolError);
        assert_eq!(settled.result_bytes, 5);
        assert_eq!(settled.error.as_deref(), Some("quota"));

        assert_eq!(
            settle_outcome(Err((-32602, "bad"))).outcome,
            Outcome::InvalidInput
        );
        assert_eq!(
            settle_outcome(Err((-32603, "request timed out"))).outcome,
            Outcome::TimeoutUnknown
        );
        let transport = settle_outcome(Err((-32603, "reset")));
        assert_eq!(transport.outcome, Outcome::Transport);
        assert_eq!(transport.result_bytes, 5);
    }

    #[test]
    fn attempt_serializes_with_snake_case_enums() {
        let value = serde_json::to_value(Outcome::TimeoutUnknown).unwrap();
        assert_eq!(value, "timeout_unknown");
        assert_eq!(
            serde_json::to_value(PermissionKind::Spend).unwrap(),
            "spend"
        );
        assert_eq!(serde_json::to_value(Decision::Denied).unwrap(), "denied");
    }
}
