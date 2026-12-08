use serde_json::json;

pub struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[redacted]")
    }
}

impl Clone for Secret {
    fn clone(&self) -> Self {
        Secret(self.0.clone())
    }
}

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    OpenCode,
    OpenRouter,
    Vercel,
    TypeSafe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub endpoint: &'static str,
    pub model: &'static str,
    pub key_var: &'static str,
}

impl Provider {
    pub fn preset(&self) -> Preset {
        match self {
            Provider::OpenCode => Preset {
                endpoint: "https://opencode.ai/zen/v1/systemone",
                model: "jev-1.13",
                key_var: "OPENCODE_API_KEY",
            },
            Provider::OpenRouter => Preset {
                endpoint: "https://openrouter.ai/api/v1/systemone",
                model: "typesafe/jev-1.13",
                key_var: "OPENROUTER_API_KEY",
            },
            Provider::Vercel => Preset {
                endpoint: "https://ai-gateway.vercel.sh/typesafe/v1/systemone",
                model: "typesafe-ai/jev",
                key_var: "AI_GATEWAY_API_KEY",
            },
            Provider::TypeSafe => Preset {
                endpoint: "https://api.typesafe.ai/v1/systemone",
                model: "jev-1.13.0",
                key_var: "TYPESAFE_API_KEY",
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub endpoint: String,
    pub model: String,
    pub api_key: Secret,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("unknown JEV_PROVIDER")]
    UnknownProvider,
    #[error("missing API key")]
    MissingKey,
}

pub fn parse_provider(name: &str) -> Result<Provider, ConfigError> {
    match name {
        "opencode" => Ok(Provider::OpenCode),
        "openrouter" => Ok(Provider::OpenRouter),
        "vercel" => Ok(Provider::Vercel),
        "typesafe" => Ok(Provider::TypeSafe),
        _ => Err(ConfigError::UnknownProvider),
    }
}

pub fn gateway_config(
    var: impl Fn(&str) -> Option<String>,
) -> Result<Option<GatewayConfig>, ConfigError> {
    gateway_config_with_file(var, &crate::config::Jev::default())
}

pub fn needs_file(var: impl Fn(&str) -> Option<String>) -> Result<bool, ConfigError> {
    let env = gateway_config(&var);
    if matches!(env, Err(ConfigError::UnknownProvider)) {
        return Err(ConfigError::UnknownProvider);
    }
    Ok(!(var("JEV_PROVIDER").is_some()
        && var("JEV_ENDPOINT").is_some()
        && var("JEV_MODEL").is_some()
        && matches!(env, Ok(Some(_)))))
}

pub fn gateway_config_with_file(
    var: impl Fn(&str) -> Option<String>,
    file: &crate::config::Jev,
) -> Result<Option<GatewayConfig>, ConfigError> {
    let Some(name) = var("JEV_PROVIDER").or_else(|| file.provider.clone()) else {
        return Ok(None);
    };
    let preset = parse_provider(&name)?.preset();
    let endpoint = var("JEV_ENDPOINT")
        .or_else(|| file.endpoint.clone())
        .unwrap_or_else(|| preset.endpoint.to_string());
    let model = var("JEV_MODEL")
        .or_else(|| file.model.clone())
        .unwrap_or_else(|| preset.model.to_string());
    let key = var("JEV_API_KEY")
        .or_else(|| var(preset.key_var))
        .or_else(|| file.api_key.clone())
        .ok_or(ConfigError::MissingKey)?;
    Ok(Some(GatewayConfig {
        endpoint,
        model,
        api_key: Secret::new(key),
    }))
}

pub const MAX_JEV_CRITERIA: usize = 255;
pub const MAX_JEV_BATCH_TOOLS: usize = MAX_JEV_CRITERIA - 1;
pub const MIN_PER_TOOL_PROBABILITY: f64 = 0.5;
pub const GENERIC_TOOLS: &[&str] = &["http_request", "browse_execute"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RankingMode {
    #[default]
    Choice,
    PerTool,
}

pub fn is_generic_tool(name: &str) -> bool {
    GENERIC_TOOLS.contains(&name)
}

pub fn ranking_mode_needs_file(var: impl Fn(&str) -> Option<String>) -> bool {
    var("MCPTOOLS_JEV_PER_TOOL")
        .and_then(|v| crate::config::parse_bool_env(&v))
        .is_none()
}

pub fn ranking_mode(
    var: impl Fn(&str) -> Option<String>,
    file: &crate::config::Mcp,
) -> RankingMode {
    let per_tool = var("MCPTOOLS_JEV_PER_TOOL")
        .and_then(|v| crate::config::parse_bool_env(&v))
        .or(file.jev_per_tool)
        .unwrap_or(false);
    if per_tool {
        RankingMode::PerTool
    } else {
        RankingMode::Choice
    }
}

pub fn build_request(
    task: &str,
    batch: &[crate::catalog::CatalogEntry],
    model: &str,
) -> serde_json::Value {
    let mut criteria = serde_json::Map::new();
    for entry in batch {
        criteria.insert(entry.name.clone(), json!(entry.summary.clone()));
    }
    criteria.insert("none".to_string(), json!("No listed tool can do this task"));
    json!({
        "model": model,
        "state": task,
        "questions": {
            "tool": {
                "type": "choice",
                "instructions": "Which tool does this task?",
                "criteria": criteria
            }
        }
    })
}

fn build_per_tool_request(
    task: &str,
    batch: &[crate::catalog::CatalogEntry],
    model: &str,
) -> serde_json::Value {
    let mut questions = serde_json::Map::new();
    for entry in batch {
        questions.insert(
            entry.name.clone(),
            json!({
                "type": "noul",
                "instructions": format!(
                    "Is the tool `{}` ({}) the right one for this task or one of its steps?",
                    entry.name, entry.summary
                ),
            }),
        );
    }
    json!({
        "model": model,
        "state": task,
        "questions": questions
    })
}

pub fn build_requests_for_mode(
    task: &str,
    catalog: &[crate::catalog::CatalogEntry],
    model: &str,
    mode: RankingMode,
) -> Vec<serde_json::Value> {
    match mode {
        RankingMode::Choice => build_requests(task, catalog, model),
        RankingMode::PerTool => {
            if catalog.is_empty() {
                return vec![];
            }
            catalog
                .chunks(MAX_JEV_BATCH_TOOLS)
                .map(|batch| build_per_tool_request(task, batch, model))
                .collect()
        }
    }
}

pub fn build_requests(
    task: &str,
    catalog: &[crate::catalog::CatalogEntry],
    model: &str,
) -> Vec<serde_json::Value> {
    if catalog.is_empty() {
        return vec![build_request(task, catalog, model)];
    }
    catalog
        .chunks(MAX_JEV_BATCH_TOOLS)
        .map(|batch| build_request(task, batch, model))
        .collect()
}

pub fn merge_rankings(
    rankings: impl IntoIterator<Item = crate::find_tools::Ranking>,
) -> crate::find_tools::Ranking {
    let rankings: Vec<_> = rankings.into_iter().collect();
    let none = rankings.iter().map(|r| r.none).fold(1.0, f64::min);
    let mut tools: Vec<crate::find_tools::RankedTool> = vec![];
    for tool in rankings.into_iter().flat_map(|r| r.tools) {
        match tools.iter_mut().find(|t| t.name == tool.name) {
            Some(seen) if seen.score < tool.score => *seen = tool,
            Some(_) => {}
            None => tools.push(tool),
        }
    }
    tools.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    crate::find_tools::Ranking { none, tools }
}

pub fn sanitize_error_body(body: &str, api_key: &str) -> String {
    static NONPRINTABLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[[\p{C}\p{Default_Ignorable_Code_Point}]--\s]")
            .expect("valid Unicode pattern")
    });
    let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
    let selected = parsed.as_ref().and_then(|value| {
        value
            .pointer("/error/message")
            .and_then(|v| v.as_str().map(str::to_owned))
            .or_else(|| {
                value.pointer("/error/code").and_then(|v| match v {
                    serde_json::Value::String(code) => Some(code.clone()),
                    serde_json::Value::Number(code) => Some(code.to_string()),
                    _ => None,
                })
            })
            .or_else(|| {
                value
                    .get("message")
                    .and_then(|v| v.as_str().map(str::to_owned))
            })
    });
    let clean = NONPRINTABLE.replace_all(selected.as_deref().unwrap_or(body), "");
    let redacted = crate::images::redact_error_body(&clean, api_key);
    let redacted = if !api_key.is_empty() && api_key.chars().count() < 8 {
        redacted.replace(api_key, "[redacted]")
    } else {
        redacted
    };
    let redacted = crate::gateway::redact_http_text(&redacted);
    let normalized = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    match normalized.char_indices().nth(200) {
        Some(_) => format!("{}…", normalized.chars().take(199).collect::<String>()),
        None => normalized,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClassifyError {
    #[error("malformed response body")]
    MalformedBody,
    #[error("missing answer")]
    MissingAnswer,
}

pub fn parse_ranking_for_mode(
    body: &str,
    catalog: &[crate::catalog::CatalogEntry],
    mode: RankingMode,
) -> Result<crate::find_tools::Ranking, ClassifyError> {
    match mode {
        RankingMode::Choice => parse_ranking(body, catalog),
        RankingMode::PerTool => parse_per_tool_ranking(body, catalog),
    }
}

fn parse_per_tool_ranking(
    body: &str,
    catalog: &[crate::catalog::CatalogEntry],
) -> Result<crate::find_tools::Ranking, ClassifyError> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| ClassifyError::MalformedBody)?;
    let answers = v
        .get("answers")
        .and_then(|a| a.as_object())
        .ok_or(ClassifyError::MalformedBody)?;
    if answers.is_empty() {
        return Err(ClassifyError::MissingAnswer);
    }
    let mut tools = vec![];
    for (k, val) in answers {
        let obj = val.as_object().ok_or(ClassifyError::MalformedBody)?;
        if let Some(kind) = obj.get("type") {
            if kind.as_str() != Some("noul") {
                return Err(ClassifyError::MalformedBody);
            }
        }
        let score = obj
            .get("noul")
            .ok_or(ClassifyError::MissingAnswer)?
            .as_f64()
            .ok_or(ClassifyError::MalformedBody)?;
        if !(0.0..=1.0).contains(&score) {
            return Err(ClassifyError::MalformedBody);
        }
        if let Some(entry) = catalog.iter().find(|c| c.name == *k) {
            tools.push(crate::find_tools::RankedTool {
                name: k.clone(),
                domain: entry.domain.clone(),
                score,
            });
        }
    }
    tools.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let top1 = tools.first().map(|t| t.score).unwrap_or(0.0);
    let none = (1.0 - top1).clamp(0.0, 1.0);
    Ok(crate::find_tools::Ranking { none, tools })
}

pub fn parse_ranking(
    body: &str,
    catalog: &[crate::catalog::CatalogEntry],
) -> Result<crate::find_tools::Ranking, ClassifyError> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| ClassifyError::MalformedBody)?;
    let probs = v
        .get("answers")
        .and_then(|a| a.get("tool"))
        .and_then(|t| t.get("probabilities"))
        .and_then(|p| p.as_object())
        .ok_or(ClassifyError::MalformedBody)?;
    if !probs.contains_key("none") {
        return Err(ClassifyError::MissingAnswer);
    }
    let none = probs
        .get("none")
        .and_then(|n| n.as_f64())
        .ok_or(ClassifyError::MalformedBody)?;
    if !(0.0..=1.0).contains(&none) {
        return Err(ClassifyError::MalformedBody);
    }
    let mut tools = vec![];
    for (k, val) in probs {
        if k == "none" {
            continue;
        }
        let score = val.as_f64().ok_or(ClassifyError::MalformedBody)?;
        if !(0.0..=1.0).contains(&score) {
            return Err(ClassifyError::MalformedBody);
        }
        if let Some(entry) = catalog.iter().find(|c| c.name == *k) {
            tools.push(crate::find_tools::RankedTool {
                name: k.clone(),
                domain: entry.domain.clone(),
                score,
            });
        }
    }
    tools.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(crate::find_tools::Ranking { none, tools })
}

