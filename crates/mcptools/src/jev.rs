pub fn gateway_config(
) -> Result<Option<mcptools_core::jev::GatewayConfig>, mcptools_core::jev::ConfigError> {
    let var = |key: &str| std::env::var(key).ok();
    let file = if mcptools_core::jev::needs_file(var)? {
        crate::config::jev().map_err(|_| mcptools_core::jev::ConfigError::UnknownProvider)?
    } else {
        mcptools_core::config::Jev::default()
    };
    mcptools_core::jev::gateway_config_with_file(var, &file)
}

pub const JEV_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
pub enum JevError {
    #[error("gateway unreachable")]
    Unreachable,
    #[error("gateway returned HTTP {status}")]
    HttpStatus { status: u16, body: String },
}

async fn classify_one(
    client: &reqwest::Client,
    cfg: &mcptools_core::jev::GatewayConfig,
    body: &serde_json::Value,
) -> Result<String, JevError> {
    let resp = client
        .post(&cfg.endpoint)
        .bearer_auth(cfg.api_key.expose())
        .json(body)
        .send()
        .await
        .map_err(|_| JevError::Unreachable)?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        let redacted = text.replace(cfg.api_key.expose(), "[redacted]");
        let body =
            mcptools_core::jev::truncate_body(&redacted, mcptools_core::jev::MAX_ERROR_BODY_BYTES);
        eprintln!("jev: gateway returned HTTP {}: {body}", status.as_u16());
        return Err(JevError::HttpStatus {
            status: status.as_u16(),
            body,
        });
    }
    resp.text().await.map_err(|_| JevError::Unreachable)
}

pub async fn classify_all(
    cfg: &mcptools_core::jev::GatewayConfig,
    bodies: &[serde_json::Value],
) -> Result<Vec<String>, JevError> {
    let client = reqwest::Client::builder()
        .timeout(JEV_TIMEOUT)
        .build()
        .map_err(|_| JevError::Unreachable)?;
    futures::future::join_all(bodies.iter().map(|b| classify_one(&client, cfg, b)))
        .await
        .into_iter()
        .collect()
}
