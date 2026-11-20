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
pub const MAX_ERROR_BODY_BYTES: usize = 500;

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

pub fn truncate_body(body: &str, max_bytes: usize) -> String {
    let mut end = body.len().min(max_bytes);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body[..end].to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum ClassifyError {
    #[error("malformed response body")]
    MalformedBody,
    #[error("missing answer")]
    MissingAnswer,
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
pub const MAX_JEV_TOOLS: usize = 3;

pub fn select(ranking: crate::find_tools::Ranking, k: usize) -> crate::find_tools::Ranking {
    let mut tools: Vec<_> = ranking
        .tools
        .into_iter()
        .filter(|t| t.score >= MIN_PROBABILITY)
        .collect();
    let cap = k.min(MAX_JEV_TOOLS);
    if tools.len() > cap {
        tools.truncate(cap);
    }
    crate::find_tools::Ranking {
        none: ranking.none,
        tools,
    }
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
    fn truncate_body_caps_bytes_on_a_char_boundary() {
        let body = "é".repeat(400);
        let cut = truncate_body(&body, MAX_ERROR_BODY_BYTES);
        assert!(cut.len() <= MAX_ERROR_BODY_BYTES);
        assert!(body.starts_with(&cut));
        assert_eq!(truncate_body("short", MAX_ERROR_BODY_BYTES), "short");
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
    fn select_drops_below_floor_and_caps_at_max() {
        let cat = build_catalog([("a", "s"), ("b", "s"), ("c", "s"), ("d", "s"), ("e", "s")]);
        let full = parse_ranking(
            r#"{"answers":{"tool":{"probabilities":{"a":0.9,"b":0.06,"c":0.04,"d":0.03,"e":0.01,"none":0.0}}}}"#,
            &cat,
        )
        .unwrap();
        let sel = select(full, 5);
        assert_eq!(sel.tools.len(), 2);
        assert_eq!(sel.tools[0].name, "a");
        assert_eq!(sel.tools[1].name, "b");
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
}