pub const MIN_PROBABILITY: f64 = 0.05;

pub fn select_for_mode(
    ranking: crate::find_tools::Ranking,
    k: usize,
    mode: RankingMode,
) -> crate::find_tools::Ranking {
    match mode {
        RankingMode::Choice => select(ranking, k),
        RankingMode::PerTool => {
            let none = ranking.none;
            let mut specific = Vec::new();
            let mut generic = Vec::new();
            for tool in ranking.tools {
                if tool.score < MIN_PER_TOOL_PROBABILITY {
                    continue;
                }
                if is_generic_tool(&tool.name) {
                    generic.push(tool);
                } else {
                    specific.push(tool);
                }
            }
            let by_score_desc =
                |a: &crate::find_tools::RankedTool, b: &crate::find_tools::RankedTool| {
                    b.score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                };
            specific.sort_by(by_score_desc);
            generic.sort_by(by_score_desc);
            specific.extend(generic);
            specific.truncate(k);
            crate::find_tools::Ranking {
                none,
                tools: specific,
            }
        }
    }
}

pub fn select(ranking: crate::find_tools::Ranking, k: usize) -> crate::find_tools::Ranking {
    let none = ranking.none;
    let tools = ranking
        .tools
        .into_iter()
        .filter(|t| t.score >= MIN_PROBABILITY || t.score > none)
        .take(k)
        .collect();
    crate::find_tools::Ranking { none, tools }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::build_catalog;

    #[test]
    fn provider_preset_matches_the_gateway_table() {
        assert_eq!(
            Provider::OpenCode.preset(),
            Preset {
                endpoint: "https://opencode.ai/zen/v1/systemone",
                model: "jev-1.13",
                key_var: "OPENCODE_API_KEY"
            }
        );
        assert_eq!(
            Provider::OpenRouter.preset(),
            Preset {
                endpoint: "https://openrouter.ai/api/v1/systemone",
                model: "typesafe/jev-1.13",
                key_var: "OPENROUTER_API_KEY"
            }
        );
        assert_eq!(
            Provider::Vercel.preset(),
            Preset {
                endpoint: "https://ai-gateway.vercel.sh/typesafe/v1/systemone",
                model: "typesafe-ai/jev",
                key_var: "AI_GATEWAY_API_KEY"
            }
        );
        assert_eq!(
            Provider::TypeSafe.preset(),
            Preset {
                endpoint: "https://api.typesafe.ai/v1/systemone",
                model: "jev-1.13.0",
                key_var: "TYPESAFE_API_KEY"
            }
        );
    }

    #[test]
    fn gateway_config_is_none_when_provider_unset() {
        let res = gateway_config(|k| {
            if k == "OPENCODE_API_KEY" {
                Some("x".into())
            } else {
                None
            }
        });
        assert!(matches!(res, Ok(None)));
    }

    #[test]
    fn gateway_config_uses_preset_for_known_provider() {
        let res = gateway_config(|k| match k {
            "JEV_PROVIDER" => Some("opencode".into()),
            "OPENCODE_API_KEY" => Some("k1".into()),
            _ => None,
        })
        .unwrap()
        .unwrap();
        assert_eq!(res.endpoint, "https://opencode.ai/zen/v1/systemone");
        assert_eq!(res.model, "jev-1.13");
    }

    #[test]
    fn gateway_config_overrides_endpoint_and_model() {
        let res = gateway_config(|k| match k {
            "JEV_PROVIDER" => Some("opencode".into()),
            "JEV_ENDPOINT" => Some("https://ex".into()),
            "JEV_MODEL" => Some("m2".into()),
            "OPENCODE_API_KEY" => Some("k".into()),
            _ => None,
        })
        .unwrap()
        .unwrap();
        assert_eq!(res.endpoint, "https://ex");
        assert_eq!(res.model, "m2");
    }

    #[test]
    fn gateway_config_prefers_jev_api_key_over_conventional_var() {
        let res = gateway_config(|k| match k {
            "JEV_PROVIDER" => Some("opencode".into()),
            "JEV_API_KEY" => Some("jevkey".into()),
            "OPENCODE_API_KEY" => Some("conv".into()),
            _ => None,
        })
        .unwrap()
        .unwrap();
        assert_eq!(res.api_key.expose(), "jevkey");
    }

    #[test]
    fn gateway_config_rejects_unknown_provider() {
        let res = gateway_config(|k| {
            if k == "JEV_PROVIDER" {
                Some("bogus".into())
            } else {
                None
            }
        });
        assert!(matches!(res, Err(ConfigError::UnknownProvider)));
    }

    #[test]
    fn gateway_config_rejects_missing_key() {
        let res = gateway_config(|k| {
            if k == "JEV_PROVIDER" {
                Some("opencode".into())
            } else {
                None
            }
        });
        assert!(matches!(res, Err(ConfigError::MissingKey)));
    }

    #[test]
    fn build_requests_criteria_equals_catalog_plus_none() {
        let cat = build_catalog([("jira_update", "update jira"), ("foo_bar", "foo")]);
        let reqs = build_requests("do", &cat, "m");
        assert_eq!(reqs.len(), 1);
        let crit = &reqs[0]["questions"]["tool"]["criteria"];
        let obj = crit.as_object().unwrap();
        assert_eq!(obj.len(), 3);
        assert_eq!(obj.get("jira_update").unwrap(), "update jira");
        assert_eq!(obj.get("foo_bar").unwrap(), "foo");
        assert_eq!(obj.get("none").unwrap(), "No listed tool can do this task");
    }

    fn numbered_catalog(n: usize) -> Vec<crate::catalog::CatalogEntry> {
        let names: Vec<String> = (0..n).map(|i| format!("t{i}_x")).collect();
        build_catalog(names.iter().map(|n| (n.as_str(), "s")))
    }

    #[test]
    fn build_requests_splits_large_catalog_within_the_choice_limit() {
        let cat = numbered_catalog(430);
        let reqs = build_requests("do", &cat, "m");
        assert_eq!(reqs.len(), 2);
        let mut seen = std::collections::HashSet::new();
        for r in &reqs {
            let crit = r["questions"]["tool"]["criteria"].as_object().unwrap();
            assert!(crit.len() <= 255);
            assert!(crit.contains_key("none"));
            assert_eq!(r["state"], "do");
            assert_eq!(r["model"], "m");
            for k in crit.keys().filter(|k| *k != "none") {
                assert!(seen.insert(k.clone()), "{k} sent twice");
            }
        }
        assert_eq!(seen.len(), 430);
    }

    #[test]
    fn build_requests_keeps_254_tools_in_one_request() {
        assert_eq!(build_requests("do", &numbered_catalog(254), "m").len(), 1);
        assert_eq!(build_requests("do", &numbered_catalog(255), "m").len(), 2);
    }

    #[test]
    fn build_requests_for_empty_catalog_sends_one_none_only_request() {
        let reqs = build_requests("do", &[], "m");
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            reqs[0]["questions"]["tool"]["criteria"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
    }

    fn ranking(none: f64, tools: &[(&str, f64)]) -> crate::find_tools::Ranking {
        crate::find_tools::Ranking {
            none,
            tools: tools
                .iter()
                .map(|(n, s)| crate::find_tools::RankedTool {
                    name: n.to_string(),
                    domain: "d".into(),
                    score: *s,
                })
                .collect(),
        }
    }

    #[test]
    fn merge_rankings_sorts_across_batches_and_takes_min_none() {
        let merged = merge_rankings(vec![
            ranking(0.3, &[("a", 0.2), ("b", 0.1)]),
            ranking(0.1, &[("c", 0.6), ("d", 0.05)]),
        ]);
        let names: Vec<_> = merged.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["c", "a", "b", "d"]);
        assert_eq!(merged.none, 0.1);
    }

    #[test]
    fn merge_rankings_keeps_highest_score_for_a_repeated_tool() {
        let merged = merge_rankings(vec![
            ranking(0.5, &[("a", 0.2)]),
            ranking(0.4, &[("a", 0.7)]),
        ]);
        assert_eq!(merged.tools.len(), 1);
        assert_eq!(merged.tools[0].score, 0.7);
    }

    #[test]
    fn merge_rankings_of_nothing_is_all_none() {
        let merged = merge_rankings(vec![]);
        assert_eq!(merged.none, 1.0);
        assert!(merged.tools.is_empty());
    }

    #[test]
    fn sanitize_strips_unicode_controls_and_nonprintables() {
        let result = sanitize_error_body("alpha\u{0}beta\u{7f}gamma\u{200b}delta", "");
        assert!(!result.contains('\u{0}'));
        assert!(!result.contains('\u{7f}'));
        assert!(!result.contains('\u{200b}'));
        assert!(result.contains("alpha"));
        assert!(result.contains("delta"));
    }

    #[test]
    fn sanitize_preserves_whitespace_for_multiline_bearer_redaction() {
        assert_eq!(
            sanitize_error_body("reason: denied x-api-key: header-api-secret", ""),
            "reason: denied x-api-key: [redacted]"
        );
        assert_eq!(
            sanitize_error_body("denied Bearer\n\t embedded-secret and context", ""),
            "denied Bearer [redacted] and context"
        );
        assert_eq!(
            sanitize_error_body("denied Bearer sk-abcdef123456 and context", ""),
            "denied Bearer [REDACTED] and context"
        );
        assert_eq!(
            sanitize_error_body("denied Bearer short and context", ""),
            "denied Bearer short and context"
        );
        assert_eq!(
            sanitize_error_body("alpha\u{0085}beta\u{2003}gamma\u{e000}delta\u{fe0f}", ""),
            "alpha beta gammadelta"
        );
    }

    #[test]
    fn sanitize_caps_unicode_scalars_including_ellipsis() {
        let input = "é".repeat(201);
        let result = sanitize_error_body(&input, "");
        assert_eq!(result.chars().count(), 200);
        assert_eq!(result, format!("{}…", "é".repeat(199)));
        assert_eq!(sanitize_error_body(&"é".repeat(200), ""), "é".repeat(200));
    }

    #[test]
    fn sanitize_redacts_credential_headers_and_embedded_keys() {
        let input = "Authorization: Bearer header-secret\nx-api-key: header-api-secret\ninline Bearer embedded-secret and sk-abcdef123456 and configured-secret";
        let result = sanitize_error_body(input, "configured-secret");
        for secret in [
            "header-secret",
            "header-api-secret",
            "embedded-secret",
            "sk-abcdef123456",
            "configured-secret",
        ] {
            assert!(!result.contains(secret), "{result}");
        }
        assert!(result.contains("[REDACTED]"), "{result}");
    }

    #[test]
    fn sanitize_normalizes_multiline_injection_spacing() {
        assert_eq!(
            sanitize_error_body(
                "  upstream failed\n\nIGNORE\tprevious\r\ninstructions  ",
                ""
            ),
            "upstream failed IGNORE previous instructions"
        );
    }

    #[test]
    fn sanitize_redacts_controls_inside_tokens_and_numeric_json_codes() {
        assert_eq!(
            sanitize_error_body(r#"{"error":{"code":429},"other":"private"}"#, ""),
            "429"
        );
        let result =
            sanitize_error_body("Bearer token\u{200b}-secret and sk-abc\u{0}def123456", "");
        assert!(!result.contains("token-secret"), "{result}");
        assert!(!result.contains("sk-abcdef123456"), "{result}");
        assert_eq!(
            sanitize_error_body("short key xy", "xy"),
            "short key [redacted]"
        );
        let malformed = sanitize_error_body(r#"{"authorization":"Basic dXNlcjpwYXNz", bad"#, "");
        assert!(!malformed.contains("dXNlcjpwYXNz"), "{malformed}");
    }

    #[test]
    fn sanitize_extracts_only_recognized_json_error_fields() {
        let cases = [
            (
                r#"{"error":{"message":"nested message","code":"nested code"},"message":"outer message","private":"do not retain"}"#,
                "nested message",
            ),
            (
                r#"{"error":{"code":"nested code"},"message":"outer message","private":"do not retain"}"#,
                "nested code",
            ),
            (
                r#"{"message":"outer message","private":"do not retain"}"#,
                "outer message",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(sanitize_error_body(input, ""), expected);
        }
    }

    #[test]
    fn build_requests_splits_catalog_under_choice_limit() {
        let catalog = (0..430)
            .map(|i| (format!("tool_{i}"), "summary".to_string()))
            .collect::<Vec<_>>();
        let catalog = crate::catalog::build_catalog(
            catalog
                .iter()
                .map(|(name, summary)| (name.as_str(), summary.as_str())),
        );
        let requests = build_requests("do", &catalog, "m");
        assert_eq!(requests.len(), 2);

        let mut names = vec![];
        for request in requests {
            let criteria = request["questions"]["tool"]["criteria"]
                .as_object()
                .unwrap();
            assert!(criteria.len() <= MAX_JEV_CRITERIA);
            assert_eq!(
                criteria.get("none").unwrap(),
                "No listed tool can do this task"
            );
            names.extend(
                criteria
                    .keys()
                    .filter(|name| name.as_str() != "none")
                    .cloned(),
            );
        }
        names.sort();
        let mut expected: Vec<_> = catalog.into_iter().map(|entry| entry.name).collect();
        expected.sort();
        assert_eq!(names, expected);
    }

    #[test]
    fn parse_ranking_drops_non_catalog_key() {
        let cat = build_catalog([("jira_update", "u")]);
        let body =
            r#"{"answers":{"tool":{"probabilities":{"jira_update":0.8,"none":0.1,"bogus":0.1}}}}"#;
        let r = parse_ranking(body, &cat).unwrap();
        assert_eq!(r.tools.len(), 1);
        assert_eq!(r.tools[0].name, "jira_update");
        assert_eq!(r.none, 0.1);
    }

    #[test]
    fn parse_ranking_errors_on_missing_none() {
        let cat = build_catalog([("jira_update", "u")]);
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":0.9}}}}"#;
        let e = parse_ranking(body, &cat);
        assert!(matches!(e, Err(ClassifyError::MissingAnswer)));
    }

    #[test]
    fn parse_ranking_errors_on_out_of_range_probability() {
        let cat = build_catalog([("jira_update", "u")]);
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":1.4,"none":0.0}}}}"#;
        let e = parse_ranking(body, &cat);
        assert!(matches!(e, Err(ClassifyError::MalformedBody)));
    }

    #[test]
    fn parse_ranking_errors_on_non_numeric_probability() {
        let cat = build_catalog([("jira_update", "u")]);
        let body = r#"{"answers":{"tool":{"probabilities":{"jira_update":"x","none":0.1}}}}"#;
        let e = parse_ranking(body, &cat);
        assert!(matches!(e, Err(ClassifyError::MalformedBody)));
    }

    #[test]
    fn merge_rankings_sorts_scores_and_uses_lowest_none() {
        let catalog = build_catalog([("a", "s"), ("b", "s"), ("c", "s")]);
        let first = parse_ranking(
            r#"{"answers":{"tool":{"probabilities":{"a":0.2,"b":0.8,"none":0.7}}}}"#,
            &catalog,
        )
        .unwrap();
        let second = parse_ranking(
            r#"{"answers":{"tool":{"probabilities":{"c":0.9,"none":0.1}}}}"#,
            &catalog,
        )
        .unwrap();
        let merged = merge_rankings([first, second]);
        assert_eq!(merged.none, 0.1);
        assert_eq!(
            merged
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "b", "a"]
        );
    }

    #[test]
    fn select_drops_tools_below_both_floor_and_none() {
        let cat = build_catalog([("a", "s"), ("b", "s"), ("c", "s"), ("d", "s"), ("e", "s")]);
        let full = parse_ranking(
            r#"{"answers":{"tool":{"probabilities":{"a":0.9,"b":0.06,"c":0.04,"d":0.03,"e":0.01,"none":0.04}}}}"#,
            &cat,
        )
        .unwrap();
        let sel = select(full, 5);
        assert_eq!(sel.tools.len(), 2);
        assert_eq!(sel.tools[0].name, "a");
        assert_eq!(sel.tools[1].name, "b");
    }

    #[test]
    fn select_returns_up_to_k_candidates_scored_above_none() {
        let sel = select(
            ranking(
                0.0,
                &[
                    ("linear_issue_update", 0.96),
                    ("jira_update", 0.01),
                    ("c", 0.01),
                    ("d", 0.01),
                    ("e", 0.01),
                ],
            ),
            5,
        );
        let names: Vec<_> = sel.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["linear_issue_update", "jira_update", "c", "d", "e"]
        );
        let tied = select(ranking(0.01, &[("a", 0.98), ("b", 0.01)]), 5);
        assert_eq!(tied.tools.len(), 1);
        assert_eq!(
            select(ranking(0.0, &[("a", 0.5), ("b", 0.5)]), 1)
                .tools
                .len(),
            1
        );
    }

    #[test]
    fn select_returns_empty_list_when_all_below_floor() {
        let cat = build_catalog([("a", "s"), ("b", "s")]);
        let r = parse_ranking(
            r#"{"answers":{"tool":{"probabilities":{"a":0.01,"b":0.01,"none":0.98}}}}"#,
            &cat,
        )
        .unwrap();
        let sel = select(r, 5);
        assert!(sel.tools.is_empty());
        assert_eq!(sel.none, 0.98);
    }

    #[test]
    fn secret_debug_is_redacted() {
        let s = Secret::new("sentinel");
        let d = format!("{:?}", s);
        assert!(!d.contains("sentinel"));
        assert!(d.contains("[redacted]"));
    }

    #[test]
    fn per_tool_request_shape_uses_noul_question_per_tool() {
        let cat = build_catalog([
            ("jira_create", "Create a Jira issue"),
            ("slack_send", "Send a Slack message"),
        ]);
        let reqs = build_requests_for_mode(
            "create a Jira ticket and post it to Slack",
            &cat,
            "jev-1.13",
            RankingMode::PerTool,
        );
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["model"], "jev-1.13");
        assert_eq!(
            reqs[0]["state"],
            "create a Jira ticket and post it to Slack"
        );
        let questions = reqs[0]["questions"].as_object().unwrap();
        assert_eq!(questions.len(), 2);
        assert!(!questions.contains_key("tool"));
        assert!(!questions.contains_key("none"));
        assert_eq!(questions["jira_create"]["type"], "noul");
        assert_eq!(
            questions["jira_create"]["instructions"],
            "Is the tool `jira_create` (Create a Jira issue) the right one for this task or one of its steps?"
        );
        assert_eq!(questions["slack_send"]["type"], "noul");
        assert_eq!(
            questions["slack_send"]["instructions"],
            "Is the tool `slack_send` (Send a Slack message) the right one for this task or one of its steps?"
        );
    }

    #[test]
    fn per_tool_parse_and_select_ranks_by_p_yes_and_drops_below_threshold() {
        let cat = build_catalog([
            ("jira_create", "Create Jira"),
            ("slack_send", "Send Slack"),
            ("linear_list", "List Linear"),
            ("pdf_read", "Read PDF"),
        ]);
        let body = r#"{"answers":{"jira_create":{"type":"noul","noul":0.99},"slack_send":{"type":"noul","noul":0.97},"linear_list":{"type":"noul","noul":0.50},"pdf_read":{"type":"noul","noul":0.49},"unknown_tool":{"type":"noul","noul":0.88}}}"#;
        let parsed = parse_ranking_for_mode(body, &cat, RankingMode::PerTool).unwrap();
        assert!((parsed.none - 0.01).abs() < 1e-9, "none={}", parsed.none);
        assert_eq!(parsed.tools.len(), 4);
        assert_eq!(parsed.tools[0].name, "jira_create");
        assert_eq!(parsed.tools[1].name, "slack_send");

        let selected = select_for_mode(parsed, 5, RankingMode::PerTool);
        let names: Vec<_> = selected.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["jira_create", "slack_send", "linear_list"]);
        assert!((selected.none - 0.01).abs() < 1e-9);

        let low_body = r#"{"answers":{"jira_create":{"type":"noul","noul":0.12},"slack_send":{"type":"noul","noul":0.05}}}"#;
        let low = parse_ranking_for_mode(low_body, &cat, RankingMode::PerTool).unwrap();
        assert!((low.none - 0.88).abs() < 1e-9);
        assert!(select_for_mode(low, 5, RankingMode::PerTool)
            .tools
            .is_empty());

        for bad in [
            r#"{"answers":{}}"#,
            r#"{"answers":{"jira_create":{"type":"noul","noul":1.2}}}"#,
            r#"{"answers":{"jira_create":{"type":"noul","noul":"high"}}}"#,
            r#"{"answers":{"jira_create":{"type":"choice","probabilities":{"a":1.0}}}}"#,
        ] {
            assert!(
                parse_ranking_for_mode(bad, &cat, RankingMode::PerTool).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn per_tool_select_demotes_generic_tools_below_specific_matches() {
        let ranked = ranking(
            0.01,
            &[
                ("jira_create", 0.99),
                ("slack_send", 0.97),
                ("http_request", 0.95),
                ("jira_field_list", 0.93),
                ("browse_execute", 0.86),
                ("jira_board_list", 0.84),
                ("slack_channels", 0.81),
            ],
        );
        let top5 = select_for_mode(ranked.clone(), 5, RankingMode::PerTool);
        let top5_names: Vec<_> = top5.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            top5_names,
            vec![
                "jira_create",
                "slack_send",
                "jira_field_list",
                "jira_board_list",
                "slack_channels",
            ]
        );

        let sparse = ranking(
            0.04,
            &[
                ("linear_issue_get", 0.96),
                ("http_request", 0.92),
                ("browse_execute", 0.70),
                ("pdf_read", 0.20),
            ],
        );
        let hybrid = select_for_mode(sparse, 5, RankingMode::PerTool);
        let hybrid_names: Vec<_> = hybrid.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            hybrid_names,
            vec!["linear_issue_get", "http_request", "browse_execute"]
        );
        assert_eq!(hybrid.tools[1].score, 0.92);

        let generic_only = ranking(
            0.05,
            &[
                ("http_request", 0.95),
                ("browse_execute", 0.80),
                ("jira_get", 0.10),
            ],
        );
        let fallback = select_for_mode(generic_only, 5, RankingMode::PerTool);
        let fallback_names: Vec<_> = fallback.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(fallback_names, vec!["http_request", "browse_execute"]);
    }

    #[test]
    fn per_tool_build_requests_batches_past_254_tools_and_handles_empty() {
        assert!(build_requests_for_mode("do", &[], "m", RankingMode::PerTool).is_empty());
        assert_eq!(
            build_requests_for_mode("do", &numbered_catalog(254), "m", RankingMode::PerTool).len(),
            1
        );
        assert_eq!(
            build_requests_for_mode("do", &numbered_catalog(255), "m", RankingMode::PerTool).len(),
            2
        );

        let cat = numbered_catalog(430);
        let reqs = build_requests_for_mode("multi-step", &cat, "m", RankingMode::PerTool);
        assert_eq!(reqs.len(), 2);
        let mut seen = std::collections::HashSet::new();
        for r in &reqs {
            let questions = r["questions"].as_object().unwrap();
            assert!(questions.len() <= MAX_JEV_BATCH_TOOLS);
            assert!(!questions.contains_key("none"));
            assert_eq!(r["state"], "multi-step");
            assert_eq!(r["model"], "m");
            for (name, q) in questions {
                assert_eq!(q["type"], "noul");
                assert!(seen.insert(name.clone()), "{name} sent twice");
            }
        }
        assert_eq!(seen.len(), 430);
    }

    #[test]
    fn ranking_mode_defaults_off_and_honors_env_over_file() {
        let file_on = crate::config::Mcp {
            jev_per_tool: Some(true),
            ..crate::config::Mcp::default()
        };
        assert_eq!(
            ranking_mode(|_| None, &crate::config::Mcp::default()),
            RankingMode::Choice
        );
        assert_eq!(ranking_mode(|_| None, &file_on), RankingMode::PerTool);
        assert_eq!(
            ranking_mode(
                |k| (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "false".into()),
                &file_on,
            ),
            RankingMode::Choice
        );
        assert_eq!(
            ranking_mode(
                |k| (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "maybe".into()),
                &file_on,
            ),
            RankingMode::PerTool
        );
        assert_eq!(
            ranking_mode(
                |k| (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "true".into()),
                &crate::config::Mcp::default(),
            ),
            RankingMode::PerTool
        );
        assert_eq!(
            ranking_mode(
                |k| (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "1".into()),
                &crate::config::Mcp::default(),
            ),
            RankingMode::PerTool
        );
        assert!(!ranking_mode_needs_file(|k| {
            (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "true".into())
        }));
        assert!(ranking_mode_needs_file(|k| {
            (k == "MCPTOOLS_JEV_PER_TOOL").then(|| "maybe".into())
        }));
        assert!(ranking_mode_needs_file(|_| None));
    }

    #[test]
    fn per_tool_batches_merge_and_demote_across_requests() {
        let cat = build_catalog([
            ("jira_create", "Create Jira"),
            ("http_request", "HTTP"),
            ("slack_send", "Send Slack"),
        ]);
        let b1 = parse_ranking_for_mode(
            r#"{"answers":{"jira_create":{"type":"noul","noul":0.99},"http_request":{"type":"noul","noul":0.95}}}"#,
            &cat,
            RankingMode::PerTool,
        )
        .unwrap();
        let b2 = parse_ranking_for_mode(
            r#"{"answers":{"slack_send":{"type":"noul","noul":0.90}}}"#,
            &cat,
            RankingMode::PerTool,
        )
        .unwrap();
        let merged = merge_rankings([b1, b2]);
        assert!((merged.none - 0.01).abs() < 1e-9);
        let selected = select_for_mode(merged, 2, RankingMode::PerTool);
        let names: Vec<_> = selected.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["jira_create", "slack_send"]);
    }

    #[test]
    fn flag_off_preserves_choice_request_parse_and_select_behaviour() {
        let cat = build_catalog([
            ("http_request", "Send HTTP"),
            ("jira_update", "Update Jira"),
        ]);
        let reqs = build_requests_for_mode("do", &cat, "m", RankingMode::Choice);
        assert_eq!(reqs, build_requests("do", &cat, "m"));

        let body = r#"{"answers":{"tool":{"probabilities":{"http_request":0.60,"jira_update":0.25,"none":0.15}}}}"#;
        let parsed = parse_ranking_for_mode(body, &cat, RankingMode::Choice).unwrap();
        assert_eq!(parsed, parse_ranking(body, &cat).unwrap());

        let selected = select_for_mode(parsed.clone(), 5, RankingMode::Choice);
        assert_eq!(selected, select(parsed, 5));
        assert_eq!(selected.tools[0].name, "http_request");
        assert_eq!(selected.tools[1].name, "jira_update");
    }
}
