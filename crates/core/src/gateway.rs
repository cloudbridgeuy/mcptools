use crate::catalog::{build_catalog, CatalogEntry, SUMMARY_MAX_CHARS};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_TIMEOUT_SECS: u64 = 300;
const MAX_TIMEOUT_SECS: u64 = 3600;

/// Convert a whole-second timeout into a `Duration`, scaling each unit by
/// `unit_ms` (defaulting to `1000` ms/s when `None` or `0`).
pub fn timeout_duration(secs: u64, unit_ms: Option<u64>) -> std::time::Duration {
    let unit = unit_ms.filter(|value| *value > 0).unwrap_or(1000);
    std::time::Duration::from_millis(secs.saturating_mul(unit))
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub upstreams: Vec<Upstream>,
}

impl Config {
    /// Per-request timeout: upstream `timeout_secs`, else `[gateway].timeout_secs`, else `default_secs`.
    pub fn request_timeout_secs(&self, upstream: &Upstream, default_secs: u64) -> u64 {
        upstream
            .timeout_secs
            .or(self.timeout_secs)
            .unwrap_or(default_secs)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Upstream {
    pub prefix: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub auth: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub redirect_port: Option<u16>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auth_params: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_metadata_url: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, rename = "readOnly")]
    pub read_only: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub spend: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct UpstreamTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

#[derive(Clone)]
pub struct GatewayTool {
    pub name: String,
    pub upstream: usize,
    pub original_name: String,
    pub description: String,
    pub input_schema: Value,
    pub requires_writes: bool,
    pub requires_spend: bool,
}

#[derive(Deserialize, Serialize)]
pub struct Cache {
    pub version: u32,
    pub fingerprint: String,
    pub tools: Vec<Vec<UpstreamTool>>,
}

#[derive(Debug, thiserror::Error)]
#[error("Invalid upstream configuration or catalog: {0}")]
pub struct Error(pub String);

#[derive(Clone)]
pub enum StartupFailure {
    Connect,
    Discover,
    Headers(String),
}

pub struct StartupCatalog {
    pub tools: Vec<GatewayTool>,
    pub cacheable: Option<Vec<Vec<UpstreamTool>>>,
    pub warnings: Vec<String>,
}

pub fn startup_catalog(
    config: &Config,
    outcomes: Vec<Result<Vec<UpstreamTool>, StartupFailure>>,
    existing_names: impl IntoIterator<Item = String>,
) -> Result<StartupCatalog, Error> {
    validate_config(config)?;
    if outcomes.len() != config.upstreams.len() {
        return Err(Error("missing upstream startup outcome".into()));
    }
    let mut discovered = Vec::new();
    let mut warnings = Vec::new();
    for (upstream, outcome) in config.upstreams.iter().zip(outcomes) {
        match outcome {
            Ok(tools) => discovered.push(tools),
            Err(failure) => {
                let reason = match failure {
                    StartupFailure::Connect => "connection or initialization failed".into(),
                    StartupFailure::Discover => "catalog fetch failed".into(),
                    StartupFailure::Headers(reason) => reason,
                };
                let hint = if upstream.auth.as_deref() == Some("oauth") {
                    format!("; {}", crate::gateway_status::login_hint(&upstream.prefix))
                } else {
                    String::new()
                };
                warnings.push(format!(
                    "warning: skipping upstream {}: {reason}{hint}",
                    upstream.prefix
                ));
                discovered.push(Vec::new());
            }
        }
    }
    let tools = merge_tools(config, &discovered, existing_names)?;
    Ok(StartupCatalog {
        tools,
        cacheable: warnings.is_empty().then_some(discovered),
        warnings,
    })
}

pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, PartialEq, Eq)]
pub enum Incompatible {
    Protocol,
    Tools,
}

pub fn initialize_params(client_version: &str) -> Value {
    serde_json::json!({
        "protocolVersion": PROTOCOL_VERSIONS[0],
        "capabilities": {},
        "clientInfo": {"name": "mcptools", "version": client_version}
    })
}

pub fn negotiate_initialize(result: &Value) -> Result<&'static str, Incompatible> {
    let version = PROTOCOL_VERSIONS
        .into_iter()
        .find(|version| result["protocolVersion"] == *version)
        .ok_or(Incompatible::Protocol)?;
    if !result["capabilities"]["tools"].is_object() {
        return Err(Incompatible::Tools);
    }
    Ok(version)
}

#[derive(Debug, PartialEq, Eq)]
pub enum HttpResponseType {
    Json,
    EventStream,
}

pub fn http_response_type(value: &str) -> Option<HttpResponseType> {
    match value
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "application/json" => Some(HttpResponseType::Json),
        "text/event-stream" => Some(HttpResponseType::EventStream),
        _ => None,
    }
}

pub fn http_session_header<'a>(method: &str, value: Option<&'a str>) -> Option<&'a str> {
    value.filter(|value| {
        method == "initialize"
            && !value.is_empty()
            && value.bytes().all(|byte| (33..=126).contains(&byte))
    })
}

pub fn http_event(bytes: &[u8]) -> Option<(usize, String)> {
    let mut start = 0;
    let mut data = Vec::new();
    loop {
        let end = start
            + bytes[start..]
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))?;
        let line = &bytes[start..end];
        start = end
            + if bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
        if line.is_empty() {
            return Some((start, data.join("\n")));
        }
        if let Some(value) = line.strip_prefix(b"data:") {
            data.push(
                String::from_utf8_lossy(value.strip_prefix(b" ").unwrap_or(value)).into_owned(),
            );
        }
    }
}

const HTTP_SECRET_MIN_CHARS: usize = 8;

fn is_credential_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "authorization" | "proxy-authorization" | "cookie"
    ) || ["token", "key", "secret", "password", "auth"]
        .iter()
        .any(|part| name.contains(part))
}

fn is_http_secret(value: &str) -> bool {
    value.chars().take(HTTP_SECRET_MIN_CHARS).count() == HTTP_SECRET_MIN_CHARS
}

