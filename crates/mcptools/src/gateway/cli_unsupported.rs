use super::cli_shared::CliRunContext;
use crate::mcp::JsonRpcError;
use mcptools_core::cli::CliCatalog;
use mcptools_core::gateway::GatewayTool;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Default)]
pub struct Programs {
    pub catalog: CliCatalog,
}

impl Programs {
    pub fn load(dir: &Path, _taken: &BTreeSet<String>) -> Self {
        if dir.is_dir() {
            std::eprintln!("CLI programs need Unix; ignored {}", dir.display());
        }
        Self::default()
    }

    pub fn label(&self, _index: usize) -> Option<String> {
        None
    }

    pub async fn call(
        &self,
        tool: &GatewayTool,
        _arguments: &Value,
        _run: Option<&CliRunContext>,
    ) -> Result<Value, JsonRpcError> {
        Err(JsonRpcError {
            code: -32602,
            message: format!("Unknown tool: {}", tool.name),
            data: None,
        })
    }

    pub async fn check_versions(&self) {}
}
