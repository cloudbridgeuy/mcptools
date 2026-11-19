use crate::trace::{Attempt, Outcome, Trace};
use serde_json::{json, Value};

pub fn traces_url(endpoint: &str) -> String {
    let base = endpoint.trim_end_matches('/');
    if base.ends_with("/v1/traces") {
        base.to_string()
    } else {
        format!("{base}/v1/traces")
    }
}

pub fn parent_span_id(trace_id: &str) -> String {
    format!("{}00000000", &trace_id[..8.min(trace_id.len())])
}

pub fn child_span_id(trace_id: &str, sequence: usize) -> String {
    format!("{}{:08x}", &trace_id[..8.min(trace_id.len())], sequence + 1)
}

fn text(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

fn number(key: &str, value: u64) -> Value {
    json!({"key": key, "value": {"intValue": value.to_string()}})
}

fn nanos(ms: u64, micros: u64) -> u64 {
    ms.saturating_mul(1_000_000)
        .saturating_add(micros.saturating_mul(1_000))
}

fn child_span(trace: &Trace, attempt: &Attempt) -> Value {
    let mut attributes = vec![
        text("mcptools.tool", &attempt.tool),
        text("mcptools.upstream", &attempt.upstream),
        text(
            "mcptools.permission",
            &serde_json::to_value(attempt.required)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
        ),
        text("mcptools.decision", &label(&attempt.decision)),
        text("mcptools.outcome", &label(&attempt.outcome)),
        number("mcptools.argument_bytes", attempt.argument_bytes as u64),
        number("mcptools.result_bytes", attempt.result_bytes as u64),
        number("mcptools.duration_micros", attempt.duration_micros),
    ];
    if !attempt.arguments.is_null() {
        attributes.push(text("mcptools.arguments", &attempt.arguments.to_string()));
    }
    if let Some(error) = &attempt.error {
        attributes.push(text("mcptools.error", error));
    }
    let code = if attempt.outcome == Outcome::Ok { 1 } else { 2 };
    json!({
        "traceId": trace.trace_id,
        "spanId": child_span_id(&trace.trace_id, attempt.sequence),
        "parentSpanId": parent_span_id(&trace.trace_id),
        "name": attempt.tool,
        "kind": 1,
        "startTimeUnixNano": nanos(trace.started_unix_ms, 0).to_string(),
        "endTimeUnixNano": nanos(trace.started_unix_ms, attempt.duration_micros).to_string(),
        "attributes": attributes,
        "status": {"code": code},
    })
}

fn label<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn export_request(trace: &Trace) -> Value {
    let longest = trace
        .attempts
        .iter()
        .map(|a| a.duration_micros)
        .max()
        .unwrap_or(0);
    let failed = trace.attempts.iter().any(|a| a.outcome != Outcome::Ok);
    let parent = json!({
        "traceId": trace.trace_id,
        "spanId": parent_span_id(&trace.trace_id),
        "name": format!("mcptools.{}", label(&trace.origin)),
        "kind": 1,
        "startTimeUnixNano": nanos(trace.started_unix_ms, 0).to_string(),
        "endTimeUnixNano": nanos(trace.started_unix_ms, longest).to_string(),
        "attributes": [
            text("mcptools.origin", &label(&trace.origin)),
            number("mcptools.attempts", trace.attempts.len() as u64),
        ],
        "status": {"code": if failed { 2 } else { 1 }},
    });
    let mut spans = vec![parent];
    spans.extend(trace.attempts.iter().map(|a| child_span(trace, a)));
    json!({
        "resourceSpans": [{
            "resource": {"attributes": [text("service.name", "mcptools")]},
            "scopeSpans": [{"scope": {"name": "mcptools"}, "spans": spans}],
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace::{Attempt, Decision, Grants, Origin, Outcome, PermissionKind, Trace};
    use serde_json::json;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn attempt(sequence: usize, outcome: Outcome) -> Attempt {
        Attempt {
            child_id: format!("{ID}-{sequence}"),
            sequence,
            tool: "jira_get".to_string(),
            requested_name: None,
            upstream: "builtin".to_string(),
            arguments: json!({"key": "X-1"}),
            argument_bytes: 14,
            required: PermissionKind::Read,
            grants: Grants::default(),
            decision: Decision::Allowed,
            duration_micros: 2500,
            result_bytes: 7,
            outcome,
            error: Some("boom".to_string()),
        }
    }

    fn trace() -> Trace {
        Trace {
            trace_id: ID.to_string(),
            origin: Origin::Execute,
            started_unix_ms: 1_700_000_000_000,
            grants: Grants::default(),
            attempts: vec![attempt(0, Outcome::Ok), attempt(1, Outcome::ToolError)],
            export_error: None,
        }
    }

    fn spans(request: &Value) -> Vec<Value> {
        request["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn attribute<'a>(span: &'a Value, key: &str) -> Option<&'a Value> {
        span["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == key)
            .map(|entry| &entry["value"])
    }

    #[test]
    fn traces_url_appends_path_once() {
        assert_eq!(traces_url("http://h:4318"), "http://h:4318/v1/traces");
        assert_eq!(traces_url("http://h:4318/"), "http://h:4318/v1/traces");
        assert_eq!(
            traces_url("http://h:4318/v1/traces"),
            "http://h:4318/v1/traces"
        );
    }

    #[test]
    fn spans_link_children_to_one_parent_per_run() {
        let request = export_request(&trace());
        let spans = spans(&request);
        assert_eq!(spans.len(), 3);
        let parent = &spans[0];
        assert_eq!(parent["spanId"], parent_span_id(ID));
        assert!(parent.get("parentSpanId").is_none_or(|v| v == ""));
        let mut ids = vec![parent["spanId"].as_str().unwrap().to_string()];
        for (index, child) in spans[1..].iter().enumerate() {
            assert_eq!(child["parentSpanId"], parent["spanId"]);
            assert_eq!(child["spanId"], child_span_id(ID, index));
            ids.push(child["spanId"].as_str().unwrap().to_string());
        }
        for span in &spans {
            assert_eq!(span["traceId"], ID);
            assert_eq!(span["spanId"].as_str().unwrap().len(), 16);
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        assert_eq!(
            attribute(&spans[1], "mcptools.tool"),
            Some(&json!({"stringValue": "jira_get"}))
        );
        assert_eq!(spans[1]["status"]["code"], 1);
        assert_eq!(spans[2]["status"]["code"], 2);
    }

    #[test]
    fn payload_attributes_appear_only_when_present_on_the_trace() {
        let full = spans(&export_request(&trace()));
        assert!(attribute(&full[1], "mcptools.arguments").is_some());
        assert_eq!(
            attribute(&full[2], "mcptools.error"),
            Some(&json!({"stringValue": "boom"}))
        );
        let stripped = crate::trace::shape_trace(&trace(), false);
        let text = export_request(&stripped).to_string();
        assert!(!text.contains("X-1") && !text.contains("boom"));
    }
}
