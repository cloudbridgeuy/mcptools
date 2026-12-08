use super::JsonRpcError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[schemars(inline)]
pub struct FoundTool {
    pub name: String,
    pub domain: String,
    pub score: f64,
    pub declaration: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum Backend {
    Jev,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum FallbackReason {
    Unreachable,
    HttpStatus,
    InvalidResponse,
    InvalidConfig,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
pub struct FoundTools {
    pub none: f64,
    pub tools: Vec<FoundTool>,
    pub backend: Backend,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<FallbackReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_detail: Option<String>,
    pub usage: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
pub struct ListedTool {
    pub name: String,
    pub domain: String,
    pub declaration: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FindToolsOutput {
    Rank {
        none: f64,
        tools: Vec<FoundTool>,
        backend: Backend,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback: Option<FallbackReason>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback_detail: Option<String>,
        usage: String,
        #[schemars(skip)]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notices: Vec<String>,
    },
    Domain {
        domain: String,
        tools: Vec<ListedTool>,
        usage: String,
    },
    Names {
        names: BTreeMap<String, String>,
    },
    Domains {
        domains: Vec<String>,
        #[schemars(skip)]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notices: Vec<String>,
    },
}

enum Selector {
    ListDomains,
    Domain(String),
    Names(String),
    Task { task: String, k: Option<usize> },
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("set exactly one of task, domain, listDomains")]
    SetExactlyOne,
    #[error("domain is empty")]
    DomainEmpty,
    #[error("unknown domain '{0}'; valid domains: {1}")]
    UnknownDomain(String, String),
    #[error("k is only valid with task")]
    KOnlyForTask,
    #[error("namesOnly is only valid with domain")]
    NamesOnlyForDomain,
    #[error(transparent)]
    Rank(#[from] mcptools_core::find_tools::FindToolsError),
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct FindToolsArgs {
    #[schemars(description = "Task in plain words")]
    pub task: Option<String>,
    #[schemars(description = "Maximum tools (default 3)")]
    pub k: Option<usize>,
    #[schemars(description = "Name prefix; lists all its tools, unranked")]
    pub domain: Option<String>,
    #[serde(rename = "listDomains")]
    #[schemars(description = "List the domain prefixes")]
    pub list_domains: Option<bool>,
    #[serde(rename = "namesOnly")]
    #[schemars(description = "With domain: names and summaries only")]
    pub names_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
struct HttpFailure {
    status: u16,
    body: String,
}

fn fallback_detail(reason: FallbackReason, http: Option<&HttpFailure>) -> String {
    let reason = match reason {
        FallbackReason::Unreachable => "unreachable",
        FallbackReason::HttpStatus => "http_status",
        FallbackReason::InvalidResponse => "invalid_response",
        FallbackReason::InvalidConfig => "invalid_config",
    };
    match http {
        Some(HttpFailure { status, body }) if body.is_empty() => {
            format!("Jev ranking failed ({reason}, HTTP {status}); used local ranker")
        }
        Some(HttpFailure { status, body }) => {
            format!("Jev ranking failed ({reason}, HTTP {status}: {body}); used local ranker")
        }
        None => format!("Jev ranking failed ({reason}); used local ranker"),
    }
}

fn attach_schemas(
    ranking: mcptools_core::find_tools::Ranking,
    backend: Backend,
    fallback: Option<(FallbackReason, Option<HttpFailure>)>,
) -> FoundTools {
    let registered = super::registered_tools();
    let tools: Vec<FoundTool> = ranking
        .tools
        .into_iter()
        .filter_map(|r| {
            registered
                .iter()
                .find(|t| t.name == r.name)
                .map(|t| FoundTool {
                    name: r.name,
                    domain: r.domain,
                    score: r.score,
                    declaration: super::declaration(t),
                })
        })
        .collect();
    FoundTools {
        none: ranking.none,
        tools,
        backend,
        fallback: fallback.as_ref().map(|(reason, _)| *reason),
        fallback_detail: fallback
            .as_ref()
            .map(|(reason, http)| fallback_detail(*reason, http.as_ref())),
        usage: mcptools_core::find_tools::USAGE.to_string(),
    }
}

pub async fn find_tools_with(
    config: Result<Option<mcptools_core::jev::GatewayConfig>, mcptools_core::jev::ConfigError>,
    task: &str,
    k: usize,
) -> Result<FoundTools, mcptools_core::find_tools::FindToolsError> {
    find_tools_with_catalog(config, task, k, false, super::tool_catalog()).await
}

async fn find_tools_with_verbose(
    config: Result<Option<mcptools_core::jev::GatewayConfig>, mcptools_core::jev::ConfigError>,
    task: &str,
    k: usize,
    verbose: bool,
    mode: mcptools_core::jev::RankingMode,
) -> Result<FoundTools, mcptools_core::find_tools::FindToolsError> {
    find_tools_with_catalog_and_mode(config, task, k, verbose, super::tool_catalog(), mode).await
}

async fn find_tools_with_catalog(
    config: Result<Option<mcptools_core::jev::GatewayConfig>, mcptools_core::jev::ConfigError>,
    task: &str,
    k: usize,
    verbose: bool,
    catalog: Vec<mcptools_core::catalog::CatalogEntry>,
) -> Result<FoundTools, mcptools_core::find_tools::FindToolsError> {
    find_tools_with_catalog_and_mode(
        config,
        task,
        k,
        verbose,
        catalog,
        mcptools_core::jev::RankingMode::Choice,
    )
    .await
}

async fn find_tools_with_catalog_and_mode(
    config: Result<Option<mcptools_core::jev::GatewayConfig>, mcptools_core::jev::ConfigError>,
    task: &str,
    k: usize,
    _verbose: bool,
    catalog: Vec<mcptools_core::catalog::CatalogEntry>,
    mode: mcptools_core::jev::RankingMode,
) -> Result<FoundTools, mcptools_core::find_tools::FindToolsError> {
    let local = mcptools_core::find_tools::rank_tools(task, &catalog, k)?;
    let fall_back = |reason, http| {
        Ok(attach_schemas(
            local.clone(),
            Backend::Local,
            Some((reason, http)),
        ))
    };
    match config {
        Ok(Some(cfg)) => {
            let bodies =
                mcptools_core::jev::build_requests_for_mode(task, &catalog, &cfg.model, mode);
            match crate::jev::classify_all(&cfg, &bodies).await {
                Ok(texts) => {
                    let parsed: Result<Vec<_>, _> = texts
                        .iter()
                        .map(|t| mcptools_core::jev::parse_ranking_for_mode(t, &catalog, mode))
                        .collect();
                    match parsed {
                        Ok(rankings) => {
                            let merged = mcptools_core::jev::merge_rankings(rankings);
                            let sel = mcptools_core::jev::select_for_mode(merged, k, mode);
                            Ok(attach_schemas(sel, Backend::Jev, None))
                        }
                        Err(_) => fall_back(FallbackReason::InvalidResponse, None),
                    }
                }
                Err(crate::jev::JevError::Unreachable) => {
                    fall_back(FallbackReason::Unreachable, None)
                }
                Err(crate::jev::JevError::HttpStatus { status, body }) => fall_back(
                    FallbackReason::HttpStatus,
                    Some(HttpFailure { status, body }),
                ),
            }
        }
        Ok(None) => Ok(attach_schemas(local, Backend::Local, None)),
        Err(mcptools_core::jev::ConfigError::UnknownProvider)
        | Err(mcptools_core::jev::ConfigError::MissingKey) => Ok(attach_schemas(
            local,
            Backend::Local,
            Some((FallbackReason::InvalidConfig, None)),
        )),
    }
}

pub async fn find_tools(
    task: &str,
    k: usize,
) -> Result<FoundTools, mcptools_core::find_tools::FindToolsError> {
    find_tools_with_catalog_and_mode(
        crate::jev::gateway_config(),
        task,
        k,
        false,
        super::tool_catalog(),
        crate::jev::ranking_mode(),
    )
    .await
}

fn list_domain_names() -> Vec<String> {
    let mut ds: Vec<String> = super::tool_catalog()
        .into_iter()
        .map(|e| e.domain)
        .collect();
    ds.sort();
    ds.dedup();
    ds
}

fn list_domain(domain: &str) -> Vec<ListedTool> {
    let reg = super::registered_tools();
    reg.iter()
        .filter(|t| t.name.split_once('_').map(|(p, _)| p).unwrap_or(&t.name) == domain)
        .map(|t| ListedTool {
            name: t.name.clone(),
            domain: domain.to_string(),
            declaration: super::declaration(t),
        })
        .collect()
}

fn list_names(domain: &str) -> BTreeMap<String, String> {
    super::tool_catalog()
        .into_iter()
        .filter(|entry| entry.domain == domain)
        .map(|entry| {
            let summary = mcptools_core::catalog::one_line_summary(&entry.summary).to_string();
            (entry.name, summary)
        })
        .collect()
}

fn usage_for(code_mode: bool) -> String {
    if code_mode {
        mcptools_core::find_tools::CODE_MODE_USAGE.to_string()
    } else {
        mcptools_core::find_tools::USAGE.to_string()
    }
}

fn decide(args: FindToolsArgs, known_domains: &[String]) -> Result<Selector, QueryError> {
    let task = args.task.as_deref().map(str::trim);
    let domain = args.domain.as_deref().map(str::trim);
    let list = args.list_domains == Some(true);
    let task_p = task.is_some_and(|t| !t.is_empty());
    let domain_p = domain.is_some_and(|d| !d.is_empty());
    let list_p = list;
    let count = (task_p as u8) + (domain_p as u8) + (list_p as u8);
    if args.k.is_some() && !task_p {
        return Err(QueryError::KOnlyForTask);
    }
    let names_only = args.names_only == Some(true);
    if names_only && args.domain.is_none() {
        return Err(QueryError::NamesOnlyForDomain);
    }
    if count != 1 {
        if domain.is_some_and(|d| d.is_empty()) && !task_p && !list_p {
            return Err(QueryError::DomainEmpty);
        }
        if task.is_some_and(|t| t.is_empty()) && !domain_p && !list_p {
            return Err(mcptools_core::find_tools::FindToolsError::EmptyTask.into());
        }
        return Err(QueryError::SetExactlyOne);
    }
    if list {
        return Ok(Selector::ListDomains);
    }
    if let Some(d) = domain.filter(|&d| !d.is_empty()) {
        let d = d.to_string();
        if !known_domains.contains(&d) {
            return Err(QueryError::UnknownDomain(d, known_domains.join(", ")));
        }
        return Ok(if names_only {
            Selector::Names(d)
        } else {
            Selector::Domain(d)
        });
    }
    let t = task.unwrap().to_string();
    let k = args.k;
    Ok(Selector::Task { task: t, k })
}

pub async fn query(args: FindToolsArgs, code_mode: bool) -> Result<FindToolsOutput, QueryError> {
    query_with_verbose(args, code_mode, false).await
}

async fn query_with_verbose(
    args: FindToolsArgs,
    code_mode: bool,
    verbose: bool,
) -> Result<FindToolsOutput, QueryError> {
    query_with(
        args,
        code_mode,
        verbose,
        crate::gateway::auth_notices().await,
    )
    .await
}

async fn query_with(
    args: FindToolsArgs,
    code_mode: bool,
    verbose: bool,
    notices: Vec<String>,
) -> Result<FindToolsOutput, QueryError> {
    let domains = list_domain_names();
    let sel = decide(args, &domains).map_err(|error| match error {
        QueryError::UnknownDomain(domain, valid) if !notices.is_empty() => {
            QueryError::UnknownDomain(domain, format!("{valid}; {}", notices.join(" ")))
        }
        other => other,
    })?;
    match sel {
        Selector::ListDomains => Ok(FindToolsOutput::Domains { domains, notices }),
        Selector::Names(d) => Ok(FindToolsOutput::Names {
            names: list_names(&d),
        }),
        Selector::Domain(d) => {
            let tools = list_domain(&d);
            let usage = usage_for(code_mode);
            Ok(FindToolsOutput::Domain {
                domain: d,
                tools,
                usage,
            })
        }
        Selector::Task { task, k } => {
            let k = k.unwrap_or(mcptools_core::find_tools::DEFAULT_K);
            let inner = find_tools_with_verbose(
                crate::jev::gateway_config(),
                &task,
                k,
                verbose,
                crate::jev::ranking_mode(),
            )
            .await?;
            let usage = usage_for(code_mode);
            Ok(FindToolsOutput::Rank {
                none: inner.none,
                tools: inner.tools,
                backend: inner.backend,
                fallback: inner.fallback,
                fallback_detail: inner.fallback_detail,
                usage,
                notices,
            })
        }
    }
}

pub async fn handle_find_tools(
    arguments: Option<serde_json::Value>,
    global: &crate::Global,
    flags: super::ServeFlags,
) -> Result<serde_json::Value, JsonRpcError> {
    let args: FindToolsArgs = serde_json::from_value(arguments.unwrap_or(serde_json::Value::Null))
        .map_err(|e| JsonRpcError {
            code: -32602,
            message: format!("Invalid arguments: {e}"),
            data: None,
        })?;
    let result = query_with_verbose(args, flags.code_mode, global.verbose)
        .await
        .map_err(|e| JsonRpcError {
            code: -32602,
            message: e.to_string(),
            data: None,
        })?;
    if let FindToolsOutput::Rank {
        fallback_detail: Some(detail),
        ..
    } = &result
    {
        if global.verbose {
            eprintln!("find_tools: {detail}");
        }
    }
    super::to_dual_result(result)
}

#[cfg(test)]
pub(crate) fn isolate_jev_env() {
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("JEV_")) {
            std::env::remove_var(key);
        }
    }
    for key in [
        "MCPTOOLS_JEV_PER_TOOL",
        "OPENCODE_API_KEY",
        "OPENROUTER_API_KEY",
        "AI_GATEWAY_API_KEY",
        "TYPESAFE_API_KEY",
    ] {
        std::env::remove_var(key);
    }
    std::env::set_var("MCPTOOLS_CONFIG", "/dev/null");
}

#[cfg(test)]
mod find_tools_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn parse_golden() -> Vec<(String, Option<Vec<String>>, String)> {
        let content = include_str!("fixtures/golden-queries.tsv");
        let mut rows = vec![];
        for (i, line) in content.lines().enumerate() {
            if i == 0 || line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() != 3 {
                continue;
            }
            let task = parts[0].to_string();
            let expected = if parts[1] == "NONE" {
                None
            } else {
                Some(parts[1].split(',').map(|s| s.trim().to_string()).collect())
            };
            let kind = parts[2].to_string();
            rows.push((task, expected, kind));
        }
        rows
    }

    #[tokio::test]
    async fn find_tools_attaches_declaration() {
        isolate_jev_env();
        let result = find_tools("close GUZ-22", 5).await.unwrap();
        let registered = super::super::registered_tools();
        for found in &result.tools {
            let reg = registered.iter().find(|t| t.name == found.name).unwrap();
            assert_eq!(found.declaration, super::super::declaration(reg));
        }
        assert_eq!(result.usage, mcptools_core::find_tools::USAGE);
    }

    #[tokio::test]
    async fn golden_recall_at_5_meets_threshold() {
        isolate_jev_env();
        let rows = parse_golden();
        let in_scope: Vec<_> = rows.iter().filter(|(_, _, k)| k == "in_scope").collect();
        let mut hits = 0;
        for (task, expected, _) in &in_scope {
            if let Some(exps) = expected {
                let res = find_tools(task, 5).await.unwrap();
                let names: Vec<_> = res.tools.iter().map(|t| t.name.as_str()).collect();
                if exps.iter().any(|e| names.contains(&e.as_str())) {
                    hits += 1;
                }
            }
        }
        let recall = hits as f64 / in_scope.len() as f64;
        assert!(recall >= 0.85, "recall@5 = {}", recall);
    }

    #[tokio::test]
    async fn required_rows_each_pass() {
        isolate_jev_env();
        let rows = parse_golden();
        let required: Vec<_> = rows.iter().filter(|(_, _, k)| k == "required").collect();
        let mut none_scores = vec![];
        let mut failing = vec![];
        for (task, expected, _) in &required {
            let res = find_tools(task, 5).await.unwrap();
            let names: Vec<_> = res.tools.iter().map(|t| t.name.as_str()).collect();
            if let Some(exps) = expected {
                let top1_ok = names.first().is_some_and(|t| exps.iter().any(|e| e == t));
                let all_in = exps.iter().all(|e| names.contains(&e.as_str()));
                none_scores.push(res.none);
                if !(top1_ok && all_in) {
                    failing.push(task.clone());
                }
            }
        }
        for (task, expected, _) in &required {
            if expected.is_none() {
                let res = find_tools(task, 5).await.unwrap();
                if !none_scores.iter().all(|&n| n < res.none) {
                    failing.push(task.clone());
                }
            }
        }
        assert!(failing.is_empty(), "required rows failed: {failing:?}");
    }

    #[tokio::test]
    async fn close_guz_22_ranks_linear_issue_update_in_top_5() {
        isolate_jev_env();
        let res = find_tools("close GUZ-22", 5).await.unwrap();
        assert!(res.tools.iter().any(|t| t.name == "linear_issue_update"));
    }

    #[tokio::test]
    async fn unrelated_rows_score_higher_none_than_close_guz_22() {
        isolate_jev_env();
        let rows = parse_golden();
        let unrelated: Vec<_> = rows.iter().filter(|(_, _, k)| k == "unrelated").collect();
        let close_none = find_tools("close GUZ-22", 5).await.unwrap().none;
        for (task, _, _) in &unrelated {
            let n = find_tools(task, 5).await.unwrap().none;
            assert!(
                n > close_none,
                "task={} none={} close_none={}",
                task,
                n,
                close_none
            );
        }
    }

    #[tokio::test]
    async fn mcp_call_matches_shell_result() {
        isolate_jev_env();
        let task = "close GUZ-22";
        let k = 5;
        let global = crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        };
        let flags = super::super::ServeFlags {
            discovery: false,
            code_mode: false,
        };
        let mcp_result = super::super::handle_tools_call(
            Some(serde_json::json!({"name":"find_tools","arguments":{"task":task,"k":k}})),
            &global,
            flags,
        )
        .await
        .unwrap();
        let inner = find_tools(task, k).await.unwrap();
        let shell_value = serde_json::to_value(FindToolsOutput::Rank {
            none: inner.none,
            tools: inner.tools,
            backend: inner.backend,
            fallback: inner.fallback,
            fallback_detail: inner.fallback_detail,
            usage: inner.usage,
            notices: vec![],
        })
        .unwrap();
        assert_eq!(mcp_result["structuredContent"], shell_value);
    }

    fn notice() -> Vec<String> {
        vec!["upstream remote needs login".to_owned()]
    }

    fn args(task: Option<&str>, list: bool) -> FindToolsArgs {
        FindToolsArgs {
            task: task.map(str::to_owned),
            k: None,
            domain: None,
            list_domains: list.then_some(true),
            names_only: None,
        }
    }

    #[tokio::test]
    async fn list_domains_carries_auth_notices() {
        let out = query_with(args(None, true), false, false, notice())
            .await
            .unwrap();
        let FindToolsOutput::Domains { notices, .. } = out else {
            panic!("expected domains");
        };
        assert_eq!(notices, notice());
    }

    #[tokio::test]
    async fn rank_carries_auth_notices() {
        isolate_jev_env();
        let out = query_with(args(Some("close GUZ-22"), false), false, false, notice())
            .await
            .unwrap();
        let FindToolsOutput::Rank { notices, .. } = out else {
            panic!("expected rank");
        };
        assert_eq!(notices, notice());
    }

    #[tokio::test]
    async fn unknown_domain_error_carries_auth_notices() {
        let mut selector = args(None, false);
        selector.domain = Some("remote".to_owned());
        let error = query_with(selector, false, false, notice())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("upstream remote needs login"));
    }

    #[tokio::test]
    async fn clean_output_omits_notices_key() {
        let out = query_with(args(None, true), false, false, vec![])
            .await
            .unwrap();
        assert!(serde_json::to_value(out).unwrap().get("notices").is_none());
    }

    fn test_flags(code_mode: bool) -> super::super::ServeFlags {
        super::super::ServeFlags {
            discovery: false,
            code_mode,
        }
    }

    fn test_global() -> crate::Global {
        crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        }
    }

    #[tokio::test]
    async fn usage_switches_by_code_mode() {
        isolate_jev_env();
        let global = test_global();
        let args = Some(serde_json::json!({
            "name": "find_tools",
            "arguments": {"task": "search jira issues"}
        }));
        let plain = super::super::handle_tools_call(args.clone(), &global, test_flags(false))
            .await
            .unwrap();
        assert_eq!(
            plain["structuredContent"]["usage"],
            serde_json::json!(mcptools_core::find_tools::USAGE)
        );
        let code = super::super::handle_tools_call(args, &global, test_flags(true))
            .await
            .unwrap();
        assert_eq!(
            code["structuredContent"]["usage"],
            serde_json::json!(mcptools_core::find_tools::CODE_MODE_USAGE)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nested_find_tools_usage_follows_flags_inside_execute() {
        isolate_jev_env();
        let global = test_global();
        let args = Some(serde_json::json!({
            "name": "execute",
            "arguments": {
                "code": "return (await find_tools({task: \"search jira issues\"})).usage"
            }
        }));
        let plain = super::super::handle_tools_call(args.clone(), &global, test_flags(false))
            .await
            .unwrap();
        assert_eq!(
            plain["structuredContent"]["result"],
            serde_json::json!(mcptools_core::find_tools::USAGE)
        );
        let code = super::super::handle_tools_call(args, &global, test_flags(true))
            .await
            .unwrap();
        assert_eq!(
            code["structuredContent"]["result"],
            serde_json::json!(mcptools_core::find_tools::CODE_MODE_USAGE)
        );
    }

    struct Stub {
        status: u16,
        headers: Vec<(&'static str, &'static str)>,
        body: &'static str,
        delay_ms: u64,
    }

    impl Stub {
        fn ok(body: &'static str) -> Self {
            Self {
                status: 200,
                headers: vec![],
                body,
                delay_ms: 0,
            }
        }
    }

    async fn spawn_stub(stubs: Vec<Stub>, hits: Arc<AtomicUsize>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(_) => return,
                };
                let index = hits.fetch_add(1, Ordering::SeqCst);
                let stub = &stubs[index.min(stubs.len() - 1)];
                let mut raw = vec![0u8; 65536];
                let mut read = 0usize;
                while !raw[..read].windows(4).any(|w| w == b"\r\n\r\n") && read < raw.len() {
                    match stream.read(&mut raw[read..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => read += n,
                    }
                }
                let header_text = String::from_utf8_lossy(&raw[..read]).to_string();
                let content_len = header_text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        match name.trim().eq_ignore_ascii_case("content-length") {
                            true => value.trim().parse::<usize>().ok(),
                            false => None,
                        }
                    })
                    .unwrap_or(0);
                let body_start = raw[..read]
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|i| i + 4)
                    .unwrap_or(read);
                let mut buffered = read.saturating_sub(body_start);
                while buffered < content_len {
                    match stream.read(&mut raw[..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buffered += n,
                    }
                }
                if stub.delay_ms > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(stub.delay_ms)).await;
                }
                let mut extra = String::new();
                for (name, value) in &stub.headers {
                    extra.push_str(&format!("{name}: {value}\r\n"));
                }
                let response = format!(
                    "HTTP/1.1 {} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n{}\r\n{}",
                    stub.status,
                    stub.body.len(),
                    extra,
                    stub.body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn find_tools_with_uses_jev_on_split_probabilities() {
        let hits = Arc::new(AtomicUsize::new(0));
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":0.71,"linear_issue_update":0.17,"none":0.10}}}}"#;
        let url = spawn_stub(vec![Stub::ok(body)], hits).await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "mark the ticket done", 5)
            .await
            .unwrap();
        assert_eq!(res.backend, Backend::Jev);
        let names: Vec<_> = res.tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"jira_update"));
        assert!(names.contains(&"linear_issue_update"));
    }

    #[tokio::test]
    async fn find_tools_with_falls_back_to_local_on_529() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![Stub {
                status: 529,
                headers: vec![],
                body: "",
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let jev_res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        assert_eq!(jev_res.backend, Backend::Local);
        assert_eq!(jev_res.fallback, Some(FallbackReason::HttpStatus));
        assert_eq!(
            jev_res.fallback_detail.as_deref(),
            Some("Jev ranking failed (http_status, HTTP 529); used local ranker")
        );
        let local_res = find_tools_with(Ok(None), "close GUZ-22", 5).await.unwrap();
        assert_eq!(jev_res.tools, local_res.tools);
        assert_eq!(local_res.fallback, None);
    }

    #[tokio::test]
    async fn fallback_on_garbage_body_is_invalid_response() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(vec![Stub::ok("not json")], hits).await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::InvalidResponse));
    }

    fn big_catalog() -> Vec<mcptools_core::catalog::CatalogEntry> {
        let mut names: Vec<String> = vec!["jira_update".into(), "linear_issue_update".into()];
        names.extend((0..428).map(|i| format!("filler{i}_x")));
        mcptools_core::catalog::build_catalog(names.iter().map(|n| (n.as_str(), "s")))
    }

    fn stub_cfg(url: String) -> mcptools_core::jev::GatewayConfig {
        mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        }
    }

    #[tokio::test]
    async fn large_catalog_is_batched_and_still_uses_jev() {
        let hits = Arc::new(AtomicUsize::new(0));
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":0.71,"none":0.10}}}}"#;
        let url = spawn_stub(vec![Stub::ok(body)], hits.clone()).await;
        let res = find_tools_with_catalog(
            Ok(Some(stub_cfg(url))),
            "mark the ticket done",
            5,
            false,
            big_catalog(),
        )
        .await
        .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(res.backend, Backend::Jev);
        assert_eq!(res.fallback, None);
        assert_eq!(res.tools[0].name, "jira_update");
    }

    #[tokio::test]
    async fn rejected_batch_surfaces_status_and_body_in_detail() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![Stub {
                status: 422,
                headers: vec![],
                body: "too many criteria",
                delay_ms: 0,
            }],
            hits.clone(),
        )
        .await;
        let res = find_tools_with_catalog(
            Ok(Some(stub_cfg(url))),
            "close GUZ-22",
            5,
            false,
            big_catalog(),
        )
        .await
        .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::HttpStatus));
        let detail = res.fallback_detail.unwrap();
        assert!(detail.contains("HTTP 422"), "{detail}");
        assert!(detail.contains("too many criteria"), "{detail}");
    }

    #[tokio::test]
    async fn one_failing_batch_falls_back_the_whole_call() {
        let hits = Arc::new(AtomicUsize::new(0));
        let ok = r#"{"answers":{"tool":{"probabilities":{"jira_update":0.71,"none":0.10}}}}"#;
        let url = spawn_stub(
            vec![
                Stub::ok(ok),
                Stub {
                    status: 500,
                    headers: vec![],
                    body: "boom",
                    delay_ms: 0,
                },
            ],
            hits,
        )
        .await;
        let res = find_tools_with_catalog(
            Ok(Some(stub_cfg(url))),
            "close GUZ-22",
            5,
            false,
            big_catalog(),
        )
        .await
        .unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::HttpStatus));
        assert!(res.fallback_detail.unwrap().contains("HTTP 500"));
    }

    #[tokio::test]
    async fn http_fallback_sanitizes_full_json_before_truncation() {
        let hits = Arc::new(AtomicUsize::new(0));
        let body: &'static str = Box::leak(
            serde_json::json!({
                "padding": "x".repeat(600),
                "error": {"message": "Denied\nBearer token-secret and sk-abcdef123456 and configured-secret"}
            })
            .to_string()
            .into_boxed_str(),
        );
        let url = spawn_stub(
            vec![Stub {
                status: 422,
                headers: vec![],
                body,
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("configured-secret"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::HttpStatus));
        let detail = res.fallback_detail.unwrap();
        assert!(detail.contains("[REDACTED]"), "{detail}");
        assert_eq!(
            detail.replace("[redacted]", "[REDACTED]"),
            "Jev ranking failed (http_status, HTTP 422: Denied Bearer [REDACTED] and [REDACTED] and [REDACTED]); used local ranker"
        );
    }

    #[tokio::test]
    async fn error_body_is_truncated_and_key_is_redacted() {
        let hits = Arc::new(AtomicUsize::new(0));
        let long: &'static str =
            Box::leak(format!("echo sentinel-key-q1 {}", "x".repeat(2000)).into_boxed_str());
        let url = spawn_stub(
            vec![Stub {
                status: 422,
                headers: vec![],
                body: long,
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("sentinel-key-q1"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        let detail = res.fallback_detail.unwrap();
        assert!(!detail.contains("sentinel-key-q1"));
        assert!(detail.len() < 700, "{}", detail.len());
    }

    #[tokio::test]
    async fn fallback_on_closed_port_is_unreachable() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let url = format!("http://{}", addr);
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::Unreachable));
    }

    #[tokio::test]
    async fn fallback_on_401_is_http_status() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![Stub {
                status: 401,
                headers: vec![],
                body: "",
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::HttpStatus));
        assert_eq!(
            res.fallback_detail.as_deref(),
            Some("Jev ranking failed (http_status, HTTP 401); used local ranker")
        );
    }

    #[tokio::test]
    async fn partial_batch_failure_falls_back_to_local() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![
                Stub::ok(
                    r#"{"answers":{"tool":{"probabilities":{"jira_update":0.8,"none":0.1}}}}"#,
                ),
                Stub {
                    status: 422,
                    headers: vec![],
                    body: "too many criteria",
                    delay_ms: 0,
                },
            ],
            hits.clone(),
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let entries = (0..430)
            .map(|i| (format!("tool_{i}"), "summary".to_string()))
            .collect::<Vec<_>>();
        let catalog = mcptools_core::catalog::build_catalog(
            entries
                .iter()
                .map(|(name, summary)| (name.as_str(), summary.as_str())),
        );
        let result = find_tools_with_catalog(Ok(Some(cfg)), "close GUZ-22", 5, false, catalog)
            .await
            .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(result.backend, Backend::Local);
        assert_eq!(result.fallback, Some(FallbackReason::HttpStatus));
        assert_eq!(
            result.fallback_detail.as_deref(),
            Some(
                "Jev ranking failed (http_status, HTTP 422: too many criteria); used local ranker"
            )
        );
    }

    #[tokio::test]
    async fn fallback_on_unknown_provider_is_invalid_config() {
        let err = mcptools_core::jev::gateway_config(|k| {
            (k == "JEV_PROVIDER").then(|| "bogus".to_string())
        });
        let res = find_tools_with(err, "close GUZ-22", 5).await.unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::InvalidConfig));
    }

    #[tokio::test]
    async fn fallback_on_missing_key_is_invalid_config() {
        let err = mcptools_core::jev::gateway_config(|k| {
            (k == "JEV_PROVIDER").then(|| "opencode".to_string())
        });
        let res = find_tools_with(err, "close GUZ-22", 5).await.unwrap();
        assert_eq!(res.backend, Backend::Local);
        assert_eq!(res.fallback, Some(FallbackReason::InvalidConfig));
    }

    #[tokio::test]
    async fn secret_never_leaks() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![Stub {
                status: 401,
                headers: vec![],
                body: "",
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let sentinel = "sentinel-key-zz99";
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new(sentinel),
        };
        assert!(!format!("{:?}", cfg).contains(sentinel));
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        let json = serde_json::to_string(&res).unwrap();
        assert!(!json.contains(sentinel));
        assert!(!format!("{:?}", mcptools_core::jev::ConfigError::MissingKey).contains(sentinel));
        assert!(!format!(
            "{:?}",
            crate::jev::JevError::HttpStatus {
                status: 401,
                body: "unauthorized".into(),
            }
        )
        .contains(sentinel));
        assert!(
            !format!("{:?}", mcptools_core::jev::ClassifyError::MalformedBody).contains(sentinel)
        );
    }

    #[tokio::test]
    async fn golden_top1_rows_rank_expected_tool_first_on_local_backend() {
        let mut failing = vec![];
        for (task, expected, kind) in parse_golden() {
            if kind != "top1" {
                continue;
            }
            let res = find_tools_with(Ok(None), &task, 5).await.unwrap();
            let top = res.tools.first().map(|t| t.name.clone());
            if top.as_deref() != expected.as_ref().map(|e| e[0].as_str()) {
                failing.push(format!("{task} -> {top:?}"));
            }
        }
        assert!(failing.is_empty(), "top1 rows failed: {failing:?}");
    }

    #[tokio::test]
    async fn http_fallback_reports_status_in_detail() {
        let hits = Arc::new(AtomicUsize::new(0));
        let url = spawn_stub(
            vec![Stub {
                status: 401,
                headers: vec![],
                body: "secret-body",
                delay_ms: 0,
            }],
            hits,
        )
        .await;
        let cfg = mcptools_core::jev::GatewayConfig {
            endpoint: url,
            model: "test".into(),
            api_key: mcptools_core::jev::Secret::new("k"),
        };
        let res = find_tools_with(Ok(Some(cfg)), "close GUZ-22", 5)
            .await
            .unwrap();
        let detail = res.fallback_detail.clone().unwrap();
        assert!(detail.contains("http_status"), "{detail}");
        assert!(detail.contains("401"), "{detail}");
        assert!(detail.contains("secret-body"), "{detail}");
        let value = serde_json::to_value(&res).unwrap();
        assert_eq!(value["fallback_detail"], serde_json::json!(detail));
        let no_fallback = find_tools_with(Ok(None), "close GUZ-22", 5).await.unwrap();
        assert_eq!(no_fallback.fallback_detail, None);
    }

    async fn spawn_capturing_stub(
        stubs: Vec<Stub>,
        hits: Arc<AtomicUsize>,
        bodies: Arc<tokio::sync::Mutex<Vec<serde_json::Value>>>,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(_) => return,
                };
                let index = hits.fetch_add(1, Ordering::SeqCst);
                let stub = &stubs[index.min(stubs.len() - 1)];
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let header_end = loop {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break buf.len(),
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                };
                let header_text = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_len = header_text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                while buf.len().saturating_sub(header_end) < content_len {
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let body_bytes = &buf[header_end..(header_end + content_len).min(buf.len())];
                if let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(body_bytes) {
                    bodies.lock().await.push(parsed);
                }
                let response = format!(
                    "HTTP/1.1 {} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    stub.status,
                    stub.body.len(),
                    stub.body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn per_tool_mode_sends_noul_requests_and_demotes_generic_tools() {
        let hits = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let body = r#"{"answers":{"jira_update":{"type":"noul","noul":0.95},"http_request":{"type":"noul","noul":0.92},"linear_issue_update":{"type":"noul","noul":0.88},"hn_read_item":{"type":"noul","noul":0.10}}}"#;
        let url = spawn_capturing_stub(vec![Stub::ok(body)], hits.clone(), captured.clone()).await;
        let res = find_tools_with_catalog_and_mode(
            Ok(Some(stub_cfg(url))),
            "update Jira and Linear tickets",
            2,
            false,
            super::super::tool_catalog(),
            mcptools_core::jev::RankingMode::PerTool,
        )
        .await
        .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(res.backend, Backend::Jev);
        assert_eq!(res.fallback, None);
        let names: Vec<_> = res.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["jira_update", "linear_issue_update"]);

        let reqs = captured.lock().await;
        assert_eq!(reqs.len(), 1);
        let questions = reqs[0]["questions"].as_object().unwrap();
        assert!(!questions.contains_key("tool"));
        assert_eq!(questions["jira_update"]["type"], "noul");
    }

    #[tokio::test]
    async fn per_tool_mode_batches_large_catalog_and_falls_back_on_error() {
        let hits = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let body = r#"{"answers":{"jira_update":{"type":"noul","noul":0.91}}}"#;
        let url = spawn_capturing_stub(vec![Stub::ok(body)], hits.clone(), captured.clone()).await;
        let res = find_tools_with_catalog_and_mode(
            Ok(Some(stub_cfg(url))),
            "update Jira ticket",
            5,
            false,
            big_catalog(),
            mcptools_core::jev::RankingMode::PerTool,
        )
        .await
        .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(res.backend, Backend::Jev);
        assert_eq!(res.tools[0].name, "jira_update");
        let reqs = captured.lock().await;
        assert_eq!(reqs.len(), 2);
        for req in reqs.iter() {
            let questions = req["questions"].as_object().unwrap();
            assert!(questions.len() <= mcptools_core::jev::MAX_JEV_BATCH_TOOLS);
        }

        let err_hits = Arc::new(AtomicUsize::new(0));
        let err_url = spawn_stub(
            vec![
                Stub::ok(body),
                Stub {
                    status: 500,
                    headers: vec![],
                    body: "upstream error",
                    delay_ms: 0,
                },
            ],
            err_hits,
        )
        .await;
        let fallback = find_tools_with_catalog_and_mode(
            Ok(Some(stub_cfg(err_url))),
            "close GUZ-22",
            5,
            false,
            big_catalog(),
            mcptools_core::jev::RankingMode::PerTool,
        )
        .await
        .unwrap();
        assert_eq!(fallback.backend, Backend::Local);
        assert_eq!(fallback.fallback, Some(FallbackReason::HttpStatus));
    }

    #[tokio::test]
    async fn choice_mode_keeps_legacy_choice_request_shape() {
        let hits = Arc::new(AtomicUsize::new(0));
        let captured = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":0.80,"none":0.10}}}}"#;
        let url = spawn_capturing_stub(vec![Stub::ok(body)], hits.clone(), captured.clone()).await;
        let res = find_tools_with_catalog_and_mode(
            Ok(Some(stub_cfg(url))),
            "update Jira ticket",
            5,
            false,
            super::super::tool_catalog(),
            mcptools_core::jev::RankingMode::Choice,
        )
        .await
        .unwrap();
        assert_eq!(res.backend, Backend::Jev);
        let reqs = captured.lock().await;
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["questions"]["tool"]["type"], "choice");
        assert!(reqs[0]["questions"]["tool"]["criteria"]
            .as_object()
            .unwrap()
            .contains_key("none"));
    }

    fn golden_top3() -> Vec<(String, String)> {
        parse_golden()
            .into_iter()
            .filter(|(_, _, kind)| kind == "top3")
            .map(|(task, expected, _)| (task, expected.unwrap().remove(0)))
            .collect()
    }

    fn recorded_per_tool_reply(task: &str, request: &serde_json::Value) -> String {
        let recorded: std::collections::HashMap<&str, f64> =
            include_str!("fixtures/jev-per-tool-replies.tsv")
                .lines()
                .skip(1)
                .filter_map(|line| {
                    let mut cells = line.split('\t');
                    (cells.next()? == task).then_some(())?;
                    Some((cells.next()?, cells.next()?.parse().ok()?))
                })
                .collect();
        let answers: serde_json::Map<String, serde_json::Value> = request["questions"]
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(name, question)| {
                let score = recorded.get(question["instructions"].as_str()?)?;
                Some((
                    name.clone(),
                    serde_json::json!({"type": "noul", "noul": score}),
                ))
            })
            .collect();
        serde_json::json!({ "answers": answers }).to_string()
    }

    #[tokio::test]
    async fn golden_top3_rows_on_local_backend() {
        isolate_jev_env();
        let rows = golden_top3();
        assert_eq!(rows.len(), 2);
        let mut failing = vec![];
        for (task, expected) in rows {
            let res = find_tools_with(Ok(None), &task, 3).await.unwrap();
            let names: Vec<_> = res.tools.into_iter().map(|t| t.name).collect();
            if !names.contains(&expected) {
                failing.push(format!("{task} -> {names:?}"));
            }
        }
        assert!(failing.is_empty(), "top3 rows failed: {failing:#?}");
    }

    #[tokio::test]
    async fn golden_top3_rows_on_recorded_jev_per_tool_replies() {
        isolate_jev_env();
        let rows = golden_top3();
        assert_eq!(rows.len(), 2);
        let mode = mcptools_core::jev::RankingMode::PerTool;
        let mut failing = vec![];
        for (task, expected) in rows {
            let catalog = super::super::tool_catalog();
            let requests =
                mcptools_core::jev::build_requests_for_mode(&task, &catalog, "test", mode);
            assert_eq!(requests.len(), 1);
            let reply: &'static str =
                Box::leak(recorded_per_tool_reply(&task, &requests[0]).into_boxed_str());
            let url = spawn_stub(vec![Stub::ok(reply)], Arc::new(AtomicUsize::new(0))).await;
            let res = find_tools_with_catalog_and_mode(
                Ok(Some(stub_cfg(url))),
                &task,
                3,
                false,
                catalog,
                mode,
            )
            .await
            .unwrap();
            assert_eq!(res.backend, Backend::Jev, "{:?}", res.fallback_detail);
            let names: Vec<_> = res.tools.into_iter().map(|t| t.name).collect();
            if !names.contains(&expected) {
                failing.push(format!("{task} -> {names:?}"));
            }
        }
        assert!(
            failing.is_empty(),
            "top3 rows failed; a changed summary or question needs a new recording in fixtures/jev-per-tool-replies.tsv: {failing:#?}"
        );
    }

    async fn call_find_tools(
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, JsonRpcError> {
        isolate_jev_env();
        super::super::handle_tools_call(
            Some(serde_json::json!({"name": "find_tools", "arguments": arguments})),
            &test_global(),
            test_flags(false),
        )
        .await
        .map(|result| result["structuredContent"].clone())
    }

    #[tokio::test]
    async fn rank_returns_three_tools_by_default_and_k_overrides() {
        let task = "search jira issues";
        for (arguments, expected) in [
            (serde_json::json!({"task": task}), 3),
            (serde_json::json!({"task": task, "k": 1}), 1),
            (serde_json::json!({"task": task, "k": 5}), 5),
        ] {
            let found = call_find_tools(arguments).await.unwrap();
            assert_eq!(found["tools"].as_array().unwrap().len(), expected);
        }
    }

    #[tokio::test]
    async fn names_only_lists_the_whole_domain_without_declarations() {
        let full = call_find_tools(serde_json::json!({"domain": "linear"}))
            .await
            .unwrap();
        let names = call_find_tools(serde_json::json!({"domain": "linear", "namesOnly": true}))
            .await
            .unwrap();
        assert_eq!(full["kind"], "domain");
        assert!(full["tools"][0]["declaration"].is_string());
        assert_eq!(names["kind"], "names");
        let mut expected: Vec<_> = full["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        expected.sort();
        let listed = names["names"].as_object().unwrap();
        assert_eq!(listed.keys().collect::<Vec<_>>(), expected);
        for summary in listed.values() {
            let summary = summary.as_str().unwrap();
            assert!(
                !summary.is_empty() && !summary.contains('\n'),
                "{summary:?}"
            );
            assert!(summary.chars().count() <= mcptools_core::catalog::SUMMARY_MAX_CHARS);
        }
        let (full, names) = (full.to_string().len(), names.to_string().len());
        println!("linear listing: full {full} bytes, names only {names} bytes");
        assert!(names * 8 < full, "full {full} bytes, names only {names}");
    }

    #[tokio::test]
    async fn names_only_false_keeps_the_declaration_listing() {
        let full = call_find_tools(serde_json::json!({"domain": "hn"}))
            .await
            .unwrap();
        let explicit = call_find_tools(serde_json::json!({"domain": "hn", "namesOnly": false}))
            .await
            .unwrap();
        assert_eq!(full, explicit);
        assert_eq!(full["kind"], "domain");
    }

    #[tokio::test]
    async fn names_only_is_rejected_without_domain() {
        for arguments in [
            serde_json::json!({"task": "search jira issues", "namesOnly": true}),
            serde_json::json!({"listDomains": true, "namesOnly": true}),
            serde_json::json!({"namesOnly": true}),
        ] {
            let error = call_find_tools(arguments).await.unwrap_err();
            assert_eq!(error.code, -32602);
            assert_eq!(error.message, "namesOnly is only valid with domain");
        }
    }

    #[test]
    fn schema_documents_names_only_and_the_default_of_three() {
        let tool = super::super::builtin_tools()
            .into_iter()
            .find(|tool| tool.name == "find_tools")
            .unwrap();
        assert!(tool.description.contains("namesOnly"));
        assert!(tool.description.contains("3 by default"));
        let properties = &tool.input_schema["properties"];
        assert!(properties["k"]["description"]
            .as_str()
            .unwrap()
            .contains("default 3"));
        assert!(properties["namesOnly"]["description"].is_string());
    }
}
