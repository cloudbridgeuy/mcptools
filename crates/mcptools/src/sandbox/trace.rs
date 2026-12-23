use crate::gateway::CliRunContext;
use crate::mcp::tools::{aliases, dispatch_in_run, registered_tools, CallToolParams};
use crate::mcp::{JsonRpcError, ServeFlags, ToolKind};
use crate::prelude::{eprintln, *};
use mcptools_core::config::{Mcp, TraceSettings};
use mcptools_core::otlp::{export_request, traces_url};
use mcptools_core::trace::{
    authorize, child_id, denial_message, operator_denial_message, redact_arguments, settle_outcome,
    shape_trace, trace_file_name, Access, Attempt, Decision, Grants, Origin, Outcome,
    PermissionKind, Trace, POLICY_UNAVAILABLE_MESSAGE,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const BUILTIN_UPSTREAM: &str = "builtin";

pub struct Dispatched {
    pub trace_id: String,
    pub child_id: String,
    pub outcome: Outcome,
    pub result: Result<Value, JsonRpcError>,
}

#[cfg(test)]
impl Dispatched {
    pub fn stub(result: Result<Value, JsonRpcError>) -> Self {
        let outcome =
            settle_outcome(result.as_ref().map_err(|e| (e.code, e.message.as_str()))).outcome;
        Self {
            trace_id: "stub-trace".to_string(),
            child_id: "stub-trace-0".to_string(),
            outcome,
            result,
        }
    }
}

struct Target {
    tool: String,
    requested_name: Option<String>,
    upstream: String,
    required: PermissionKind,
    access: Option<Access>,
}

impl Target {
    fn resolve(name: &str, grants: Grants, policy: Option<&Mcp>) -> Result<Self, JsonRpcError> {
        let tools = registered_tools();
        let canonical = aliases::resolve_name(name, &tools)?;
        let base = tools
            .iter()
            .find(|tool| tool.name == canonical)
            .map_or(PermissionKind::Read, |tool| permission(tool.kind));
        let upstream = crate::gateway::tools()
            .iter()
            .find(|tool| tool.name == canonical)
            .and_then(|tool| crate::gateway::upstream_name(tool.source))
            .unwrap_or_else(|| BUILTIN_UPSTREAM.to_string());
        let access = policy.map(|policy| authorize(&canonical, base, grants, policy));
        Ok(Self {
            requested_name: (canonical != name).then(|| name.to_string()),
            tool: canonical,
            upstream,
            required: required_or(access, base),
            access,
        })
    }

    fn fetch(method: &str, grants: Grants, policy: Option<&Mcp>) -> Self {
        let base = mcptools_core::http_request::fetch_permission(method);
        let access = policy.map(
            |policy| match authorize("http_request", base, grants, policy) {
                Access::Allowed { required } | Access::NeedsGrant { required } => {
                    authorize("fetch", required, grants, policy)
                }
                Access::DeniedByOperator => Access::DeniedByOperator,
            },
        );
        Self {
            tool: "fetch".to_string(),
            requested_name: None,
            upstream: BUILTIN_UPSTREAM.to_string(),
            required: required_or(access, base),
            access,
        }
    }

    fn refusal(&self, surface: &str) -> Option<String> {
        match self.access {
            Some(Access::Allowed { .. }) => None,
            Some(Access::NeedsGrant { required }) => {
                Some(denial_message(&self.tool, required, surface))
            }
            Some(Access::DeniedByOperator) => Some(operator_denial_message(&self.tool, surface)),
            None => Some(POLICY_UNAVAILABLE_MESSAGE.to_string()),
        }
    }
}

fn required_or(access: Option<Access>, base: PermissionKind) -> PermissionKind {
    match access {
        Some(Access::Allowed { required } | Access::NeedsGrant { required }) => required,
        Some(Access::DeniedByOperator) | None => base,
    }
}

pub fn operator_policy() -> Option<Mcp> {
    crate::config::optional()
        .ok()
        .map(|config| config.unwrap_or_default().mcp)
}

pub fn permission(kind: ToolKind) -> PermissionKind {
    match kind {
        ToolKind::Read => PermissionKind::Read,
        ToolKind::Write => PermissionKind::Write,
        ToolKind::Spend => PermissionKind::Spend,
    }
}

struct Finished {
    decision: Decision,
    outcome: Outcome,
    result_bytes: usize,
    error: Option<String>,
}

impl Finished {
    fn refused(message: String) -> (Self, Result<Value, JsonRpcError>) {
        let finished = Self {
            decision: Decision::Denied,
            outcome: Outcome::Denied,
            result_bytes: 0,
            error: Some(message.clone()),
        };
        let error = JsonRpcError {
            code: -32602,
            message,
            data: None,
        };
        (finished, Err(error))
    }

    fn ran(result: Result<Value, JsonRpcError>) -> (Self, Result<Value, JsonRpcError>) {
        let settled = settle_outcome(result.as_ref().map_err(|e| (e.code, e.message.as_str())));
        let finished = Self {
            decision: Decision::Allowed,
            outcome: settled.outcome,
            result_bytes: settled.result_bytes,
            error: settled.error,
        };
        (finished, result)
    }
}

#[derive(Clone)]
pub struct Recorder {
    restrictions: Arc<Option<Mcp>>,
    trace: Arc<Mutex<Trace>>,
    next_sequence: Arc<AtomicUsize>,
    run: Option<Arc<CliRunContext>>,
}

impl Recorder {
    pub fn new(origin: Origin, grants: Grants) -> Self {
        Self::with_restrictions(origin, grants, operator_policy())
    }

    pub fn with_restrictions(
        origin: Origin,
        grants: Grants,
        restrictions: impl Into<Option<Mcp>>,
    ) -> Self {
        let started_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        Self {
            restrictions: Arc::new(restrictions.into()),
            trace: Arc::new(Mutex::new(Trace {
                trace_id: format!("{:032x}", rand::random::<u128>()),
                origin,
                started_unix_ms,
                grants,
                attempts: Vec::new(),
                export_error: None,
            })),
            next_sequence: Arc::new(AtomicUsize::new(0)),
            run: None,
        }
    }

    pub fn in_run(self, run: CliRunContext) -> Self {
        Self {
            run: Some(Arc::new(run)),
            ..self
        }
    }

    fn resolve(&self, name: &str) -> Result<Target, JsonRpcError> {
        let policy = self.restrictions.as_ref().as_ref();
        let target = Target::resolve(name, self.locked().grants, policy)?;
        if self.run.is_some() && matches!(target.tool.as_str(), "call_tool" | "execute") {
            return Err(JsonRpcError {
                code: -32602,
                message: format!(
                    "{} cannot be called inside execute; call the tool by its own name",
                    target.tool
                ),
                data: None,
            });
        }
        Ok(target)
    }

    pub fn trace_id(&self) -> String {
        self.locked().trace_id.clone()
    }

    pub fn attempt_count(&self) -> usize {
        self.locked().attempts.len()
    }

    pub fn snapshot(&self) -> Trace {
        let mut trace = self.locked().clone();
        trace.attempts.sort_by_key(|attempt| attempt.sequence);
        trace
    }

    pub async fn persist(&self) -> Option<String> {
        let trace = self.snapshot();
        if trace.attempts.is_empty() {
            return None;
        }
        let trace_id = trace.trace_id.clone();
        match trace_dir() {
            Ok(dir) => store(&dir, &crate::trace::settings(), trace).await,
            Err(err) => {
                eprintln!("Cannot save trace {trace_id}: {err}");
                None
            }
        }
    }

    pub async fn dispatch(
        &self,
        surface: &str,
        name: &str,
        arguments: Option<Value>,
        global: &crate::Global,
        flags: ServeFlags,
    ) -> Dispatched {
        let started = Instant::now();
        let target = match self.resolve(name) {
            Ok(target) => target,
            Err(error) => {
                return Dispatched {
                    trace_id: self.trace_id(),
                    child_id: String::new(),
                    outcome: Outcome::InvalidInput,
                    result: Err(error),
                }
            }
        };
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst);
        let (finished, result) = match target.refusal(surface) {
            Some(message) => Finished::refused(message),
            None => {
                let call = CallToolParams {
                    name: target.tool.clone(),
                    arguments: arguments.clone(),
                };
                Finished::ran(dispatch_in_run(call, global, flags, self.run.as_deref()).await)
            }
        };
        let outcome = finished.outcome;
        let child = self.record(sequence, target, &arguments, started, finished);
        Dispatched {
            trace_id: self.trace_id(),
            child_id: child,
            outcome,
            result,
        }
    }

    pub async fn dispatch_fetch(
        &self,
        surface: &str,
        arguments: Option<Value>,
        abort: impl std::future::Future<Output = ()>,
    ) -> Dispatched {
        let started = Instant::now();
        let method = arguments
            .as_ref()
            .and_then(|value| value.get("method"))
            .and_then(Value::as_str)
            .unwrap_or("GET");
        let grants = self.locked().grants;
        let target = Target::fetch(method, grants, self.restrictions.as_ref().as_ref());
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst);
        let (finished, result) = match target.refusal(surface) {
            Some(message) => Finished::refused(message),
            None => Finished::ran(tokio::select! {
                result = crate::mcp::tools::http_request::fetch(arguments.clone()) => result,
                () = abort => Err(JsonRpcError {
                    code: -32603,
                    message: "fetch aborted".to_string(),
                    data: None,
                }),
            }),
        };
        let outcome = finished.outcome;
        let child = self.record(sequence, target, &arguments, started, finished);
        Dispatched {
            trace_id: self.trace_id(),
            child_id: child,
            outcome,
            result,
        }
    }

    fn record(
        &self,
        sequence: usize,
        target: Target,
        arguments: &Option<Value>,
        started: Instant,
        finished: Finished,
    ) -> String {
        let mut trace = self.locked();
        let child = child_id(&trace.trace_id, sequence);
        let attempt = Attempt {
            child_id: child.clone(),
            sequence,
            tool: target.tool,
            requested_name: target.requested_name,
            upstream: target.upstream,
            arguments: arguments.as_ref().map_or(Value::Null, redact_arguments),
            argument_bytes: arguments
                .as_ref()
                .map_or(0, |value| value.to_string().len()),
            required: target.required,
            grants: trace.grants,
            decision: finished.decision,
            duration_micros: started.elapsed().as_micros().max(1) as u64,
            result_bytes: finished.result_bytes,
            outcome: finished.outcome,
            error: finished.error,
        };
        trace.attempts.push(attempt);
        child
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, Trace> {
        self.trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(not(test))]
pub fn trace_dir() -> Result<PathBuf> {
    Ok(crate::plan_store::data_dir()?.join("execute-traces"))
}

#[cfg(test)]
pub fn trace_dir() -> Result<PathBuf> {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    Ok(DIR
        .get_or_init(|| tempfile::tempdir().expect("test trace dir"))
        .path()
        .to_path_buf())
}

pub async fn store(dir: &Path, settings: &TraceSettings, trace: Trace) -> Option<String> {
    let mut trace = shape_trace(&trace, settings.payloads);
    if let Some(endpoint) = &settings.otlp_endpoint {
        if let Err(message) = export_trace(endpoint, &trace).await {
            eprintln!("Cannot export trace {}: {message}", trace.trace_id);
            trace.export_error = Some(message);
        }
    }
    match save_trace(dir, &trace) {
        Ok(_) => {
            crate::trace::prune(dir, settings, now_ms());
            Some(trace.trace_id)
        }
        Err(err) => {
            eprintln!("Cannot save trace {}: {err}", trace.trace_id);
            None
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

pub async fn export_trace(endpoint: &str, trace: &Trace) -> std::result::Result<(), String> {
    let response = reqwest::Client::new()
        .post(traces_url(endpoint))
        .timeout(std::time::Duration::from_secs(5))
        .json(&export_request(trace))
        .send()
        .await
        .map_err(|err| err.without_url().to_string())?;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("OTLP endpoint returned HTTP {status}"))
    }
}

pub fn save_trace(dir: &Path, trace: &Trace) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let target = dir.join(trace_file_name(&trace.trace_id));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut file, trace)?;
    std::io::Write::flush(&mut file)?;
    file.persist(&target).map_err(|err| err.error)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcptools_core::trace::{Decision, Grants, Origin, Outcome, PermissionKind};

    #[test]
    fn saved_trace_round_trips_under_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let recorder = Recorder::new(Origin::CallTool, Grants::default());
        let path = save_trace(dir.path(), &recorder.snapshot()).unwrap();
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            format!("{}.json", recorder.trace_id())
        );
        let loaded: mcptools_core::trace::Trace =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(loaded, recorder.snapshot());
    }

    fn sample(id: u128, started: u64) -> Trace {
        let mut trace = Recorder::new(Origin::CallTool, Grants::default()).snapshot();
        trace.trace_id = format!("{id:032x}");
        trace.started_unix_ms = started;
        trace.attempts.push(Attempt {
            child_id: format!("{}-0", trace.trace_id),
            sequence: 0,
            tool: "jira_get".to_string(),
            requested_name: None,
            upstream: "builtin".to_string(),
            arguments: serde_json::json!({"key": "SECRET-1"}),
            argument_bytes: 20,
            required: PermissionKind::Read,
            grants: Grants::default(),
            decision: Decision::Allowed,
            duration_micros: 40,
            result_bytes: 12,
            outcome: Outcome::ToolError,
            error: Some("leaky payload text".to_string()),
        });
        trace
    }

    fn settings(payloads: bool, max_files: usize, endpoint: Option<String>) -> TraceSettings {
        TraceSettings {
            retention_days: 7,
            max_files,
            payloads,
            otlp_endpoint: endpoint,
        }
    }

    fn stored(dir: &Path, id: u128) -> serde_json::Value {
        let path = dir.join(format!("{id:032x}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn zero_attempt_runs_write_no_trace() {
        let recorder = Recorder::new(Origin::Execute, Grants::default());
        assert_eq!(recorder.persist().await, None);
        let path = trace_dir()
            .unwrap()
            .join(format!("{}.json", recorder.trace_id()));
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn stored_trace_is_metadata_only_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), &settings(false, 10, None), sample(1, 5)).await;
        assert_eq!(id.as_deref(), Some(format!("{:032x}", 1).as_str()));
        let text = std::fs::read_to_string(dir.path().join(format!("{:032x}.json", 1))).unwrap();
        assert!(!text.contains("SECRET-1") && !text.contains("leaky"));
        let attempt = &stored(dir.path(), 1)["attempts"][0];
        assert_eq!(attempt["outcome"], "tool_error");
        assert_eq!(attempt["tool"], "jira_get");
        assert_eq!(attempt["argument_bytes"], 20);
        assert_eq!(attempt["result_bytes"], 12);
        assert!(attempt.get("arguments").is_none() && attempt.get("error").is_none());
    }

    #[tokio::test]
    async fn payloads_opt_in_keeps_redacted_arguments_and_error_text() {
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), &settings(true, 10, None), sample(2, 5)).await;
        let attempt = &stored(dir.path(), 2)["attempts"][0];
        assert_eq!(attempt["arguments"]["key"], "SECRET-1");
        assert_eq!(attempt["error"], "leaky payload text");
    }

    #[tokio::test]
    async fn store_prunes_to_the_file_cap_after_saving() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=3u128 {
            store(dir.path(), &settings(false, 2, None), sample(n, n as u64)).await;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(!names.contains(&format!("{:032x}.json", 1)));
    }

    #[tokio::test]
    async fn otlp_export_posts_parent_and_child_spans_then_records_no_error() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/v1/traces"))
            .respond_with(wiremock::ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        store(
            dir.path(),
            &settings(false, 10, Some(server.uri())),
            sample(3, 5),
        )
        .await;
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        let spans = body["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0]["traceId"], format!("{:032x}", 3));
        assert_eq!(spans[1]["parentSpanId"], spans[0]["spanId"]);
        assert!(!body.to_string().contains("SECRET-1"));
        assert!(stored(dir.path(), 3).get("export_error").is_none());
    }

    #[tokio::test]
    async fn failed_export_is_recorded_without_failing_the_run() {
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), &settings(false, 10, Some(closed)), sample(4, 5)).await;
        assert!(id.is_some());
        let recorded = stored(dir.path(), 4)["export_error"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!recorded.is_empty());

        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(500))
            .mount(&server)
            .await;
        store(
            dir.path(),
            &settings(false, 10, Some(server.uri())),
            sample(5, 5),
        )
        .await;
        let status = stored(dir.path(), 5)["export_error"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(status.contains("500"), "{status}");
    }
}
