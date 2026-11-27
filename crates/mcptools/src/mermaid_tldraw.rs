use crate::prelude::*;
use mcptools_core::mermaid_tldraw::{batches, plan, Geometry, MermaidToTldrawOutput, Request};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const MERMAID_JS: &str = include_str!("../assets/mermaid-11.12.0/mermaid.min.js");
const GEOMETRY_JS: &str = include_str!("../assets/mermaid_geometry.js");
const RENDER_TIMEOUT_SECONDS: u64 = 30;
const APPLY_TOOL: &str = "tldraw_apply_ops";

fn chrome(error: impl std::fmt::Display) -> color_eyre::Report {
    eyre!("Chrome render failed: {error}")
}

pub fn op_limit() -> usize {
    let file = crate::config::optional()
        .ok()
        .flatten()
        .map(|config| config.mcp)
        .unwrap_or_default();
    mcptools_core::config::mermaid_op_limit(|name| std::env::var(name).ok(), &file)
}

pub fn extract(source: &str) -> Result<Geometry> {
    let deadline = Instant::now() + Duration::from_secs(RENDER_TIMEOUT_SECONDS);
    let browser = crate::md::browser::launch(deadline, RENDER_TIMEOUT_SECONDS)?;
    let tab = browser.new_tab().map_err(chrome)?;
    tab.set_default_timeout(Duration::from_secs(RENDER_TIMEOUT_SECONDS));
    tab.navigate_to("about:blank").map_err(chrome)?;
    tab.wait_until_navigated().map_err(chrome)?;
    tab.evaluate("document.body.innerHTML = '<div id=\"host\"></div>'", false)
        .map_err(chrome)?;
    tab.evaluate(MERMAID_JS, false).map_err(chrome)?;
    tab.evaluate(GEOMETRY_JS, false).map_err(chrome)?;
    let call = format!(
        "mermaidGeometry({}).then(JSON.stringify)",
        serde_json::to_string(source)?
    );
    let result = tab.evaluate(&call, true).map_err(chrome)?;
    let raw = result
        .value
        .as_ref()
        .and_then(Value::as_str)
        .ok_or_else(|| eyre!("Mermaid geometry returned no value"))?;
    let _ = tab.close(true);
    serde_json::from_str(raw).map_err(|error| eyre!("Invalid Mermaid geometry: {error}"))
}

fn batch_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn apply_failed(result: &Value) -> Option<String> {
    result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        .then(|| {
            result["content"]
                .as_array()
                .and_then(|content| content.first())
                .and_then(|item| item["text"].as_str())
                .unwrap_or("tldraw_apply_ops failed")
                .to_string()
        })
}

pub async fn run(request: Request, limit: usize) -> Result<MermaidToTldrawOutput> {
    let source = request.source.clone();
    let geometry = tokio::task::spawn_blocking(move || extract(&source)).await??;
    let planned = plan(&geometry, &request.options);
    let run_id = format!("{}-{}", request.options.prefix, batch_id());
    let mut batch_ids = Vec::new();
    for (index, chunk) in batches(&planned.ops, limit).into_iter().enumerate() {
        let id = batch_id();
        let arguments = json!({
            "boardId": request.board_id,
            "ops": chunk,
            "runId": run_id,
            "batchKey": id,
        });
        let result = crate::gateway::call(APPLY_TOOL, Some(arguments)).await?;
        if let Some(message) = apply_failed(&result) {
            return Err(eyre!(
                "{APPLY_TOOL} rejected batch {index} after {} applied: {message}",
                batch_ids.len()
            ));
        }
        batch_ids.push(id);
    }
    Ok(MermaidToTldrawOutput {
        batch_ids,
        ops: planned.ops.len(),
        shape_ids: planned.shape_ids,
        bounds: planned.bounds,
        warnings: planned.warnings,
    })
}
