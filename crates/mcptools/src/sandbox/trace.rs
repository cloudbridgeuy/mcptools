use crate::mcp::tools::{aliases, dispatch_tool_call, registered_tools, CallToolParams};
use crate::mcp::{JsonRpcError, ServeFlags, ToolKind};
use crate::prelude::{eprintln, *};
use mcptools_core::trace::{
    child_id, decide, denial_message, redact_arguments, settle_outcome, trace_file_name, Attempt,
    Decision, Grants, Origin, Outcome, PermissionKind, Trace,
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
    upstream: String,
    required: PermissionKind,
}

impl Target {
    fn resolve(name: &str) -> Self {
        let tools = registered_tools();
        let canonical = aliases::resolve(name, &tools).unwrap_or(name).to_string();
        let required = tools
            .iter()
            .find(|tool| tool.name == canonical)
            .map_or(PermissionKind::Read, |tool| permission(tool.kind));
        let upstream = crate::gateway::tools()
            .iter()
            .find(|tool| tool.name == canonical)
            .and_then(|tool| crate::gateway::upstream_name(tool.upstream))
            .unwrap_or_else(|| BUILTIN_UPSTREAM.to_string());
        Self {
            tool: canonical,
            upstream,
            required,
        }
    }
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

#[derive(Clone)]
pub struct Recorder {
    trace: Arc<Mutex<Trace>>,
    next_sequence: Arc<AtomicUsize>,
}

impl Recorder {
    pub fn new(origin: Origin, grants: Grants) -> Self {
        let started_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        Self {
            trace: Arc::new(Mutex::new(Trace {
                trace_id: format!("{:032x}", rand::random::<u128>()),
                origin,
                started_unix_ms,
                grants,
                attempts: Vec::new(),
            })),
            next_sequence: Arc::new(AtomicUsize::new(0)),
        }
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

    pub fn persist(&self) -> Option<String> {
        let trace = self.snapshot();
        match trace_dir().and_then(|dir| save_trace(&dir, &trace)) {
            Ok(_) => Some(trace.trace_id),
            Err(err) => {
                eprintln!("Cannot save trace {}: {err}", trace.trace_id);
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
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst);
        let target = Target::resolve(name);
        let grants = self.locked().grants;
        let decision = decide(target.required, grants);
        let (finished, result) = match decision {
            Decision::Denied => {
                let message = denial_message(&target.tool, target.required, surface);
                let finished = Finished {
                    decision,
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
            Decision::Allowed => {
                let call = CallToolParams {
                    name: name.to_string(),
                    arguments: arguments.clone(),
                };
                let result = dispatch_tool_call(call, global, flags).await;
                let settled =
                    settle_outcome(result.as_ref().map_err(|e| (e.code, e.message.as_str())));
                let finished = Finished {
                    decision,
                    outcome: settled.outcome,
                    result_bytes: settled.result_bytes,
                    error: settled.error,
                };
                (finished, result)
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

    pub fn record_denied_reference(&self, surface: &str, name: &str) {
        let started = Instant::now();
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst);
        let target = Target::resolve(name);
        let message = denial_message(&target.tool, target.required, surface);
        let finished = Finished {
            decision: Decision::Denied,
            outcome: Outcome::Denied,
            result_bytes: 0,
            error: Some(message),
        };
        self.record(sequence, target, &None, started, finished);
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
    use mcptools_core::trace::{Grants, Origin};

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
}
