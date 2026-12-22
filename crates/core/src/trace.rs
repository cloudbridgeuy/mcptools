use crate::config::Mcp;
use crate::sandbox::{redact_bearer, rpc_failure_kind, tool_outcome, ToolFailureKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const REDACTED: &str = "[redacted]";
const SECRET_KEY_PARTS: [&str; 5] = ["token", "apikey", "password", "authorization", "secret"];

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grants {
    pub writes: bool,
    pub spend: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Execute,
    CallTool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Attempt {
    pub child_id: String,
    pub sequence: usize,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_name: Option<String>,
    pub upstream: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    #[schemars(schema_with = "any_json_schema")]
    pub arguments: Value,
    pub argument_bytes: usize,
    #[serde(rename = "required_permission")]
    pub required: PermissionKind,
    pub grants: Grants,
    pub decision: Decision,
    pub duration_micros: u64,
    pub result_bytes: usize,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Trace {
    #[serde(rename = "traceId")]
    pub trace_id: String,
    pub origin: Origin,
    pub started_unix_ms: u64,
    pub grants: Grants,
    pub attempts: Vec<Attempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_error: Option<String>,
}

pub fn any_json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": ["object", "array", "string", "number", "boolean", "null"]})
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceId(String);

impl TraceId {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let valid = raw.len() == 32 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if valid {
            Ok(Self(raw.to_string()))
        } else {
            Err("traceId must be 32 lowercase hex characters".to_string())
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn shape_trace(trace: &Trace, payloads: bool) -> Trace {
    let mut shaped = trace.clone();
    if !payloads {
        for attempt in &mut shaped.attempts {
            attempt.arguments = Value::Null;
            attempt.error = None;
        }
    }
    shaped
}

pub fn files_to_prune(
    files: &[(String, u64)],
    now_ms: u64,
    max_age_ms: u64,
    max_files: usize,
) -> Vec<String> {
    let mut sorted: Vec<&(String, u64)> = files.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut kept = 0;
    let mut doomed = Vec::new();
    for (name, modified) in sorted {
        if now_ms.saturating_sub(*modified) > max_age_ms || kept >= max_files {
            doomed.push(name.clone());
        } else {
            kept += 1;
        }
    }
    doomed
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraceSummary {
    #[serde(rename = "traceId")]
    pub trace_id: String,
    pub origin: Origin,
    pub started_unix_ms: u64,
    pub attempts: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TraceListOutput {
    pub traces: Vec<TraceSummary>,
}

pub fn newest_first(traces: &[Trace], limit: usize) -> TraceListOutput {
    let mut sorted: Vec<&Trace> = traces.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.started_unix_ms));
    TraceListOutput {
        traces: sorted
            .into_iter()
            .take(limit)
            .map(|trace| TraceSummary {
                trace_id: trace.trace_id.clone(),
                origin: trace.origin,
                started_unix_ms: trace.started_unix_ms,
                attempts: trace.attempts.len(),
                export_error: trace.export_error.clone(),
            })
            .collect(),
    }
}

fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Execute => "execute",
        Origin::CallTool => "call_tool",
    }
}

pub fn render_trace(trace: &Trace) -> String {
    let mut lines = vec![format!(
        "{} {} started={} attempts={}",
        trace.trace_id,
        origin_label(trace.origin),
        trace.started_unix_ms,
        trace.attempts.len()
    )];
    for attempt in &trace.attempts {
        lines.push(format!(
            "  #{} {}{} upstream={} required={} decision={:?} outcome={:?} duration_us={} arg_bytes={} result_bytes={}",
            attempt.sequence,
            attempt.tool,
            attempt
                .requested_name
                .as_ref()
                .map_or(String::new(), |name| format!(" (requested {name})")),
            attempt.upstream,
            attempt.required.label(),
            attempt.decision,
            attempt.outcome,
            attempt.duration_micros,
            attempt.argument_bytes,
            attempt.result_bytes
        ));
    }
    if let Some(error) = &trace.export_error {
        lines.push(format!("export_error: {error}"));
    }
    lines.join("\n")
}

pub fn render_list(list: &TraceListOutput) -> String {
    list.traces
        .iter()
        .map(|t| {
            format!(
                "{} {} started={} attempts={}",
                t.trace_id,
                origin_label(t.origin),
                t.started_unix_ms,
                t.attempts
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub outcome: Outcome,
    pub result_bytes: usize,
    pub error: Option<String>,
}

fn decide(kind: PermissionKind, grants: Grants) -> Decision {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Allowed { required: PermissionKind },
    NeedsGrant { required: PermissionKind },
    DeniedByOperator,
}

pub const POLICY_UNAVAILABLE_MESSAGE: &str = "Operator policy could not be loaded from the config file, so the call is refused; run `mcptools config check`";

pub fn authorize(tool: &str, base: PermissionKind, grants: Grants, policy: &Mcp) -> Access {
    match policy.effective_permission(tool, base) {
        None => Access::DeniedByOperator,
        Some(required) => match decide(required, grants) {
            Decision::Allowed => Access::Allowed { required },
            Decision::Denied => Access::NeedsGrant { required },
        },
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

pub fn operator_denial_message(tool: &str, surface: &str) -> String {
    format!("{tool} is denied by operator configuration; it cannot be used from {surface}")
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

    #[test]
    fn operator_restrictions_only_tighten() {
        let mcp = crate::config::parse(
            "[mcp]\ndeny_tools = ['jira_delete']\n[mcp.tool_classes]\njira_search = 'write'\nimages_generate = 'write'\nhn_list = 'spend'\n",
        )
        .unwrap()
        .mcp;
        let restricted = |tool, base| mcp.effective_permission(tool, base);
        assert_eq!(restricted("jira_delete", PermissionKind::Write), None);
        assert_eq!(restricted("jira_delete", PermissionKind::Read), None);
        assert_eq!(
            restricted("jira_search", PermissionKind::Read),
            Some(PermissionKind::Write)
        );
        assert_eq!(
            restricted("images_generate", PermissionKind::Spend),
            Some(PermissionKind::Spend)
        );
        assert_eq!(
            restricted("hn_list", PermissionKind::Read),
            Some(PermissionKind::Spend)
        );
        assert_eq!(
            restricted("other", PermissionKind::Write),
            Some(PermissionKind::Write)
        );
        assert_eq!(
            Mcp::default().effective_permission("x", PermissionKind::Read),
            Some(PermissionKind::Read)
        );
    }

    #[test]
    fn operator_restrictions_fall_back_to_file_and_reject_bad_classes() {
        let file = crate::config::parse("[mcp]\ndeny_tools = ['a']\n")
            .unwrap()
            .mcp;
        let merged = Mcp::default().with_fallback(file);
        assert_eq!(merged.deny_tools, ["a"]);
        assert!(crate::config::parse("[mcp.tool_classes]\nx = 'free'\n").is_err());
    }

    #[test]
    fn operator_denial_message_names_the_config() {
        assert_eq!(
            operator_denial_message("jira_delete", "execute"),
            "jira_delete is denied by operator configuration; it cannot be used from execute"
        );
    }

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

        assert_eq!(
            settle_outcome(Err((-32603, crate::http_request::HOST_NOT_ALLOWED_ERROR))).outcome,
            Outcome::Denied
        );
        assert_eq!(
            settle_outcome(Err((
                -32603,
                crate::http_request::REDIRECT_HOST_NOT_ALLOWED_ERROR
            )))
            .outcome,
            Outcome::Denied
        );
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

    fn attempt(sequence: usize, outcome: Outcome) -> Attempt {
        Attempt {
            child_id: child_id("a", sequence),
            sequence,
            tool: "jira_get".to_string(),
            requested_name: None,
            upstream: "builtin".to_string(),
            arguments: json!({"key": "X-1"}),
            argument_bytes: 14,
            required: PermissionKind::Read,
            grants: Grants::default(),
            decision: Decision::Allowed,
            duration_micros: 5,
            result_bytes: 7,
            outcome,
            error: Some("boom".to_string()),
        }
    }

    fn trace(id: &str, started: u64, attempts: usize) -> Trace {
        Trace {
            trace_id: id.to_string(),
            origin: Origin::Execute,
            started_unix_ms: started,
            grants: Grants::default(),
            attempts: (0..attempts)
                .map(|n| attempt(n, Outcome::ToolError))
                .collect(),
            export_error: None,
        }
    }

    #[test]
    fn trace_id_accepts_only_32_lowercase_hex() {
        let good = "0123456789abcdef0123456789abcdef";
        assert_eq!(TraceId::parse(good).unwrap().as_str(), good);
        for bad in [
            "../x",
            "",
            &good.to_uppercase(),
            &good[..31],
            &format!("{good}0"),
            "0123456789abcdef0123456789abcdeg",
            "../../0123456789abcdef0123456789",
            "0123456789abcdef/123456789abcdef",
        ] {
            assert!(TraceId::parse(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn shape_trace_strips_payloads_unless_opted_in() {
        let original = trace("a", 1, 2);
        let stripped = shape_trace(&original, false);
        for attempt in &stripped.attempts {
            assert_eq!(attempt.arguments, Value::Null);
            assert_eq!(attempt.error, None);
            assert_eq!(attempt.outcome, Outcome::ToolError);
            assert_eq!(attempt.argument_bytes, 14);
            assert_eq!(attempt.result_bytes, 7);
        }
        let text = serde_json::to_string(&stripped).unwrap();
        assert!(!text.contains("X-1") && !text.contains("boom"));
        assert_eq!(shape_trace(&original, true), original);
    }

    #[test]
    fn files_to_prune_drops_expired_then_oldest_over_count() {
        let day = 86_400_000;
        let now = 100 * day;
        let files = [
            ("new".to_string(), now - 1),
            ("mid".to_string(), now - 2 * day),
            ("old".to_string(), now - 8 * day),
            ("older".to_string(), now - 9 * day),
        ];
        assert_eq!(
            files_to_prune(&files, now, 7 * day, 10),
            vec!["old".to_string(), "older".to_string()]
        );
        assert_eq!(
            files_to_prune(&files, now, 7 * day, 1),
            vec!["mid".to_string(), "old".to_string(), "older".to_string()]
        );
        assert!(files_to_prune(&files[..2], now, 7 * day, 2).is_empty());
        assert!(files_to_prune(&[], now, 7 * day, 2).is_empty());
    }

    #[test]
    fn newest_first_sorts_limits_and_summarizes() {
        let mut failed = trace("b", 20, 3);
        failed.export_error = Some("down".to_string());
        let list = newest_first(&[trace("a", 10, 1), failed, trace("c", 5, 0)], 2);
        let ids: Vec<&str> = list.traces.iter().map(|t| t.trace_id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(list.traces[0].attempts, 3);
        assert_eq!(list.traces[0].export_error.as_deref(), Some("down"));
    }
}