pub fn http_secrets(headers: &BTreeMap<String, String>) -> Vec<String> {
    let mut secrets = BTreeSet::new();
    for (name, value) in headers {
        if !is_credential_header(name) {
            continue;
        }
        let value = value.trim();
        secrets.insert(value.to_owned());
        if let Some((scheme, credential)) = value.split_once(' ') {
            if !scheme.is_empty()
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                secrets.insert(credential.trim().to_owned());
            }
        }
    }
    secrets
        .into_iter()
        .filter(|secret| is_http_secret(secret))
        .collect()
}

pub fn redact_http_text(text: &str) -> String {
    static HEADERS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?m)(?:^|[\s{,])(?P<key_quote>["']?)(?P<name>[A-Za-z][A-Za-z0-9_-]*)["']?[ \t]*:[ \t]*"#)
            .expect("valid header pattern")
    });
    static BEARER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\bBearer\s+([^\s,;"'\[\]}]+)"#).expect("valid bearer pattern")
    });
    let mut ranges = Vec::new();
    let mut headers = HEADERS.captures_iter(text).peekable();
    while let Some(header) = headers.next() {
        if !is_credential_header(&header["name"]) {
            continue;
        }
        let mut start = header.get(0).expect("matched header").end();
        let quote = text[start..]
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'');
        if quote.is_some() {
            start += 1;
        }
        let limit = headers.peek().map_or(text.len(), |next| {
            next.get(0).expect("matched header").start()
        });
        let value = &text[start..limit];
        let end = value
            .find(|c| {
                c == '\r'
                    || c == '\n'
                    || match quote {
                        Some(quote) => c == quote,
                        None => {
                            !header["key_quote"].is_empty() && matches!(c, '"' | '\'' | ',' | '}')
                        }
                    }
            })
            .unwrap_or(value.len());
        let value = value[..end].trim_end();
        if is_http_secret(value) {
            ranges.push((start, start + value.len()));
        }
    }
    for bearer in BEARER.captures_iter(text) {
        let credential = bearer.get(1).expect("matched bearer credential");
        if is_http_secret(credential.as_str()) {
            ranges.push((credential.start(), credential.end()));
        }
    }
    ranges.sort_unstable();
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in ranges {
        if end <= cursor {
            continue;
        }
        if start > cursor {
            result.push_str(&text[cursor..start]);
        }
        result.push_str("[redacted]");
        cursor = end;
    }
    result.push_str(&text[cursor..]);
    result
}

pub fn http_result(value: Value, id: u64, secrets: &[String]) -> Result<Value, &'static str> {
    if value["jsonrpc"] != "2.0" || value["id"] != id || value.get("error").is_some() {
        return Err("invalid JSON-RPC response");
    }
    let mut result = value.get("result").cloned().ok_or("missing result")?;
    redact_http_secrets(&mut result, secrets)?;
    Ok(result)
}

pub struct EnvTemplate<'a> {
    parts: Vec<EnvPart<'a>>,
}

enum EnvPart<'a> {
    Literal(&'a str),
    Variable(&'a str),
}

impl<'a> EnvTemplate<'a> {
    pub fn parse(mut text: &'a str) -> Result<Self, &'static str> {
        let mut parts = Vec::new();
        while let Some(index) = text.find('$') {
            parts.push(EnvPart::Literal(&text[..index]));
            text = &text[index + 1..];
            if let Some(rest) = text.strip_prefix('$') {
                parts.push(EnvPart::Literal("$"));
                text = rest;
            } else if let Some(rest) = text.strip_prefix('{') {
                let end = rest.find('}').ok_or("unterminated environment reference")?;
                let name = &rest[..end];
                if name.is_empty()
                    || !name.as_bytes()[0].is_ascii_alphabetic() && !name.starts_with('_')
                    || !name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                {
                    return Err("invalid environment reference name");
                }
                parts.push(EnvPart::Variable(name));
                text = &rest[end + 1..];
            } else {
                parts.push(EnvPart::Literal("$"));
            }
        }
        parts.push(EnvPart::Literal(text));
        Ok(Self { parts })
    }

    pub fn variables(&self) -> BTreeSet<&'a str> {
        self.parts
            .iter()
            .filter_map(|part| match part {
                EnvPart::Variable(name) => Some(*name),
                EnvPart::Literal(_) => None,
            })
            .collect()
    }

    pub fn resolve(&self, environment: &BTreeMap<String, String>) -> Result<String, String> {
        let mut result = String::new();
        for part in &self.parts {
            result.push_str(match part {
                EnvPart::Literal(text) => text,
                EnvPart::Variable(name) => environment
                    .get(*name)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| (*name).to_owned())?,
            });
        }
        Ok(result)
    }
}

