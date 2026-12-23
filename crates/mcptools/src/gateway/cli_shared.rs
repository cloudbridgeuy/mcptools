use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::time::Instant;

pub(super) const SLOTS_PER_EXECUTE: usize = 4;

#[derive(Debug, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CliOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[cfg_attr(not(unix), expect(dead_code, reason = "programs only run on Unix"))]
pub struct CliRunContext {
    pub(super) deadline: Instant,
    pub(super) output_bytes: usize,
    pub(super) slots: Arc<Semaphore>,
}

impl CliRunContext {
    pub fn new(deadline: Instant, output_bytes: usize) -> Self {
        Self {
            deadline,
            output_bytes,
            slots: Arc::new(Semaphore::new(SLOTS_PER_EXECUTE)),
        }
    }
}
