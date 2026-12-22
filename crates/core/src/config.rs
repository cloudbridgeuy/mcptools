use crate::gateway;
use crate::trace::PermissionKind;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub gateway: gateway::Config,
    pub atlassian: Atlassian,
    pub linear: Linear,
    pub jev: Jev,
    pub images: Images,
    pub http: Http,
    pub mcp: Mcp,
    pub general: General,
    pub diagram: Diagram,
    pub md: Md,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Http {
    pub allowed_hosts: Vec<String>,
}

impl Http {
    pub fn allowed_hosts(&self, environment: Option<&str>) -> String {
        environment.map_or_else(|| self.allowed_hosts.join(","), str::to_owned)
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mcp {
    pub discovery: Option<bool>,
    pub code_mode: Option<bool>,
    pub execute_timeout_secs: Option<u64>,
    pub execute_max_timeout_secs: Option<u64>,
    pub tool_timeout_secs: Option<u64>,
    pub execute_memory_mb: Option<u64>,
    pub execute_output_kb: Option<u64>,
    pub trace_retention_days: Option<u64>,
    pub trace_max_files: Option<u64>,
    pub trace_payloads: Option<bool>,
    pub otlp_endpoint: Option<String>,
    pub jev_per_tool: Option<bool>,
    pub mermaid_op_limit: Option<u64>,
    pub deny_tools: Vec<String>,
    pub tool_classes: std::collections::BTreeMap<String, PermissionKind>,
}

pub(crate) fn parse_bool_env(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub const DEFAULT_TRACE_RETENTION_DAYS: u64 = 7;
pub const DEFAULT_TRACE_MAX_FILES: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceSettings {
    pub retention_days: u64,
    pub max_files: usize,
    pub payloads: bool,
    pub otlp_endpoint: Option<String>,
}

impl TraceSettings {
    pub fn resolve(env: impl Fn(&str) -> Option<String>, file: &Mcp) -> Self {
        let number = |name: &str| {
            env(name)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|v| *v > 0)
        };
        let payloads = env("MCPTOOLS_TRACE_PAYLOADS").and_then(|v| parse_bool_env(&v));
        let endpoint = env("MCPTOOLS_OTLP_ENDPOINT")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        Self {
            retention_days: number("MCPTOOLS_TRACE_RETENTION_DAYS")
                .or(file.trace_retention_days)
                .unwrap_or(DEFAULT_TRACE_RETENTION_DAYS),
            max_files: number("MCPTOOLS_TRACE_MAX_FILES")
                .or(file.trace_max_files)
                .unwrap_or(DEFAULT_TRACE_MAX_FILES) as usize,
            payloads: payloads.or(file.trace_payloads).unwrap_or(false),
            otlp_endpoint: endpoint.or_else(|| file.otlp_endpoint.clone()),
        }
    }

    pub fn max_age_ms(&self) -> u64 {
        self.retention_days.saturating_mul(86_400_000)
    }
}

pub fn mermaid_op_limit(env: impl Fn(&str) -> Option<String>, file: &Mcp) -> usize {
    env("MCPTOOLS_MERMAID_OP_LIMIT")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .or(file.mermaid_op_limit.map(|v| v as usize))
        .unwrap_or(crate::mermaid_tldraw::DEFAULT_OP_LIMIT)
}

pub const DEFAULT_EXECUTE_TIMEOUT_SECS: u64 = 600;
pub const DEFAULT_EXECUTE_MAX_TIMEOUT_SECS: u64 = 1800;

impl Mcp {
    pub fn execute_timeout(&self) -> u64 {
        self.execute_timeout_secs
            .unwrap_or(DEFAULT_EXECUTE_TIMEOUT_SECS)
    }

    pub fn execute_max_timeout(&self) -> u64 {
        self.execute_max_timeout_secs
            .unwrap_or(DEFAULT_EXECUTE_MAX_TIMEOUT_SECS)
    }

    /// Shared network timeout in seconds: the configured value, else the call site default.
    pub fn tool_timeout(configured: Option<u64>, default_secs: u64) -> u64 {
        configured.unwrap_or(default_secs)
    }

    pub fn with_fallback(self, file: Self) -> Self {
        Self {
            discovery: self.discovery.or(file.discovery),
            code_mode: self.code_mode.or(file.code_mode),
            execute_timeout_secs: self.execute_timeout_secs.or(file.execute_timeout_secs),
            execute_max_timeout_secs: self
                .execute_max_timeout_secs
                .or(file.execute_max_timeout_secs),
            tool_timeout_secs: self.tool_timeout_secs.or(file.tool_timeout_secs),
            execute_memory_mb: self.execute_memory_mb.or(file.execute_memory_mb),
            execute_output_kb: self.execute_output_kb.or(file.execute_output_kb),
            trace_retention_days: self.trace_retention_days.or(file.trace_retention_days),
            trace_max_files: self.trace_max_files.or(file.trace_max_files),
            trace_payloads: self.trace_payloads.or(file.trace_payloads),
            otlp_endpoint: self.otlp_endpoint.or(file.otlp_endpoint),
            jev_per_tool: self.jev_per_tool.or(file.jev_per_tool),
            mermaid_op_limit: self.mermaid_op_limit.or(file.mermaid_op_limit),
            deny_tools: if self.deny_tools.is_empty() {
                file.deny_tools
            } else {
                self.deny_tools
            },
            tool_classes: if self.tool_classes.is_empty() {
                file.tool_classes
            } else {
                self.tool_classes
            },
        }
    }

    pub(crate) fn effective_permission(
        &self,
        tool: &str,
        base: PermissionKind,
    ) -> Option<PermissionKind> {
        if self.deny_tools.iter().any(|denied| denied == tool) {
            return None;
        }
        Some(
            self.tool_classes
                .get(tool)
                .map_or(base, |forced| base.max(*forced)),
        )
    }

    pub fn needs_file(&self) -> bool {
        self.discovery.is_none()
            || self.code_mode.is_none()
            || self.execute_timeout_secs.is_none()
            || self.execute_max_timeout_secs.is_none()
            || self.tool_timeout_secs.is_none()
            || self.execute_memory_mb.is_none()
            || self.execute_output_kb.is_none()
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub verbose: Option<bool>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Diagram {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub share_seconds: Option<u64>,
    pub ttl_seconds: Option<u64>,
    pub idle_check_seconds: Option<u64>,
    pub idle_grace_seconds: Option<u64>,
}

impl Diagram {
    pub fn idle_seconds(environment: Option<&str>, file: Option<u64>, default: u64) -> u64 {
        match environment {
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0)
                .unwrap_or(default),
            None => file.unwrap_or(default),
        }
    }

    pub fn seconds(
        environment: Option<&str>,
        file: Option<u64>,
    ) -> Result<Option<u64>, std::num::ParseIntError> {
        environment
            .map(str::parse)
            .transpose()
            .map(|value| value.or(file))
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Md {
    pub timeout: Option<u64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Images {
    pub api: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub mainline: Option<String>,
    pub model: Option<String>,
    pub size: Option<String>,
    pub quality: Option<String>,
}

impl Images {
    pub fn with_fallback(mut self, fallback: Self) -> Self {
        self.api = self.api.or(fallback.api);
        self.api_key = self.api_key.or(fallback.api_key);
        self.base_url = self.base_url.or(fallback.base_url);
        self.mainline = self.mainline.or(fallback.mainline);
        self.model = self.model.or(fallback.model);
        self.size = self.size.or(fallback.size);
        self.quality = self.quality.or(fallback.quality);
        self
    }

    pub fn needs_file(&self) -> bool {
        let backend_missing = match self.api.as_deref() {
            Some("openai" | "gemini") => self.api_key.is_none() || self.base_url.is_none(),
            Some("chatgpt") => self.mainline.is_none(),
            None => return true,
            Some(_) => return false,
        };
        backend_missing || self.model.is_none() || self.size.is_none() || self.quality.is_none()
    }

    pub fn resolve(self, file: Self) -> Result<ResolvedImages, Error> {
        use crate::images::{
            CHAT_MAINLINE_DEFAULT, DEFAULT_BASE_URL, DEFAULT_MODEL, GEMINI_BASE_URL,
            GEMINI_DEFAULT_MODEL,
        };
        let values = self.with_fallback(file);
        let api = values.api.as_deref().unwrap_or("chatgpt");
        let backend = match api {
            "chatgpt" => ImageBackend::ChatGpt {
                mainline: values
                    .mainline
                    .unwrap_or_else(|| CHAT_MAINLINE_DEFAULT.into()),
            },
            "openai" => ImageBackend::OpenAi {
                api_key: values
                    .api_key
                    .filter(|key| !key.is_empty())
                    .ok_or_else(|| {
                        Error(
                            "Missing OpenAI API key. Set OPENAI_API_KEY or pass --api-key.".into(),
                        )
                    })?,
                base_url: values.base_url.unwrap_or_else(|| DEFAULT_BASE_URL.into()),
            },
            "gemini" => ImageBackend::Gemini {
                api_key: values
                    .api_key
                    .filter(|key| !key.trim().is_empty())
                    .ok_or_else(|| {
                        Error("Missing Gemini API key. Set GEMINI_API_KEY, GOOGLE_API_KEY, or [images].api_key.".into())
                    })?,
                base_url: values.base_url.unwrap_or_else(|| GEMINI_BASE_URL.into()),
            },
            _ => return Err(Error("images.api must be chatgpt, openai, or gemini".into())),
        };
        let default_model = if api == "gemini" {
            GEMINI_DEFAULT_MODEL
        } else {
            DEFAULT_MODEL
        };
        Ok(ResolvedImages {
            backend,
            model: values.model.unwrap_or_else(|| default_model.into()),
            size: values.size.unwrap_or_else(|| "auto".into()),
            quality: values.quality.unwrap_or_else(|| "auto".into()),
        })
    }
}

pub enum ImageBackend {
    ChatGpt { mainline: String },
    OpenAi { api_key: String, base_url: String },
    Gemini { api_key: String, base_url: String },
}

pub struct ResolvedImages {
    pub backend: ImageBackend,
    pub model: String,
    pub size: String,
    pub quality: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Jev {
    pub provider: Option<String>,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Linear {
    pub api_key: Option<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Atlassian {
    pub base_url: Option<String>,
    pub email: Option<String>,
    pub api_token: Option<String>,
    pub jira: Jira,
    pub confluence: Confluence,
    pub bitbucket: Bitbucket,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Jira {
    pub base_url: Option<String>,
    pub email: Option<String>,
    pub api_token: Option<String>,
    pub board_id: Option<u64>,
    pub query: Option<String>,
    pub issue_key: Option<String>,
    pub status_map: crate::atlassian::jira::status::StatusMap,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Confluence {
    pub base_url: Option<String>,
    pub email: Option<String>,
    pub api_token: Option<String>,
    pub query: Option<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bitbucket {
    pub base_url: Option<String>,
    pub username: Option<String>,
    pub app_password: Option<String>,
}

pub fn resolve<T>(
    service: Option<T>,
    shared: Option<T>,
    file_service: Option<T>,
    file_shared: Option<T>,
) -> Option<T> {
    service.or(shared).or(file_service).or(file_shared)
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub fn config_path(
    override_path: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    home: Option<&Path>,
    cwd: &Path,
) -> Result<PathBuf, Error> {
    optional_config_path(override_path, xdg_config_home, home, cwd).ok_or_else(|| {
        Error("Cannot resolve config path: set HOME, XDG_CONFIG_HOME or MCPTOOLS_CONFIG".into())
    })
}

pub fn optional_config_path(
    override_path: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    home: Option<&Path>,
    cwd: &Path,
) -> Option<PathBuf> {
    if let Some(path) = override_path.filter(|path| !path.is_empty()).map(Path::new) {
        return Some(if path.is_absolute() {
            path.to_owned()
        } else {
            cwd.join(path)
        });
    }
    let directory = xdg_config_home
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .map(Path::to_owned)
        .or_else(|| {
            home.filter(|path| !path.as_os_str().is_empty())
                .map(|home| home.join(".config"))
        })?;
    Some(directory.join("mcptools/config.toml"))
}

pub fn cache_path(config_path: &Path) -> Result<PathBuf, Error> {
    let path = config_path.with_file_name("upstreams.cache.json");
    if path == config_path {
        return Err(Error(
            "Config file cannot be named upstreams.cache.json".into(),
        ));
    }
    Ok(path)
}

pub fn parse(text: &str) -> Result<AppConfig, Error> {
    let config: AppConfig = toml::from_str(text).map_err(|error: toml::de::Error| {
        let offset = error.span().map_or(0, |span| span.start.min(text.len()));
        let prefix = text.get(..offset).unwrap_or(text);
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        let message = if error.message().starts_with("invalid type:") {
            error
                .message()
                .split_once(", expected ")
                .map_or("invalid field type".to_string(), |(_, expected)| {
                    format!("invalid field type; expected {expected}")
                })
        } else {
            error.message().to_string()
        };
        Error(format!("TOML at line {line}, column {column}: {message}"))
    })?;
    if config
        .atlassian
        .jira
        .status_map
        .iter()
        .any(|(project, statuses)| {
            project.trim().is_empty()
                || statuses.is_empty()
                || statuses.iter().any(|(status, normalized)| {
                    status.trim().is_empty() || normalized.trim().is_empty()
                })
        })
    {
        return Err(Error("invalid atlassian.jira.status_map".into()));
    }
    if config.http.allowed_hosts.iter().any(|host| {
        host.contains(['*', ','])
            || !reqwest::Url::parse(&format!("http://{host}/")).is_ok_and(|url| {
                url.host_str()
                    .is_some_and(|parsed| parsed.eq_ignore_ascii_case(host))
            })
    }) {
        return Err(Error(
            "invalid http.allowed_hosts: expected exact hosts without wildcards, schemes or ports"
                .into(),
        ));
    }
    if let Some(provider) = &config.jev.provider {
        crate::jev::parse_provider(provider).map_err(|error| Error(error.to_string()))?;
    }
    if config
        .images
        .api
        .as_deref()
        .is_some_and(|value| !matches!(value, "openai" | "chatgpt" | "gemini"))
    {
        return Err(Error(
            "images.api must be chatgpt, openai, or gemini".into(),
        ));
    }
    if config.images.size.as_deref().is_some_and(|value| {
        if config.images.api.as_deref() == Some("gemini") {
            let model = config
                .images
                .model
                .as_deref()
                .unwrap_or(crate::images::GEMINI_DEFAULT_MODEL);
            crate::images::GeminiImageConfig::new(model, value, "auto", None).is_err()
        } else {
            crate::images::validate_size(value).is_err()
        }
    }) {
        return Err(Error("invalid images.size".into()));
    }
    if config
        .images
        .quality
        .as_deref()
        .is_some_and(|value| crate::images::validate_quality(value).is_err())
    {
        return Err(Error("invalid images.quality".into()));
    }
    for (name, value, max) in [
        (
            "mcp.execute_timeout_secs",
            config.mcp.execute_timeout_secs,
            u64::MAX,
        ),
        (
            "mcp.execute_max_timeout_secs",
            config.mcp.execute_max_timeout_secs,
            u64::MAX,
        ),
        (
            "mcp.tool_timeout_secs",
            config.mcp.tool_timeout_secs,
            u64::MAX,
        ),
        (
            "mcp.execute_memory_mb",
            config.mcp.execute_memory_mb,
            (usize::MAX / (1024 * 1024)) as u64,
        ),
        (
            "mcp.trace_retention_days",
            config.mcp.trace_retention_days,
            u64::MAX / 86_400_000,
        ),
        (
            "mcp.trace_max_files",
            config.mcp.trace_max_files,
            usize::MAX as u64,
        ),
        (
            "mcp.mermaid_op_limit",
            config.mcp.mermaid_op_limit,
            usize::MAX as u64,
        ),
        (
            "mcp.execute_output_kb",
            config.mcp.execute_output_kb,
            (usize::MAX / 1024) as u64,
        ),
        (
            "diagram.idle_check_seconds",
            config.diagram.idle_check_seconds,
            u64::MAX,
        ),
        (
            "diagram.idle_grace_seconds",
            config.diagram.idle_grace_seconds,
            u64::MAX,
        ),
        ("md.timeout", config.md.timeout, u64::MAX),
    ] {
        if value.is_some_and(|value| value == 0 || value > max) {
            return Err(Error(format!("invalid {name}")));
        }
    }
    if config.mcp.otlp_endpoint.as_deref().is_some_and(|endpoint| {
        !reqwest::Url::parse(endpoint).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    }) {
        return Err(Error("invalid mcp.otlp_endpoint".into()));
    }
    if config
        .diagram
        .share_seconds
        .is_some_and(|value| !(60..=86400).contains(&value))
    {
        return Err(Error("invalid diagram.share_seconds".into()));
    }
    if config.diagram.port == Some(0) {
        return Err(Error("invalid diagram.port".into()));
    }
    if let Some(host) = config.diagram.host.as_deref() {
        let meta = crate::plan_store::PlanMeta {
            id: "config".into(),
            token: "0".repeat(32),
            rev: 1,
            png_rev: None,
        };
        crate::plan_store::plan_url(&meta, Some(host), None).map_err(Error)?;
    }
    gateway::validate_config(&config.gateway).map_err(|error| Error(error.to_string()))?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_timeout_parses_and_preserves_each_level() {
        let config = parse("[gateway]\ntimeout_secs = 120\n[[gateway.upstreams]]\nprefix = 'a'\ncommand = 'x'\ntimeout_secs = 600\n").unwrap();
        let value = toml::Value::try_from(&config).unwrap();
        assert_eq!(value["gateway"]["timeout_secs"].as_integer(), Some(120));
        assert_eq!(
            value["gateway"]["upstreams"][0]["timeout_secs"].as_integer(),
            Some(600)
        );
        for timeout in [1, 3600] {
            assert!(parse(&format!("[gateway]\ntimeout_secs = {timeout}")).is_ok());
            assert!(parse(&format!(
                "[[gateway.upstreams]]\nprefix = 'a'\ncommand = 'x'\ntimeout_secs = {timeout}"
            ))
            .is_ok());
        }
    }

    #[test]
    fn gateway_timeout_rejects_invalid_values_at_each_level() {
        for value in [
            "0",
            "3601",
            "-1",
            "1.5",
            "'secret-timeout'",
            "true",
            "[]",
            "9223372036854775807",
        ] {
            for section in [
                "[gateway]",
                "[[gateway.upstreams]]\nprefix = 'a'\ncommand = 'x'",
            ] {
                let error = parse(&format!("{section}\ntimeout_secs = {value}"))
                    .err()
                    .unwrap()
                    .to_string();
                assert!(
                    error.contains("timeout_secs") || error.contains("TOML at line"),
                    "{error}"
                );
                assert!(!error.contains("secret-timeout"), "{error}");
            }
        }
    }

    #[test]
    fn empty_file_and_section_layer_onto_defaults() {
        for text in ["", "[gateway]"] {
            assert!(parse(text).unwrap().gateway.upstreams.is_empty());
        }
        assert!(parse("{\"upstreams\": []}").is_err());
    }

    #[test]
    fn relative_xdg_and_empty_override_use_home() {
        assert_eq!(
            config_path(
                Some(OsStr::new("")),
                Some(OsStr::new("relative")),
                Some(Path::new("/home/test")),
                Path::new("/cwd")
            )
            .unwrap(),
            Path::new("/home/test/.config/mcptools/config.toml")
        );
        assert!(config_path(None, None, None, Path::new("/cwd")).is_err());
        assert_eq!(
            optional_config_path(None, None, None, Path::new("/cwd")),
            None
        );
    }

    #[test]
    fn type_errors_do_not_echo_secret_values() {
        let error =
            parse("[[gateway.upstreams]]\nprefix = 'a'\ncommand = 'x'\nargs = 'secret-value'\n")
                .err()
                .unwrap();
        assert!(!error.to_string().contains("secret-value"));
        assert!(error.to_string().contains("line 4"));
    }
}

#[cfg(test)]
mod atlassian_regressions {
    use super::*;

    #[test]
    fn file_only_and_service_over_shared() {
        let config = parse("[atlassian]\nbase_url = 'shared'\nemail = 'shared-email'\napi_token = 'shared-token'\n[atlassian.jira]\nbase_url = 'service'\nboard_id = 42\n").unwrap();
        let value = toml::Value::try_from(config).unwrap();
        assert_eq!(value["atlassian"]["base_url"].as_str(), Some("shared"));
        assert_eq!(
            value["atlassian"]["jira"]["base_url"].as_str(),
            Some("service")
        );
        assert_eq!(
            value["atlassian"]["jira"]["board_id"].as_integer(),
            Some(42)
        );
    }

    #[test]
    fn atlassian_validation_rejects_unknown_fields_without_leaking_secrets() {
        let error = parse("[atlassian.jira]\nunknown = 'secret-value'\n")
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("unknown"));
        assert!(!error.contains("secret-value"));
    }
    #[test]
    fn environment_precedes_file_and_service_precedes_shared() {
        assert_eq!(
            resolve(
                Some("service-env"),
                Some("shared-env"),
                Some("service-file"),
                Some("shared-file")
            ),
            Some("service-env")
        );
        assert_eq!(
            resolve(
                None,
                Some("shared-env"),
                Some("service-file"),
                Some("shared-file")
            ),
            Some("shared-env")
        );
        assert_eq!(
            resolve(None, None, Some("service-file"), Some("shared-file")),
            Some("service-file")
        );
        assert_eq!(
            resolve(None, None, None, Some("shared-file")),
            Some("shared-file")
        );
    }

    #[test]
    fn operation_defaults_are_parsed() {
        let config = parse("[atlassian.jira]\nquery = 'project = TEST'\nissue_key = 'TEST-1'\n[atlassian.confluence]\nquery = 'space = TEST'\n").unwrap();
        let value = toml::Value::try_from(config).unwrap();
        assert_eq!(
            value["atlassian"]["jira"]["query"].as_str(),
            Some("project = TEST")
        );
        assert_eq!(
            value["atlassian"]["jira"]["issue_key"].as_str(),
            Some("TEST-1")
        );
        assert_eq!(
            value["atlassian"]["confluence"]["query"].as_str(),
            Some("space = TEST")
        );
    }
}

#[cfg(test)]
mod linear_regressions {
    use super::*;

    #[test]
    fn linear_file_key_and_environment_precedence() {
        let config = parse("[linear]\napi_key = 'file-key'\n").unwrap();
        let value = toml::Value::try_from(config).unwrap();
        let key = value["linear"]["api_key"].as_str();
        assert_eq!(resolve(None, None, key, None), Some("file-key"));
        assert_eq!(resolve(Some("env-key"), None, key, None), Some("env-key"));
    }

    #[test]
    fn linear_invalid_fields_do_not_reveal_values() {
        for (text, expected) in [
            ("[linear]\nunknown = 'secret-value'\n", "unknown"),
            (
                "[linear]\napi_key = ['secret-value']\n",
                "expected a string",
            ),
        ] {
            let error = parse(text).err().unwrap().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("secret-value"));
        }
    }
}

#[cfg(test)]
mod jev_regressions {
    use super::*;

    #[test]
    fn file_values_and_environment_precedence() {
        let config = parse("[jev]\nprovider = 'opencode'\nendpoint = 'file-endpoint'\nmodel = 'file-model'\napi_key = 'file-key'\n").unwrap();
        let resolve = |env: &[(&str, &str)]| {
            crate::jev::gateway_config_with_file(
                |key| {
                    env.iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, value)| value.to_string())
                },
                &config.jev,
            )
            .unwrap()
            .unwrap()
        };
        let file = resolve(&[]);
        assert_eq!(
            (&*file.endpoint, &*file.model, file.api_key.expose()),
            ("file-endpoint", "file-model", "file-key")
        );
        let env = resolve(&[
            ("JEV_PROVIDER", "vercel"),
            ("JEV_ENDPOINT", "env-endpoint"),
            ("JEV_MODEL", "env-model"),
            ("JEV_API_KEY", "env-key"),
            ("AI_GATEWAY_API_KEY", "provider-key"),
        ]);
        assert_eq!(
            (&*env.endpoint, &*env.model, env.api_key.expose()),
            ("env-endpoint", "env-model", "env-key")
        );
        for (provider, variable) in [
            ("opencode", "OPENCODE_API_KEY"),
            ("openrouter", "OPENROUTER_API_KEY"),
            ("vercel", "AI_GATEWAY_API_KEY"),
            ("typesafe", "TYPESAFE_API_KEY"),
        ] {
            assert_eq!(
                resolve(&[("JEV_PROVIDER", provider), (variable, "provider-key")])
                    .api_key
                    .expose(),
                "provider-key"
            );
        }
        assert!(crate::jev::gateway_config_with_file(
            |_| None,
            &Jev {
                provider: None,
                ..config.jev.clone()
            }
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn invalid_jev_fields_and_provider_hide_values() {
        for text in [
            "[jev]\nunknown = 'secret-value'\n",
            "[jev]\napi_key = ['secret-value']\n",
            "[jev]\nprovider = 'secret-value'\n",
        ] {
            let error = parse(text).err().unwrap().to_string();
            assert!(!error.contains("secret-value"));
        }
    }
}

#[cfg(test)]
mod images_regressions {
    use super::*;

    #[test]
    fn image_values_choose_supplied_before_file() {
        let file = Images {
            model: Some("file".into()),
            ..Images::default()
        };
        assert_eq!(
            Images::default()
                .with_fallback(file.clone())
                .model
                .as_deref(),
            Some("file")
        );
        assert_eq!(
            Images {
                model: Some("env".into()),
                ..Images::default()
            }
            .with_fallback(file)
            .model
            .as_deref(),
            Some("env")
        );
        assert!(Images::default()
            .with_fallback(Images::default())
            .model
            .is_none());
    }

    #[test]
    fn image_defaults_and_sources_resolve_without_io() {
        let values = Images::default().resolve(Images::default()).unwrap();
        assert_eq!(values.model, crate::images::DEFAULT_MODEL);
        assert_eq!(values.size, "auto");
        assert_eq!(values.quality, "auto");
        assert!(
            matches!(values.backend, ImageBackend::ChatGpt { mainline } if mainline == crate::images::CHAT_MAINLINE_DEFAULT)
        );
        let supplied = Images {
            model: Some("flag".into()),
            ..Images::default()
        };
        let environment = Images {
            model: Some("env".into()),
            quality: Some("high".into()),
            ..Images::default()
        };
        let file = Images {
            model: Some("file".into()),
            quality: Some("low".into()),
            size: Some("1024x1024".into()),
            ..Images::default()
        };
        let values = supplied.with_fallback(environment).resolve(file).unwrap();
        assert_eq!(values.model, "flag");
        assert_eq!(values.quality, "high");
        assert_eq!(values.size, "1024x1024");
        let values = Images {
            api: Some("openai".into()),
            api_key: Some("key".into()),
            ..Images::default()
        }
        .resolve(Images::default())
        .unwrap();
        assert!(
            matches!(values.backend, ImageBackend::OpenAi { base_url, .. } if base_url == crate::images::DEFAULT_BASE_URL)
        );
    }

    #[test]
    fn image_file_reads_require_missing_active_settings() {
        let common = Images {
            model: Some("model".into()),
            size: Some("auto".into()),
            quality: Some("auto".into()),
            ..Images::default()
        };
        let chatgpt = Images {
            api: Some("chatgpt".into()),
            mainline: Some("mainline".into()),
            ..common.clone()
        };
        assert!(!chatgpt.needs_file());
        let openai = Images {
            api: Some("openai".into()),
            api_key: Some("key".into()),
            base_url: Some("url".into()),
            ..common
        };
        assert!(!openai.needs_file());
        assert!(Images {
            quality: None,
            ..chatgpt
        }
        .needs_file());
        assert!(Images {
            api_key: None,
            ..openai
        }
        .needs_file());
        assert!(Images::default().needs_file());
    }

    #[test]
    fn image_auth_refresh_writes_back_to_source() {
        use crate::images::auth_source_dir;
        use std::path::Path;
        let own = Path::new("/custom");
        let legacy = Path::new("/home/test/.config/llm-stream");
        assert_eq!(auth_source_dir(own, Some(legacy), true), own);
        assert_eq!(auth_source_dir(own, Some(legacy), false), legacy);
        assert_eq!(auth_source_dir(own, None, false), own);
        assert_eq!(auth_source_dir(own, None, true), own);
    }

    #[test]
    fn image_auth_directory_precedence() {
        use std::path::{Path, PathBuf};
        let resolve = |explicit, environment, config, home| {
            crate::images::resolve_config_dir(explicit, environment, config, home)
        };
        let home = Some(Path::new("/home/test"));
        let config = Some(Path::new("/custom/config.toml"));
        assert_eq!(
            resolve(Some("~/explicit"), Some("/env"), config, home),
            (PathBuf::from("/home/test/explicit"), None)
        );
        assert_eq!(
            resolve(Some(""), Some("/env"), config, home),
            (PathBuf::from("/env"), None)
        );
        assert_eq!(
            resolve(None, Some("/env"), config, home),
            (PathBuf::from("/env"), None)
        );
        assert_eq!(
            resolve(Some(""), Some(""), config, home),
            (
                PathBuf::from("/custom"),
                Some(PathBuf::from("/home/test/.config/llm-stream"))
            )
        );
        assert_eq!(
            resolve(None, None, config, home),
            (
                PathBuf::from("/custom"),
                Some(PathBuf::from("/home/test/.config/llm-stream"))
            )
        );
        assert_eq!(
            resolve(None, None, None, home),
            (PathBuf::from("/home/test/.config/llm-stream"), None)
        );
    }

    #[test]
    fn image_file_defaults_and_invalid_values() {
        let config = parse("[images]\napi = 'openai'\napi_key = 'file-key'\nmodel = 'file-model'\nsize = '1024x1024'\nquality = 'high'\nbase_url = 'https://example.test'\nmainline = 'mainline'\n").unwrap();
        let value = toml::Value::try_from(config).unwrap();
        assert_eq!(value["images"]["model"].as_str(), Some("file-model"));
        for field in ["size", "quality", "api"] {
            let error = parse(&format!("[images]\n{field} = 'secret-value'\n"))
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains(field));
            assert!(!error.contains("secret-value"));
        }
    }
}

#[cfg(test)]
mod runtime_config_regressions {
    use super::*;

    #[test]
    fn runtime_sections_round_trip() {
        let config = parse("[mcp]\ndiscovery = true\ncode_mode = false\nexecute_timeout_secs = 9\nexecute_memory_mb = 32\nexecute_output_kb = 8\n[general]\nverbose = true\n[diagram]\nhost = '127.0.0.1'\nport = 5199\nshare_seconds = 600\nttl_seconds = 3600\nidle_check_seconds = 60\nidle_grace_seconds = 120\n[md]\ntimeout = 15\n").unwrap();
        let value = toml::Value::try_from(config).unwrap();
        assert_eq!(value["mcp"]["discovery"].as_bool(), Some(true));
        assert_eq!(value["mcp"]["code_mode"].as_bool(), Some(false));
        assert_eq!(value["mcp"]["execute_timeout_secs"].as_integer(), Some(9));
        assert_eq!(value["mcp"]["execute_memory_mb"].as_integer(), Some(32));
        assert_eq!(value["mcp"]["execute_output_kb"].as_integer(), Some(8));
        assert_eq!(value["general"]["verbose"].as_bool(), Some(true));
        assert_eq!(value["diagram"]["host"].as_str(), Some("127.0.0.1"));
        for (key, expected) in [
            ("port", 5199),
            ("share_seconds", 600),
            ("ttl_seconds", 3600),
            ("idle_check_seconds", 60),
            ("idle_grace_seconds", 120),
        ] {
            assert_eq!(value["diagram"][key].as_integer(), Some(expected));
        }
        assert_eq!(value["md"]["timeout"].as_integer(), Some(15));
    }

    #[test]
    fn tool_timeout_parses_merges_and_defaults() {
        let file = parse("[mcp]\ntool_timeout_secs = 12").unwrap().mcp;
        assert_eq!(file.tool_timeout_secs, Some(12));
        let supplied = Mcp {
            tool_timeout_secs: Some(4),
            ..Mcp::default()
        };
        assert_eq!(
            supplied.with_fallback(file.clone()).tool_timeout_secs,
            Some(4)
        );
        assert_eq!(
            Mcp::default().with_fallback(file).tool_timeout_secs,
            Some(12)
        );
        assert!(Mcp::default().needs_file());
        assert_eq!(Mcp::tool_timeout(None, 10), 10);
        assert_eq!(Mcp::tool_timeout(Some(7), 10), 7);
    }

    #[test]
    fn execute_timeout_defaults_to_six_hundred_seconds() {
        assert_eq!(DEFAULT_EXECUTE_TIMEOUT_SECS, 600);
        assert_eq!(Mcp::default().execute_timeout(), 600);
    }

    #[test]
    fn execute_max_timeout_parses_and_defaults() {
        let parsed = parse("[mcp]\nexecute_max_timeout_secs = 90").unwrap();
        assert_eq!(parsed.mcp.execute_max_timeout(), 90);
        assert_eq!(
            Mcp::default().execute_max_timeout(),
            DEFAULT_EXECUTE_MAX_TIMEOUT_SECS
        );
        assert!(parse("[mcp]\nexecute_max_timeout_secs = 0").is_err());
    }

    #[test]
    fn execute_timeout_file_overrides_default_and_supplied_overrides_file() {
        let file = Mcp {
            execute_timeout_secs: Some(9),
            ..Default::default()
        };
        let supplied = Mcp {
            execute_timeout_secs: Some(4),
            ..Default::default()
        };
        assert_eq!(
            Mcp::default().with_fallback(file.clone()).execute_timeout(),
            9
        );
        assert_eq!(supplied.with_fallback(file).execute_timeout(), 4);
    }

    #[test]
    fn mcp_file_environment_and_flag_precedence() {
        let parsed = parse("[mcp]\ndiscovery = true\ncode_mode = true\nexecute_timeout_secs = 9\nexecute_memory_mb = 32\nexecute_output_kb = 8").unwrap();
        let resolved = Mcp {
            discovery: Some(false),
            execute_output_kb: Some(2),
            ..Mcp::default()
        }
        .with_fallback(parsed.mcp.clone());
        assert_eq!(resolved.discovery, Some(false));
        assert_eq!(resolved.code_mode, Some(true));
        assert_eq!(resolved.execute_output_kb, Some(2));
        let file = toml::Value::try_from(parsed).unwrap();
        for key in ["discovery", "code_mode"] {
            let value = file["mcp"][key].as_bool();
            assert_eq!(resolve(None, None, value, None), Some(true));
            assert_eq!(resolve(None, Some(false), value, None), Some(false));
            assert_eq!(resolve(Some(true), Some(false), value, None), Some(true));
        }
        for key in [
            "execute_timeout_secs",
            "execute_memory_mb",
            "execute_output_kb",
        ] {
            let value = file["mcp"][key].as_integer();
            assert!(resolve(None, None, value, None).is_some());
            assert_eq!(resolve(None, Some(2), value, None), Some(2));
            assert_eq!(resolve(Some(3), Some(2), value, None), Some(3));
        }
    }

    fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn mermaid_op_limit_file_key_and_environment_precedence() {
        let file = parse("[mcp]\nmermaid_op_limit = 40").unwrap().mcp;
        assert_eq!(file.mermaid_op_limit, Some(40));
        assert_eq!(mermaid_op_limit(env_of(&[]), &Mcp::default()), 200);
        assert_eq!(mermaid_op_limit(env_of(&[]), &file), 40);
        assert_eq!(
            mermaid_op_limit(env_of(&[("MCPTOOLS_MERMAID_OP_LIMIT", "15")]), &file),
            15
        );
        assert_eq!(
            mermaid_op_limit(env_of(&[("MCPTOOLS_MERMAID_OP_LIMIT", "0")]), &file),
            40
        );
        assert_eq!(
            mermaid_op_limit(
                env_of(&[("MCPTOOLS_MERMAID_OP_LIMIT", "x")]),
                &Mcp::default()
            ),
            200
        );
        assert!(parse("[mcp]\nmermaid_op_limit = 0").is_err());
        assert!(parse("[mcp]\nmermaid_op_limit = 'x'").is_err());
        let merged = Mcp {
            mermaid_op_limit: Some(5),
            ..Mcp::default()
        }
        .with_fallback(file);
        assert_eq!(merged.mermaid_op_limit, Some(5));
    }

    #[test]
    fn trace_settings_default_to_bounded_metadata_only() {
        let settings = TraceSettings::resolve(env_of(&[]), &Mcp::default());
        assert_eq!(settings.retention_days, 7);
        assert_eq!(settings.max_files, 500);
        assert!(!settings.payloads);
        assert_eq!(settings.otlp_endpoint, None);
        assert_eq!(settings.max_age_ms(), 7 * 86_400_000);
    }

    #[test]
    fn trace_settings_environment_overrides_file() {
        let file = parse("[mcp]\ntrace_retention_days = 3\ntrace_max_files = 9\ntrace_payloads = true\notlp_endpoint = 'http://file:4318'\n").unwrap().mcp;
        let from_file = TraceSettings::resolve(env_of(&[]), &file);
        assert_eq!(
            (
                from_file.retention_days,
                from_file.max_files,
                from_file.payloads
            ),
            (3, 9, true)
        );
        assert_eq!(from_file.otlp_endpoint.as_deref(), Some("http://file:4318"));
        let from_env = TraceSettings::resolve(
            env_of(&[
                ("MCPTOOLS_TRACE_RETENTION_DAYS", "1"),
                ("MCPTOOLS_TRACE_MAX_FILES", "2"),
                ("MCPTOOLS_TRACE_PAYLOADS", "false"),
                ("MCPTOOLS_OTLP_ENDPOINT", "http://env:4318"),
            ]),
            &file,
        );
        assert_eq!(
            (
                from_env.retention_days,
                from_env.max_files,
                from_env.payloads
            ),
            (1, 2, false)
        );
        assert_eq!(from_env.otlp_endpoint.as_deref(), Some("http://env:4318"));
        let ignored = TraceSettings::resolve(
            env_of(&[
                ("MCPTOOLS_TRACE_RETENTION_DAYS", "0"),
                ("MCPTOOLS_TRACE_MAX_FILES", "x"),
                ("MCPTOOLS_TRACE_PAYLOADS", "maybe"),
                ("MCPTOOLS_OTLP_ENDPOINT", ""),
            ]),
            &Mcp::default(),
        );
        assert_eq!((ignored.retention_days, ignored.max_files), (7, 500));
        assert!(!ignored.payloads);
        assert_eq!(ignored.otlp_endpoint, None);
    }

    #[test]
    fn trace_config_keys_reject_invalid_values() {
        for text in [
            "[mcp]\ntrace_retention_days = 0",
            "[mcp]\ntrace_max_files = 0",
            "[mcp]\ntrace_payloads = 'yes'",
            "[mcp]\notlp_endpoint = 'not a url'",
            "[mcp]\notlp_endpoint = 'ftp://h'",
        ] {
            assert!(parse(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn diagram_seconds_keep_environment_semantics() {
        assert_eq!(Diagram::idle_seconds(None, Some(5), 60), 5);
        assert_eq!(Diagram::idle_seconds(Some("7"), Some(5), 60), 7);
        assert_eq!(Diagram::idle_seconds(Some("0"), Some(5), 60), 60);
        assert_eq!(Diagram::idle_seconds(Some("invalid"), Some(5), 60), 60);
        assert_eq!(Diagram::seconds(None, Some(0)).unwrap(), Some(0));
        assert_eq!(Diagram::seconds(Some("20"), Some(5)).unwrap(), Some(20));
        assert!(Diagram::seconds(Some("invalid"), Some(5)).is_err());
    }

    #[test]
    fn http_allowed_hosts_file_and_empty_defaults() {
        let config = parse("[http]\nallowed_hosts = ['EXAMPLE.com', 'files.slack.com']").unwrap();
        assert_eq!(
            config.http.allowed_hosts(None),
            "EXAMPLE.com,files.slack.com"
        );
        assert_eq!(config.http.allowed_hosts(Some("other.com")), "other.com");
        assert_eq!(config.http.allowed_hosts(Some("")), "");
        let value = toml::Value::try_from(config).unwrap();
        assert_eq!(
            value["http"]["allowed_hosts"][0].as_str(),
            Some("EXAMPLE.com")
        );
        for text in ["", "[http]", "[http]\nallowed_hosts = []"] {
            assert_eq!(parse(text).unwrap().http.allowed_hosts(None), "");
        }
    }

    #[test]
    fn http_allowed_hosts_reject_invalid_entries_and_unknown_keys() {
        for host in [
            "",
            " ",
            "*.com",
            "https://example.com",
            "example.com:443",
            "example.com/path",
            "example.com,other.com",
            "user@example.com",
        ] {
            assert!(
                parse(&format!("[http]\nallowed_hosts = ['{host}']")).is_err(),
                "accepted {host}"
            );
        }
        for text in [
            "http_allowed_hosts = ['example.com']",
            "[mcp]\nhttp_allowed_hosts = ['example.com']",
            "[http]\nunknown = ['example.com']",
            "[http]\nallowed_hosts = 'example.com'",
            "[general]\nhttp_allowed_hosts = ['example.com']",
        ] {
            assert!(parse(text).is_err());
        }
    }

    #[test]
    fn jev_per_tool_flag_parses_and_rejects_invalid_values() {
        let enabled = parse("[mcp]\njev_per_tool = true").unwrap();
        let value = toml::Value::try_from(&enabled).unwrap();
        assert_eq!(value["mcp"]["jev_per_tool"].as_bool(), Some(true));
        let disabled = parse("[mcp]\njev_per_tool = false").unwrap();
        let value = toml::Value::try_from(&disabled).unwrap();
        assert_eq!(value["mcp"]["jev_per_tool"].as_bool(), Some(false));
        assert_eq!(
            Mcp::default()
                .with_fallback(enabled.mcp.clone())
                .jev_per_tool,
            Some(true)
        );
        assert_eq!(
            Mcp {
                jev_per_tool: Some(false),
                ..Mcp::default()
            }
            .with_fallback(enabled.mcp)
            .jev_per_tool,
            Some(false)
        );
        assert!(parse("[mcp]\njev_per_tool = 'yes'").is_err());
    }

    #[test]
    fn runtime_sections_reject_invalid_fields() {
        for text in [
            "[mcp]\nunknown = true",
            "[mcp]\ndiscovery = 'yes'",
            "[mcp]\nexecute_timeout_secs = 0",
            "[mcp]\ntool_timeout_secs = 0",
            "[mcp]\nexecute_memory_mb = 0",
            "[mcp]\nexecute_output_kb = 0",
            "[general]\nverbose = 1",
            "[diagram]\nport = 65536",
            "[diagram]\nshare_seconds = 59",
            "[md]\ntimeout = '30'",
        ] {
            assert!(parse(text).is_err(), "accepted {text}");
        }
    }
}

#[cfg(test)]
mod jira_status_config_tests {
    use super::parse;

    #[test]
    fn status_map_parses_and_rejects_empty_keys_and_values() {
        let config =
            parse("[atlassian.jira.status_map.ENG]\nReview = 'in_progress'\nShipped = 'done'\n")
                .unwrap();
        assert_eq!(
            config.atlassian.jira.status_map["ENG"]["Review"],
            "in_progress"
        );
        for config in [
            "[atlassian.jira.status_map.ENG]\nReview = ''",
            "[atlassian.jira.status_map.ENG]\n'' = 'done'",
            "[atlassian.jira.status_map.'']\nReview = 'done'",
            "[atlassian.jira.status_map.ENG]\nReview = 1",
            "[atlassian.jira.status_map.ENG]",
        ] {
            assert!(parse(config).is_err());
        }
    }
}