pub fn resolve_http_headers(
    upstream: &Upstream,
    environment: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Error> {
    upstream.headers.iter().map(|(name, value)| {
        let template = EnvTemplate::parse(value).map_err(|reason| Error(format!("upstream {} header {name}: {reason}", upstream.prefix)))?;
        let resolved = template.resolve(environment).map_err(|variable| Error(format!("upstream {} header {name}: environment variable {variable} is unset, empty or not Unicode", upstream.prefix)))?;
        if reqwest::header::HeaderValue::from_str(&resolved).is_err() {
            return Err(Error(format!("upstream {} header {name}: invalid resolved HTTP header", upstream.prefix)));
        }
        Ok((name.clone(), resolved))
    }).collect()
}

fn redact_http_secrets(value: &mut Value, secrets: &[String]) -> Result<(), &'static str> {
    match value {
        Value::String(text) => {
            for secret in secrets {
                *text = text.replace(secret, "[redacted]");
            }
        }
        Value::Array(values) => {
            for value in values {
                redact_http_secrets(value, secrets)?;
            }
        }
        Value::Object(values) => {
            for (mut key, mut value) in std::mem::take(values) {
                for secret in secrets {
                    key = key.replace(secret, "[redacted]");
                }
                redact_http_secrets(&mut value, secrets)?;
                if values.insert(key, value).is_some() {
                    return Err("response keys collide after credential filtering");
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_timeout(field: &str, value: Option<u64>) -> Result<(), Error> {
    match value {
        Some(0) => Err(Error(format!("{field} must be greater than 0"))),
        Some(value) if value > MAX_TIMEOUT_SECS => {
            Err(Error(format!("{field} must be at most {MAX_TIMEOUT_SECS}")))
        }
        _ => Ok(()),
    }
}

pub fn validate_config(config: &Config) -> Result<(), Error> {
    validate_timeout("gateway.timeout_secs", config.timeout_secs)?;
    let mut prefixes = BTreeSet::new();
    for (index, upstream) in config.upstreams.iter().enumerate() {
        validate_timeout(
            &format!("gateway.upstreams[{index}].timeout_secs"),
            upstream.timeout_secs,
        )?;
        if upstream.prefix.is_empty()
            || !upstream.prefix.as_bytes()[0].is_ascii_alphabetic()
            || !upstream
                .prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
            || !prefixes.insert(&upstream.prefix)
        {
            return Err(Error(format!("gateway.upstreams[{index}].prefix must be unique ASCII letters/digits starting with a letter")));
        }
        if let Some(auth) = &upstream.auth {
            if auth != "oauth"
                || upstream.url.is_none()
                || upstream
                    .headers
                    .keys()
                    .any(|name| name.eq_ignore_ascii_case("authorization"))
            {
                return Err(Error(format!("gateway.upstreams[{index}].auth oauth requires HTTP and no Authorization header")));
            }
        } else if upstream.client_id.is_some()
            || upstream.client_secret.is_some()
            || upstream.redirect_port.is_some()
            || upstream.redirect_uri.is_some()
            || upstream.authorization_endpoint.is_some()
            || upstream.token_endpoint.is_some()
            || !upstream.auth_params.is_empty()
            || !upstream.scopes.is_empty()
        {
            return Err(Error(format!(
                "gateway.upstreams[{index}] oauth settings require auth = oauth"
            )));
        }
        crate::oauth::validate_settings(upstream)
            .map_err(|error| Error(format!("gateway.upstreams[{index}] {error}")))?;
        if let Some(secret) = &upstream.client_secret {
            EnvTemplate::parse(secret).map_err(|reason| {
                Error(format!(
                    "upstream {} client_secret: {reason}",
                    upstream.prefix
                ))
            })?;
        }
        if upstream
            .client_id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty())
            || upstream
                .scopes
                .iter()
                .any(|scope| scope.is_empty() || scope.chars().any(char::is_whitespace))
        {
            return Err(Error(format!(
                "gateway.upstreams[{index}] invalid oauth settings"
            )));
        }
        match (&upstream.url, upstream.command.as_deref()) {
            (None, Some(command)) if !command.trim().is_empty() && !command.contains('\0') && upstream.headers.is_empty() => {},
            (Some(url), None) if upstream.args.is_empty() && upstream.env.is_empty() => {
                let parsed = reqwest::Url::parse(url).map_err(|_| Error(format!("gateway.upstreams[{index}].url is invalid")))?;
                let loopback = parsed.host_str().is_some_and(|host| host == "localhost" || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()));
                if !(parsed.scheme() == "https" || parsed.scheme() == "http" && loopback) || !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
                    return Err(Error(format!("gateway.upstreams[{index}].url must use HTTPS or loopback HTTP")));
                }
                for (name, value) in &upstream.headers {
                    if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() || reqwest::header::HeaderValue::from_str(value).is_err() {
                        return Err(Error(format!("gateway.upstreams[{index}].headers contains an invalid header")));
                    }
                    EnvTemplate::parse(value).map_err(|reason| Error(format!("upstream {} header {name}: {reason}", upstream.prefix)))?;
                }
            }
            _ => return Err(Error(format!("gateway.upstreams[{index}] must specify either command or url with matching options"))),
        }
        if upstream.args.iter().any(|arg| arg.contains('\0')) {
            return Err(Error(format!(
                "gateway.upstreams[{index}].args must contain no NUL"
            )));
        }
        if upstream
            .env
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
        {
            return Err(Error(format!("gateway.upstreams[{index}].env needs nonempty keys without '=' or NUL, and values without NUL")));
        }
    }
    Ok(())
}

pub fn fingerprint(config: &Config) -> String {
    let mut sanitized = config.clone();
    for upstream in &mut sanitized.upstreams {
        upstream.client_secret = None;
        for value in upstream.headers.values_mut() {
            value.clear();
        }
    }
    format!(
        "{:x}",
        md5::compute(serde_json::to_vec(&sanitized).expect("serializable config"))
    )
}

pub fn reusable_cache(config: &Config, cache: &Cache) -> bool {
    cache.version == 1
        && cache.fingerprint == fingerprint(config)
        && cache.tools.len() == config.upstreams.len()
}

pub fn merge_tools(
    config: &Config,
    discovered: &[Vec<UpstreamTool>],
    existing_names: impl IntoIterator<Item = String>,
) -> Result<Vec<GatewayTool>, Error> {
    if discovered.len() != config.upstreams.len() {
        return Err(Error("missing upstream catalog".into()));
    }
    let mut names: BTreeSet<String> = existing_names.into_iter().collect();
    let mut tools = Vec::new();
    for (index, (upstream, discovered)) in config.upstreams.iter().zip(discovered).enumerate() {
        for tool in discovered {
            if tool.name.is_empty()
                || !tool.input_schema.is_object()
                || tool.input_schema.get("type").and_then(Value::as_str) != Some("object")
            {
                return Err(Error(
                    "tool names must be nonempty and inputSchema must be an object schema".into(),
                ));
            }
            let normalized: String = tool
                .name
                .chars()
                .map(|character| {
                    if character.is_ascii_alphanumeric() || character == '_' {
                        character
                    } else {
                        '_'
                    }
                })
                .collect();
            let name = format!("{}_{}", upstream.prefix, normalized);
            if !names.insert(name.clone()) {
                return Err(Error(format!("duplicate tool name: {name}")));
            }
            let requires_spend = upstream.spend.contains(&tool.name);
            tools.push(GatewayTool {
                name,
                upstream: index,
                original_name: tool.name.clone(),
                description: tool.description.clone(),
                input_schema: tool.input_schema.clone(),
                requires_writes: requires_spend || !upstream.read_only.contains(&tool.name),
                requires_spend,
            });
        }
    }
    Ok(tools)
}

pub fn merge_catalog(mut existing: Vec<CatalogEntry>, tools: &[GatewayTool]) -> Vec<CatalogEntry> {
    let summaries: Vec<String> = tools
        .iter()
        .map(|tool| tool.description.chars().take(SUMMARY_MAX_CHARS).collect())
        .collect();
    existing.extend(build_catalog(
        tools
            .iter()
            .zip(&summaries)
            .map(|(tool, summary)| (tool.name.as_str(), summary.as_str())),
    ));
    existing
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn initialize_requests_the_latest_supported_protocol_version() {
        assert_eq!(initialize_params("1")["protocolVersion"], "2025-11-25");
    }

    #[test]
    fn initialize_accepts_every_supported_version_the_server_answers_with() {
        for version in ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"] {
            let result = json!({"protocolVersion":version,"capabilities":{"tools":{}}});
            assert_eq!(negotiate_initialize(&result), Ok(version));
        }
    }

    #[test]
    fn initialize_rejects_unknown_or_missing_versions_and_missing_tools() {
        for result in [
            json!({"protocolVersion":"2099-01-01","capabilities":{"tools":{}}}),
            json!({"protocolVersion":20251125,"capabilities":{"tools":{}}}),
            json!({"capabilities":{"tools":{}}}),
        ] {
            assert_eq!(negotiate_initialize(&result), Err(Incompatible::Protocol));
        }
        let result = json!({"protocolVersion":"2025-11-25","capabilities":{}});
        assert_eq!(negotiate_initialize(&result), Err(Incompatible::Tools));
    }

    #[test]
    fn timeout_duration_defaults_to_seconds_and_scales_when_unit_is_positive() {
        use std::time::Duration;
        assert_eq!(timeout_duration(30, None), Duration::from_secs(30));
        assert_eq!(timeout_duration(30, Some(0)), Duration::from_secs(30));
        assert_eq!(timeout_duration(3, Some(100)), Duration::from_millis(300));
        assert_eq!(
            timeout_duration(u64::MAX, Some(1000)),
            Duration::from_millis(u64::MAX)
        );
    }

    #[test]
    fn timeout_defaults_to_three_hundred_seconds() {
        let config = config(json!({"upstreams":[{"prefix":"a","command":"x"}]})).unwrap();
        assert_eq!(
            config.request_timeout_secs(&config.upstreams[0], DEFAULT_TIMEOUT_SECS),
            300
        );
    }

    #[test]
    fn timeout_secs_is_honored() {
        let config =
            config(json!({"upstreams":[{"prefix":"a","command":"x","timeout_secs":120}]})).unwrap();
        assert_eq!(
            config.request_timeout_secs(&config.upstreams[0], DEFAULT_TIMEOUT_SECS),
            120
        );
    }

    #[test]
    fn timeout_secs_zero_is_rejected() {
        let error = config(json!({"upstreams":[{"prefix":"a","command":"x","timeout_secs":0}]}))
            .err()
            .unwrap();
        assert!(error
            .to_string()
            .contains("timeout_secs must be greater than 0"));
    }

    #[test]
    fn request_timeout_uses_upstream_then_gateway_then_builtin_default() {
        for (shared, upstream, expected) in [
            (None, None, 300),
            (Some(120), None, 120),
            (None, Some(600), 600),
            (Some(120), Some(600), 600),
            (Some(600), Some(1), 1),
        ] {
            let mut value = json!({"upstreams":[{"prefix":"a","command":"x"}]});
            if let Some(shared) = shared {
                value["timeout_secs"] = json!(shared);
            }
            if let Some(upstream) = upstream {
                value["upstreams"][0]["timeout_secs"] = json!(upstream);
            }
            let config = config(value).unwrap();
            assert_eq!(
                config.request_timeout_secs(&config.upstreams[0], DEFAULT_TIMEOUT_SECS),
                expected
            );
        }
    }

    #[test]
    fn startup_skips_runtime_failures_without_caching_or_changing_indices() {
        let config = config(json!({"upstreams":[
            {"prefix":"broken","url":"https://example.test","auth":"oauth","client_secret":"secret-value","client_id":"id"},
            {"prefix":"healthy","command":"x"}
        ]})).unwrap();
        for failure in [StartupFailure::Connect, StartupFailure::Discover] {
            let tools =
                serde_json::from_value(json!([{"name":"echo","inputSchema":{"type":"object"}}]))
                    .unwrap();
            let catalog = startup_catalog(&config, vec![Err(failure), Ok(tools)], []).unwrap();
            assert_eq!(catalog.tools[0].name, "healthy_echo");
            assert_eq!(catalog.tools[0].upstream, 1);
            assert!(catalog.cacheable.is_none());
            assert_eq!(catalog.warnings.len(), 1);
            assert!(catalog.warnings[0].contains("run mcptools gateway login broken"));
            let warning = &catalog.warnings[0];
            assert!(
                warning.find("gateway_login {\"name\":\"broken\"}").unwrap()
                    < warning.find("run mcptools gateway login broken").unwrap()
            );
            assert!(warning.contains("allowWrites") && warning.contains("no restart"));
            assert!(!catalog.warnings[0].contains("secret-value"));
        }
    }

    #[test]
    fn startup_keeps_invalid_configuration_and_tool_clashes_fatal() {
        let mut config = config(json!({"upstreams":[{"prefix":"a","command":"x"}]})).unwrap();
        let tools =
            serde_json::from_value(json!([{"name":"echo","inputSchema":{"type":"object"}}]))
                .unwrap();
        assert!(startup_catalog(&config, vec![Ok(tools)], ["a_echo".into()]).is_err());
        config.upstreams[0].prefix = "invalid_prefix".into();
        assert!(startup_catalog(&config, vec![Err(StartupFailure::Connect)], []).is_err());
    }

    #[test]
    fn http_session_headers_and_response_types() {
        assert_eq!(
            http_session_header("initialize", Some("session-1")),
            Some("session-1")
        );
        assert_eq!(http_session_header("initialize", None), None);
        assert!(http_session_header("initialize", Some("bad\nvalue")).is_none());
        assert!(http_session_header("initialize", Some("session with spaces")).is_none());
        assert!(http_session_header("tools/list", Some("later-session")).is_none());
        assert!(http_session_header("notifications/initialized", Some("later-session")).is_none());
        assert_eq!(
            http_response_type("application/json; charset=utf-8"),
            Some(HttpResponseType::Json)
        );
        assert_eq!(
            http_response_type("text/event-stream; charset=utf-8"),
            Some(HttpResponseType::EventStream)
        );
        assert_eq!(http_response_type("text/html"), None);
    }

    #[test]
    fn http_events_support_split_frames_and_line_endings() {
        for ending in ["\n", "\r\n", "\r"] {
            let event = format!(
                ": heartbeat{ending}data: {{\"jsonrpc\":{ending}data: \"2.0\"}}{ending}{ending}"
            );
            assert_eq!(
                http_event(event.as_bytes()),
                Some((event.len(), "{\"jsonrpc\":\n\"2.0\"}".into()))
            );
            assert_eq!(
                http_event(event.trim_end_matches(['\r', '\n']).as_bytes()),
                None
            );
        }
    }

    #[test]
    fn http_results_filter_nested_keys_and_values_and_reject_collisions() {
        let secrets = vec!["secret-token".into()];
        let result = http_result(json!({"jsonrpc":"2.0","id":1,"result":{"secret-token":[{"text":"echo secret-token"}]}}), 1, &secrets).unwrap();
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("secret-token"));
        assert!(http_result(
            json!({"jsonrpc":"2.0","id":1,"result":{"secret-token":1,"[redacted]":2}}),
            1,
            &secrets
        )
        .is_err());
        assert!(http_result(json!({"jsonrpc":"2.0","id":2,"result":{}}), 1, &secrets).is_err());
    }

    #[test]
    fn http_secrets_only_cover_credential_headers() {
        let headers = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).into(), (*value).into()))
                .collect()
        };
        let secrets = http_secrets(&headers(&[
            ("X-Team", "engineering-team"),
            ("Content-Type", "application/json"),
        ]));
        assert!(secrets.is_empty(), "{secrets:?}");
        let result = http_result(
            json!({"jsonrpc":"2.0","id":1,"result":{"text":"engineering"}}),
            1,
            &http_secrets(&headers(&[("X-Team", "eng")])),
        )
        .unwrap();
        assert_eq!(result, json!({"text":"engineering"}));

        let secrets = http_secrets(&headers(&[("authorization", "Bearer abc123456789")]));
        assert!(secrets.contains(&"abc123456789".to_string()), "{secrets:?}");
        assert!(secrets.contains(&"Bearer abc123456789".to_string()));
        let result = http_result(
            json!({"jsonrpc":"2.0","id":1,"result":{"text":"token abc123456789"}}),
            1,
            &secrets,
        )
        .unwrap();
        assert_eq!(result, json!({"text":"token [redacted]"}));

        assert!(http_secrets(&headers(&[("Authorization", "short")])).is_empty());
        assert!(
            http_secrets(&headers(&[("Authorization", "Bearer short")]))
                == vec!["Bearer short".to_string()]
        );

        let secrets = http_secrets(&headers(&[
            ("Cookie", "session=abcdef123456"),
            ("X-Api-Key", "key-abcdef123456"),
            ("Proxy-Authorization", "Basic dXNlcjpwYXNz"),
            ("X-Client-Secret", "s3cr3t-value"),
        ]));
        for expected in [
            "session=abcdef123456",
            "key-abcdef123456",
            "Basic dXNlcjpwYXNz",
            "dXNlcjpwYXNz",
            "s3cr3t-value",
        ] {
            assert!(
                secrets.contains(&expected.to_string()),
                "{expected} {secrets:?}"
            );
        }
    }

    #[test]
    fn http_text_redacts_credential_spans_without_consuming_other_headers() {
        for (input, expected) in [
            (
                "reason: denied x-api-key: header-api-secret",
                "reason: denied x-api-key: [redacted]",
            ),
            (
                "x-api-key: first-secret content-type: text/plain x-client-secret: second-secret",
                "x-api-key: [redacted] content-type: text/plain x-client-secret: [redacted]",
            ),
            (
                r#"{"reason":"denied","authorization":"Basic dXNlcjpwYXNz", bad"#,
                r#"{"reason":"denied","authorization":"[redacted]", bad"#,
            ),
            (
                "Cookie: session=abcdef123456; theme=dark\nreason: denied",
                "Cookie: [redacted]\nreason: denied",
            ),
            (
                r#"Authorization: Digest username="secret-user", nonce="secret-nonce""#,
                "Authorization: [redacted]",
            ),
            (
                r#"Cookie: session="secret-session", other=secret-other"#,
                "Cookie: [redacted]",
            ),
            (
                r#"{"x-api-key": header-secret, "reason":"denied"}"#,
                r#"{"x-api-key": [redacted], "reason":"denied"}"#,
            ),
            (
                "inline Bearer [REDACTED] and context",
                "inline Bearer [REDACTED] and context",
            ),
            (
                "inline Bearer\n\t embedded-secret and context",
                "inline Bearer\n\t [redacted] and context",
            ),
            (
                "inline Bearer short and context",
                "inline Bearer short and context",
            ),
            (
                "inline Bearer abcdefg and context",
                "inline Bearer abcdefg and context",
            ),
            (
                "inline Bearer abcdefgh and context",
                "inline Bearer [redacted] and context",
            ),
        ] {
            assert_eq!(redact_http_text(input), expected, "{input}");
        }
    }

    #[test]
    fn http_header_templates_resolve_from_a_map_without_recursive_expansion() {
        let environment = BTreeMap::from([
            ("TOKEN".into(), "${OTHER}".into()),
            ("_suffix2".into(), "value".into()),
        ]);
        let template =
            EnvTemplate::parse("Bearer ${TOKEN}/${_suffix2}/${TOKEN} $$ $cash $${OTHER} café")
                .unwrap();
        assert_eq!(template.variables(), BTreeSet::from(["TOKEN", "_suffix2"]));
        assert_eq!(
            template.resolve(&environment).unwrap(),
            "Bearer ${OTHER}/value/${OTHER} $ $cash ${OTHER} café"
        );
        for literal in ["plain", "$cash", "$", "café", ""] {
            let template = EnvTemplate::parse(literal).unwrap();
            assert!(template.variables().is_empty());
            assert_eq!(template.resolve(&BTreeMap::new()).unwrap(), literal);
        }
    }

    #[test]
    fn http_header_templates_missing_empty_and_invalid_values_are_safe() {
        let config = config(json!({"upstreams": [{"prefix": "remote", "url": "https://example.com", "headers": {"Authorization": "Bearer ${TOKEN}"}}]})).unwrap();
        for environment in [
            BTreeMap::new(),
            BTreeMap::from([("TOKEN".into(), String::new())]),
            BTreeMap::from([("TOKEN".into(), "secret\nvalue".into())]),
        ] {
            let error = resolve_http_headers(&config.upstreams[0], &environment)
                .unwrap_err()
                .to_string();
            assert!(error.contains("remote"));
            assert!(error.contains("Authorization"));
            assert!(!error.contains("Bearer"));
            assert!(!error.contains("secret"));
            if environment.get("TOKEN").is_none_or(String::is_empty) {
                assert!(error.contains("TOKEN"));
            }
        }
        let mut resolved = config.clone();
        resolved.upstreams[0].headers = resolve_http_headers(
            &config.upstreams[0],
            &BTreeMap::from([("TOKEN".into(), "resolved-secret".into())]),
        )
        .unwrap();
        assert_eq!(fingerprint(&config), fingerprint(&resolved));
    }

    #[test]
    fn http_header_templates_reject_malformed_references() {
        for template in ["${", "${1X}", "${}", "${TOKEN:-default}", "${${TOKEN}}"] {
            let result = config(
                json!({"upstreams": [{"prefix": "remote", "url": "https://example.com", "headers": {"Authorization": template}}]}),
            );
            assert!(result.is_err(), "malformed header template accepted");
            let error = result.err().unwrap().to_string();
            assert!(error.contains("remote"));
            assert!(error.contains("Authorization"));
            assert!(!error.contains(template));
        }
    }

    #[test]
    fn oauth_client_secret_templates_resolve_and_reject_malformed_references() {
        let environment = BTreeMap::from([("SECRET".into(), "${NO_RECURSION}".into())]);
        for (text, expected) in [
            ("plain-secret", "plain-secret"),
            ("${SECRET}$$$cash", "${NO_RECURSION}$$cash"),
            ("$${SECRET}", "${SECRET}"),
        ] {
            let config = config(json!({"upstreams":[{"prefix":"remote","url":"https://example.com","auth":"oauth","client_id":"id","client_secret":text}]})).unwrap();
            assert_eq!(
                crate::oauth::resolve_client_secret(&config.upstreams[0], &environment)
                    .unwrap()
                    .as_deref(),
                Some(expected)
            );
        }
        for text in ["${", "${1X}", "${}", "${SECRET:-default}", "${${SECRET}}"] {
            let result = config(
                json!({"upstreams":[{"prefix":"remote","url":"https://example.com","auth":"oauth","client_id":"id","client_secret":text}]}),
            );
            assert!(result.is_err(), "malformed client_secret template accepted");
            let error = result.err().unwrap().to_string();
            assert!(error.contains("remote") && error.contains("client_secret"));
            assert!(!error.contains(text));
        }
        let config = config(json!({"upstreams":[{"prefix":"remote","url":"https://example.com","auth":"oauth","client_id":"id","client_secret":"private-prefix-${SECRET}"}]})).unwrap();
        for environment in [
            BTreeMap::new(),
            BTreeMap::from([("SECRET".into(), String::new())]),
        ] {
            let error = crate::oauth::resolve_client_secret(&config.upstreams[0], &environment)
                .unwrap_err()
                .to_string();
            assert!(error.contains("remote") && error.contains("SECRET"));
            assert!(!error.contains("private-prefix"));
        }
        let mut upstream = config.upstreams[0].clone();
        upstream.client_secret = None;
        assert_eq!(
            crate::oauth::resolve_client_secret(&upstream, &BTreeMap::new()).unwrap(),
            None
        );
    }

    #[test]
    fn http_config_accepts_secure_and_loopback_urls() {
        for url in [
            "https://example.com/mcp",
            "http://127.0.0.1:8080/mcp",
            "http://[::1]/mcp",
            "http://localhost/mcp",
        ] {
            assert!(config(json!({"upstreams": [{"prefix": "remote", "url": url, "headers": {"Authorization": "secret"}}]})).is_ok(), "{url}");
        }
    }

    #[test]
    fn http_config_rejects_insecure_urls_and_mixed_transports() {
        for upstream in [
            json!({"prefix": "a", "url": "http://example.com"}),
            json!({"prefix": "a", "url": "ftp://localhost"}),
            json!({"prefix": "a", "url": "https://example.com", "command": "x"}),
            json!({"prefix": "a", "url": "https://example.com", "command": ""}),
            json!({"prefix": "a", "url": "https://example.com", "args": ["x"]}),
            json!({"prefix": "a"}),
        ] {
            assert!(config(json!({"upstreams": [upstream]})).is_err());
        }
    }

    #[test]
    fn http_cache_fingerprint_excludes_header_values() {
        let first = config(json!({"upstreams": [{"prefix": "a", "url": "https://example.com", "headers": {"Authorization": "secret"}}]})).unwrap();
        let second = config(json!({"upstreams": [{"prefix": "a", "url": "https://example.com", "headers": {"Authorization": "other"}}]})).unwrap();
        assert_eq!(fingerprint(&first), fingerprint(&second));
    }

    #[test]
    fn oauth_config_and_cache_exclude_configured_secrets() {
        let base = serde_json::json!({"upstreams":[{"prefix":"a","url":"https://example.com","auth":"oauth","client_id":"id","client_secret":"first","redirect_port":12345,"redirect_uri":"https://example.com/return"}]});
        let first = config(base.clone()).unwrap();
        let mut changed = base.clone();
        changed["upstreams"][0]["client_secret"] = serde_json::json!("second");
        assert_eq!(fingerprint(&first), fingerprint(&config(changed).unwrap()));
        assert_eq!(
            crate::oauth::redirect_uri(&first.upstreams[0], 5555)
                .unwrap()
                .to_string(),
            "https://example.com/return"
        );
        for (field, value) in [
            ("redirect_port", serde_json::json!(65536)),
            ("redirect_port", serde_json::json!(-1)),
            ("redirect_port", serde_json::json!(0)),
            (
                "redirect_uri",
                serde_json::json!("https://example.com/path?query=yes"),
            ),
            ("client_secret", serde_json::json!("")),
            ("auth", serde_json::Value::Null),
        ] {
            let mut invalid = base.clone();
            invalid["upstreams"][0][field] = value;
            assert!(config(invalid).is_err(), "{field}");
        }
        let mut local = first.upstreams[0].clone();
        local.redirect_uri = None;
        assert_eq!(
            crate::oauth::redirect_uri(&local, 5555)
                .unwrap()
                .to_string(),
            "http://127.0.0.1:5555/callback"
        );
        local.redirect_port = Some(65535);
        assert!(crate::oauth::validate_settings(&local).is_ok());
    }

    #[test]
    fn client_metadata_url_is_an_oauth_setting_that_keys_the_cache_only_when_set() {
        let plain =
            json!({"upstreams":[{"prefix":"a","url":"https://example.com","auth":"oauth"}]});
        let mut with_url = plain.clone();
        with_url["upstreams"][0]["client_metadata_url"] =
            json!("https://client.example/client.json");
        let plain = config(plain).unwrap();
        let with_url = config(with_url).unwrap();
        assert_ne!(fingerprint(&plain), fingerprint(&with_url));
        assert!(serde_json::to_value(&plain).unwrap()["upstreams"][0]
            .get("client_metadata_url")
            .is_none());
        let without_auth = json!({"upstreams":[{"prefix":"a","url":"https://example.com","client_metadata_url":"https://client.example/client.json"}]});
        assert!(config(without_auth).is_err());
    }

    fn static_oauth(extra: serde_json::Value) -> serde_json::Value {
        let mut upstream = json!({"prefix":"gmail","url":"https://gmailmcp.googleapis.com/mcp/v1","auth":"oauth","client_id":"id","authorization_endpoint":"https://accounts.google.com/o/oauth2/v2/auth","token_endpoint":"https://oauth2.googleapis.com/token"});
        for (key, value) in extra.as_object().unwrap() {
            upstream[key] = value.clone();
        }
        json!({"upstreams":[upstream]})
    }

    #[test]
    fn static_oauth_endpoints_and_auth_params_parse() {
        let parsed = config(static_oauth(
            json!({"auth_params":{"access_type":"offline","prompt":"consent"}}),
        ))
        .unwrap();
        let upstream = &parsed.upstreams[0];
        assert_eq!(
            upstream.authorization_endpoint.as_deref(),
            Some("https://accounts.google.com/o/oauth2/v2/auth")
        );
        assert_eq!(
            upstream.token_endpoint.as_deref(),
            Some("https://oauth2.googleapis.com/token")
        );
        assert_eq!(upstream.auth_params["access_type"], "offline");
        assert!(config(static_oauth(json!({}))).is_ok());
    }

    #[test]
    fn static_oauth_endpoints_must_come_as_a_https_pair() {
        for extra in [
            json!({"token_endpoint":null}),
            json!({"authorization_endpoint":null}),
            json!({"authorization_endpoint":"http://accounts.google.com/auth"}),
            json!({"token_endpoint":"http://oauth2.googleapis.com/token"}),
            json!({"token_endpoint":"not a url"}),
            json!({"authorization_endpoint":"https://user@accounts.google.com/auth"}),
            json!({"authorization_endpoint":"https://accounts.google.com/auth#frag"}),
            json!({"client_id":null}),
        ] {
            assert!(config(static_oauth(extra.clone())).is_err(), "{extra}");
        }
    }

    #[test]
    fn auth_params_reject_owned_keys_and_need_oauth() {
        for key in [
            "response_type",
            "client_id",
            "redirect_uri",
            "state",
            "code_challenge",
            "code_challenge_method",
            "scope",
            "resource",
            "Scope",
            "",
        ] {
            let mut value = static_oauth(json!({}));
            value["upstreams"][0]["auth_params"] = json!({ key: "x" });
            assert!(config(value).is_err(), "{key}");
        }
        let plain = json!({"upstreams":[{"prefix":"a","url":"https://example.com","auth_params":{"prompt":"consent"}}]});
        assert!(config(plain).is_err());
        let plain = json!({"upstreams":[{"prefix":"a","url":"https://example.com","authorization_endpoint":"https://example.com/a","token_endpoint":"https://example.com/t"}]});
        assert!(config(plain).is_err());
    }

    #[test]
    fn new_oauth_keys_leave_existing_fingerprints_unchanged() {
        let with_defaults = config(
            json!({"upstreams":[{"prefix":"a","url":"https://example.com","auth":"oauth"}]}),
        )
        .unwrap();
        let serialized = serde_json::to_value(&with_defaults).unwrap();
        for key in [
            "authorization_endpoint",
            "token_endpoint",
            "auth_params",
            "client_metadata_url",
        ] {
            assert!(serialized["upstreams"][0].get(key).is_none(), "{key}");
        }
    }

    fn config(value: serde_json::Value) -> Result<Config, Error> {
        let config = serde_json::from_value(value).map_err(|error| Error(error.to_string()))?;
        validate_config(&config)?;
        Ok(config)
    }

    #[test]
    fn spend_list_marks_paid_tools_and_keeps_old_configs_unchanged() {
        let tools: Vec<UpstreamTool> = serde_json::from_value(json!([
            {"name":"search","inputSchema":{"type":"object"}},
            {"name":"render","inputSchema":{"type":"object"}},
            {"name":"paid_read","inputSchema":{"type":"object"}}
        ]))
        .unwrap();
        let with_spend = config(json!({"upstreams":[{"prefix":"fake","command":"x","readOnly":["search","paid_read"],"spend":["render","paid_read"]}]})).unwrap();
        let merged = merge_tools(&with_spend, std::slice::from_ref(&tools), []).unwrap();
        let flags: Vec<(bool, bool)> = merged
            .iter()
            .map(|tool| (tool.requires_writes, tool.requires_spend))
            .collect();
        assert_eq!(flags, [(false, false), (true, true), (true, true)]);
        let without =
            config(json!({"upstreams":[{"prefix":"fake","command":"x","readOnly":["search"]}]}))
                .unwrap();
        let merged = merge_tools(&without, &[tools], []).unwrap();
        assert!(merged.iter().all(|tool| !tool.requires_spend));
        assert_eq!(
            serde_json::to_value(&without).unwrap()["upstreams"][0].get("spend"),
            None
        );
    }

    #[test]
    fn config_rejects_ambiguous_prefixes_unknown_fields_and_invalid_process_arguments() {
        for value in [
            json!({"upstreams": [{"prefix": "has_under", "command": "x"}]}),
            json!({"upstreams": [{"prefix": "a", "command": ""}]}),
            json!({"upstreams": [{"prefix": "a", "command": "x", "url": "https://example.com"}]}),
            json!({"upstreams": [{"prefix": "a", "command": "x"}, {"prefix": "a", "command": "y"}]}),
            json!({"upstreams": [{"prefix": "a", "command": "x", "env": {"BAD=KEY": "secret"}}]}),
        ] {
            assert!(config(value).is_err());
        }
    }

    #[test]
    fn cache_key_covers_all_gateway_configuration_and_ignores_toml_formatting() {
        let value = json!({"upstreams": [{"prefix": "a", "command": "x"}]});
        let config = self::config(value.clone()).unwrap();
        assert_eq!(
            fingerprint(&config),
            fingerprint(
                &crate::config::parse("[[gateway.upstreams]]\nprefix = 'a'\ncommand = 'x'\n")
                    .unwrap()
                    .gateway
            )
        );
        let cache = Cache {
            version: 1,
            fingerprint: fingerprint(&config),
            tools: vec![vec![]],
        };
        assert!(reusable_cache(&config, &cache));
        for field in ["prefix", "command", "args", "env", "readOnly"] {
            let mut changed = value.clone();
            changed["upstreams"][0][field] = match field {
                "args" | "readOnly" => json!(["echo"]),
                "env" => json!({"TOKEN": "changed"}),
                _ => json!("changed"),
            };
            assert!(!reusable_cache(&self::config(changed).unwrap(), &cache));
        }
    }

    #[test]
    fn merge_rejects_collisions_and_ignores_upstream_safety_annotations() {
        let config =
            config(json!({"upstreams":[{"prefix":"fake","command":"x","readOnly":["read"]}]}))
                .unwrap();
        let tools: Vec<UpstreamTool> = serde_json::from_value(json!([
            {"name":"echo","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}},
            {"name":"read","inputSchema":{"type":"object"}}
        ]))
        .unwrap();
        let merged = merge_tools(&config, std::slice::from_ref(&tools), []).unwrap();
        assert!(merged[0].requires_writes);
        assert!(!merged[1].requires_writes);
        assert_eq!(merge_catalog(vec![], &merged)[0].domain, "fake");
        assert!(merge_tools(&config, &[tools], ["fake_echo".into()]).is_err());
    }

    #[test]
    fn merge_normalizes_each_non_identifier_character_and_preserves_original_policy() {
        let config = config(json!({"upstreams":[{"prefix":"fake","command":"x","readOnly":["resolve-library-id", "query_docs"]}]})).unwrap();
        let tools: Vec<UpstreamTool> = serde_json::from_value(json!([
            {"name":"resolve-library-id","inputSchema":{"type":"object"}},
            {"name":"query.docs","inputSchema":{"type":"object"}},
            {"name":"9_Az /é😀-$","inputSchema":{"type":"object"}}
        ]))
        .unwrap();
        let merged = merge_tools(&config, &[tools], []).unwrap();
        assert_eq!(merged[0].name, "fake_resolve_library_id");
        assert_eq!(merged[0].original_name, "resolve-library-id");
        assert!(!merged[0].requires_writes);
        assert_eq!(merged[1].name, "fake_query_docs");
        assert!(merged[1].requires_writes);
        assert_eq!(merged[2].name, "fake_9_Az______");
        assert_eq!(merged[2].original_name, "9_Az /é😀-$");
    }

    #[test]
    fn merge_rejects_normalized_collisions_with_upstream_or_reserved_names() {
        let config = config(json!({"upstreams":[{"prefix":"fake","command":"x"}]})).unwrap();
        let tools: Vec<UpstreamTool> = serde_json::from_value(json!([
            {"name":"a-b","inputSchema":{"type":"object"}},
            {"name":"a_b","inputSchema":{"type":"object"}}
        ]))
        .unwrap();
        assert!(merge_tools(&config, std::slice::from_ref(&tools), [])
            .err()
            .unwrap()
            .to_string()
            .contains("duplicate tool name: fake_a_b"));
        assert!(merge_tools(&config, &[tools[..1].to_vec()], ["fake_a_b".into()]).is_err());
    }
}
