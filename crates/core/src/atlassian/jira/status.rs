use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const STATUS_FIELDS: &str =
    "summary,issuetype,priority,status,assignee,updated,created,parent,issuelinks,comment,*all";
pub type StatusMap = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusListOutput {
    pub filters: StatusFilters,
    pub nodes: Vec<StatusRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_errors: Vec<StatusSourceError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusSourceError {
    pub key: String,
    pub source: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusFilters {
    pub assignee: String,
    pub open: bool,
    pub project: Option<String>,
    pub jql: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedDefaults {
    pub assignee: bool,
    pub open: bool,
}

pub fn resolve_filters(
    assignee: Option<&str>,
    open: Option<bool>,
    project: Option<&str>,
    jql: Option<&str>,
) -> (StatusFilters, AppliedDefaults) {
    let filters = StatusFilters {
        assignee: assignee.unwrap_or("me").to_string(),
        open: open.unwrap_or(true),
        project: project.map(str::to_string),
        jql: jql.map(str::to_string),
    };
    let defaults = AppliedDefaults {
        assignee: assignee.is_none(),
        open: open.is_none(),
    };
    (filters, defaults)
}

pub fn empty_result_hint(defaults: AppliedDefaults) -> Option<String> {
    let widen = match (defaults.assignee, defaults.open) {
        (false, false) => return None,
        (true, true) => {
            "open: false to include done issues, and pass assignee to search another person"
        }
        (false, true) => "open: false to include done issues",
        (true, false) => "pass assignee to search someone other than me",
    };
    let applied = match (defaults.assignee, defaults.open) {
        (true, true) => "assignee = me and open = true were applied by default",
        (true, false) => "assignee = me was applied by default",
        _ => "open = true was applied by default",
    };
    Some(format!("No issues found; {applied}. Widen with {widen}."))
}

pub fn render_status_text(output: &StatusListOutput) -> String {
    let filters = &output.filters;
    let mut lines = vec![format!(
        "filters: assignee={} open={} project={} jql={}",
        filters.assignee,
        filters.open,
        filters.project.as_deref().unwrap_or("-"),
        filters.jql.as_deref().unwrap_or("-")
    )];
    if let Some(hint) = &output.hint {
        lines.push(format!("hint: {hint}"));
    }
    lines.extend(
        output
            .nodes
            .iter()
            .map(|node| format!("{} [{}] {}", node.key, node.status.name, node.summary)),
    );
    lines.join("\n")
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusRecord {
    pub key: String,
    pub url: String,
    pub summary: String,
    #[serde(rename = "type")]
    pub issue_type: Option<String>,
    pub priority: Option<String>,
    pub status: StatusState,
    pub normalized_status: String,
    pub unknown_status: bool,
    pub assignee: Option<StatusPerson>,
    pub updated: String,
    pub created: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sprint: Vec<StatusSprint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
    pub transitions: Vec<StatusTransition>,
    pub links: Vec<StatusLink>,
    pub pr_refs: Vec<StatusPr>,
    pub pr_refs_source: String,
    pub last_comment: Option<StatusComment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StatusState {
    pub name: String,
    pub category: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusPerson {
    pub account_id: Option<String>,
    pub display_name: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StatusSprint {
    pub id: u64,
    pub name: String,
    pub state: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusTransition {
    pub id: String,
    pub name: String,
    pub to_status: String,
    pub has_screen: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StatusLink {
    #[serde(rename = "type")]
    pub kind: String,
    pub key: String,
    pub status: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusPr {
    pub url: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StatusComment {
    pub author: Option<String>,
    pub at: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrLinks {
    pub refs: Vec<StatusPr>,
    pub source: &'static str,
}

impl Default for PrLinks {
    fn default() -> Self {
        Self {
            refs: Vec::new(),
            source: "none",
        }
    }
}

fn github_pull_url(url: &str) -> Option<StatusPr> {
    let url = reqwest::Url::parse(url).ok()?;
    let segments: Vec<_> = url.path_segments()?.collect();
    let valid = url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.username().is_empty()
        && url.password().is_none()
        && segments.len() >= 4
        && segments[2] == "pull"
        && !segments[0].is_empty()
        && !segments[1].is_empty();
    let number = segments.get(3)?.parse::<u64>().ok().filter(|n| *n > 0)?;
    valid.then(|| StatusPr {
        url: format!(
            "https://github.com/{}/{}/pull/{number}",
            segments[0], segments[1]
        ),
    })
}

fn dedup(urls: impl Iterator<Item = StatusPr>) -> Vec<StatusPr> {
    let mut seen = std::collections::BTreeSet::new();
    urls.filter(|pr| seen.insert(pr.url.clone())).collect()
}

fn dev_status_refs(payload: &Value) -> Vec<StatusPr> {
    dedup(
        payload
            .get("detail")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|detail| detail.get("pullRequests").and_then(Value::as_array))
            .flatten()
            .filter_map(|pr| github_pull_url(pr.get("url")?.as_str()?)),
    )
}

fn remote_link_refs(payload: &Value) -> Vec<StatusPr> {
    dedup(
        payload
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| github_pull_url(link.pointer("/object/url")?.as_str()?)),
    )
}

pub fn resolve_pr_links(dev_status: Option<&Value>, remote_links: Option<&Value>) -> PrLinks {
    let from_dev = dev_status.map(dev_status_refs).unwrap_or_default();
    if !from_dev.is_empty() {
        return PrLinks {
            refs: from_dev,
            source: "dev-status",
        };
    }
    let from_links = remote_links.map(remote_link_refs).unwrap_or_default();
    if !from_links.is_empty() {
        return PrLinks {
            refs: from_links,
            source: "remote-links",
        };
    }
    PrLinks::default()
}

pub fn status_jql(
    assignee: &str,
    project: Option<&str>,
    open: bool,
    jql: Option<&str>,
) -> Result<String, String> {
    fn quoted(value: &str) -> Result<String, String> {
        let value = value.trim();
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err("Status filters must not be blank or contain control characters".into());
        }
        Ok(format!(
            "\"{}\"",
            value.replace('\\', "\\\\").replace('"', "\\\"")
        ))
    }
    let assignee = if assignee.trim().eq_ignore_ascii_case("me") {
        "currentUser()".to_string()
    } else {
        quoted(assignee)?
    };
    let mut parts = vec![format!("assignee = {assignee}")];
    if let Some(project) = project {
        parts.push(format!("project = {}", quoted(project)?));
    }
    if open {
        parts.push("statusCategory != Done".into());
    }
    if let Some(jql) = jql {
        if jql.trim().is_empty() {
            return Err("JQL must not be blank".into());
        }
        parts.push(format!("({})", jql.trim()));
    }
    Ok(parts.join(" AND "))
}

fn text<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn category(value: &Value) -> Result<&str, String> {
    match text(value, "/statusCategory/key") {
        "new" | "undefined" => Ok("todo"),
        "indeterminate" => Ok("in_progress"),
        "done" => Ok("done"),
        _ => Err("Jira issue has unknown status category".into()),
    }
}

fn comment_text(value: &Value, output: &mut String) {
    if let Some(text) = value.as_str() {
        output.push_str(text);
        return;
    }
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        output.push_str(text);
    }
    if let Some(content) = value.get("content").and_then(Value::as_array) {
        for item in content {
            comment_text(item, output);
        }
    }
}

pub fn normalize_status(
    base_url: &str,
    issues: Vec<Value>,
    transitions: &BTreeMap<String, Value>,
    comments: &BTreeMap<String, Value>,
    status_map: &StatusMap,
    sprint_field: Option<&str>,
    pr_links: &BTreeMap<String, PrLinks>,
) -> Result<Vec<StatusRecord>, String> {
    let mut nodes = Vec::new();
    for issue in issues {
        let key = text(&issue, "/key");
        if key.is_empty() {
            return Err("Jira issue is missing key".into());
        }
        let fields = issue.get("fields").ok_or("Jira issue is missing fields")?;
        let state = fields.get("status").ok_or("Jira issue is missing status")?;
        let name = text(state, "/name");
        let project = text(fields, "/project/key");
        let normalized = status_map.get(project).and_then(|m| m.get(name));
        let mut moves = transitions.get(key).and_then(|v| v.get("transitions")).and_then(Value::as_array).ok_or("Jira transitions missing")?.iter().map(|v| json!({"id":v["id"],"name":v["name"],"toStatus":v["to"]["name"],"hasScreen":v["hasScreen"].as_bool().unwrap_or(false)})).collect::<Vec<_>>();
        moves.sort_by_key(|v| (text(v, "/id").to_owned(), text(v, "/name").to_owned()));
        let mut links = Vec::new();
        for link in fields
            .get("issuelinks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for (direction, label) in [("outwardIssue", "outward"), ("inwardIssue", "inward")] {
                if let Some(other) = link.get(direction) {
                    links.push(json!({"type":link["type"][label],"key":other["key"],"status":other["fields"]["status"]["name"]}));
                }
            }
        }
        links.sort_by_key(|v| {
            (
                text(v, "/type").to_owned(),
                text(v, "/key").to_owned(),
                text(v, "/status").to_owned(),
            )
        });
        let comment = comments.get(key).and_then(|v| v.get("comments")).and_then(Value::as_array).ok_or("Jira comments missing")?.first().map(|c| {
            let mut body = String::new();
            comment_text(&c["body"], &mut body);
            json!({"author":c["author"]["displayName"],"at":c["created"],"excerpt":body.chars().take(200).collect::<String>()})
        });
        let links_for_pr = pr_links.get(key).cloned().unwrap_or_default();
        let mut record = json!({"key":key,"url":format!("{}/browse/{key}",base_url.trim_end_matches('/')),"summary":fields["summary"],"type":fields["issuetype"]["name"],"priority":fields["priority"]["name"],"status":{"name":name,"category":category(state)?},"normalizedStatus":normalized.map(String::as_str).unwrap_or(name),"unknownStatus":normalized.is_none(),"assignee":fields["assignee"],"updated":fields["updated"],"created":fields["created"],"transitions":moves,"links":links,"prRefs":links_for_pr.refs,"prRefsSource":links_for_pr.source,"lastComment":comment});
        if let Some(parent) = fields.pointer("/parent/key").and_then(Value::as_str) {
            record["parentKey"] = json!(parent);
        }
        if let Some(sprint) = sprint_field
            .and_then(|id| fields.get(id))
            .filter(|v| !v.is_null())
        {
            record["sprint"] = sprint.clone();
        }
        nodes.push(
            serde_json::from_value::<StatusRecord>(record)
                .map_err(|e| format!("Invalid Jira issue {key}: {e}"))?,
        );
    }
    nodes.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_records_are_complete_and_deterministic() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/jira_status_input.json"
        ))
        .unwrap();
        let expected: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/jira_status_expected.json"
        ))
        .unwrap();
        let issues = fixture["issues"].as_array().unwrap().clone();
        let transitions = serde_json::from_value(fixture["transitions"].clone()).unwrap();
        let comments = serde_json::from_value(fixture["comments"].clone()).unwrap();
        let map = serde_json::from_value(fixture["map"].clone()).unwrap();
        for _ in 0..2 {
            let output = normalize_status(
                "https://jira.example",
                issues.clone(),
                &transitions,
                &comments,
                &map,
                Some("customfield_10020"),
                &BTreeMap::new(),
            )
            .unwrap();
            assert_eq!(json!({ "nodes": output }), expected);
        }
    }

    #[test]
    fn jql_quotes_filters_and_preserves_extra_expression() {
        assert_eq!(status_jql("abc\"def", Some("ENG"), true, Some("priority = High OR priority = Low")).unwrap(), "assignee = \"abc\\\"def\" AND project = \"ENG\" AND statusCategory != Done AND (priority = High OR priority = Low)");
        assert_eq!(
            status_jql("me", None, false, None).unwrap(),
            "assignee = currentUser()"
        );
        assert!(status_jql(" ", None, false, None).is_err());
    }

    fn output(defaults: AppliedDefaults, nodes: Vec<StatusRecord>) -> StatusListOutput {
        let (filters, _) = resolve_filters(None, None, Some("VIT"), Some("key = VIT-1"));
        StatusListOutput {
            filters,
            hint: nodes
                .is_empty()
                .then(|| empty_result_hint(defaults))
                .flatten(),
            nodes,
            source_errors: Vec::new(),
        }
    }

    #[test]
    fn filters_echo_effective_values_and_flag_defaults() {
        let (filters, defaults) = resolve_filters(None, None, None, None);
        assert_eq!(
            serde_json::to_value(&filters).unwrap(),
            json!({"assignee":"me","open":true,"project":null,"jql":null})
        );
        assert_eq!(
            defaults,
            AppliedDefaults {
                assignee: true,
                open: true
            }
        );
        let (filters, defaults) =
            resolve_filters(Some("bob"), Some(false), Some("VIT"), Some("key = VIT-1"));
        assert_eq!(
            serde_json::to_value(&filters).unwrap(),
            json!({"assignee":"bob","open":false,"project":"VIT","jql":"key = VIT-1"})
        );
        assert_eq!(
            defaults,
            AppliedDefaults {
                assignee: false,
                open: false
            }
        );
        let (_, defaults) = resolve_filters(Some("me"), None, None, None);
        assert_eq!(
            defaults,
            AppliedDefaults {
                assignee: false,
                open: true
            }
        );
    }

    #[test]
    fn hint_only_when_a_default_was_applied() {
        let none = AppliedDefaults {
            assignee: false,
            open: false,
        };
        assert_eq!(empty_result_hint(none), None);
        let open = empty_result_hint(AppliedDefaults {
            assignee: false,
            open: true,
        })
        .unwrap();
        assert!(open.contains("open: false") && !open.contains("assignee"));
        let assignee = empty_result_hint(AppliedDefaults {
            assignee: true,
            open: false,
        })
        .unwrap();
        assert!(assignee.contains("assignee") && !assignee.contains("open: false"));
        let both = empty_result_hint(AppliedDefaults {
            assignee: true,
            open: true,
        })
        .unwrap();
        assert!(both.contains("open: false") && both.contains("assignee"));
    }

    #[test]
    fn output_serializes_filters_and_hint_only_when_empty() {
        let both = AppliedDefaults {
            assignee: true,
            open: true,
        };
        let empty = serde_json::to_value(output(both, vec![])).unwrap();
        assert_eq!(empty["filters"]["project"], "VIT");
        assert!(empty["hint"].as_str().unwrap().contains("open: false"));
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/jira_status_input.json"
        ))
        .unwrap();
        let transitions = serde_json::from_value(fixture["transitions"].clone()).unwrap();
        let comments = serde_json::from_value(fixture["comments"].clone()).unwrap();
        let map = serde_json::from_value(fixture["map"].clone()).unwrap();
        let nodes = normalize_status(
            "https://jira.example",
            fixture["issues"].as_array().unwrap().clone(),
            &transitions,
            &comments,
            &map,
            None,
            &BTreeMap::new(),
        )
        .unwrap();
        let full = serde_json::to_value(output(both, nodes)).unwrap();
        assert!(full.get("hint").is_none());
        assert!(full["filters"].is_object());
    }

    #[test]
    fn text_output_shows_filters_and_hint() {
        let both = AppliedDefaults {
            assignee: true,
            open: true,
        };
        let text = render_status_text(&output(both, vec![]));
        assert!(text.contains("filters: assignee=me open=true project=VIT jql=key = VIT-1"));
        assert!(text.contains("hint:") && text.contains("open: false"));
    }

    fn urls(links: &PrLinks) -> Vec<&str> {
        links.refs.iter().map(|r| r.url.as_str()).collect()
    }

    fn dev_status() -> Value {
        json!({"errors":[],"detail":[
            {"pullRequests":[
                {"id":"#12","url":"https://github.com/acme/api/pull/12","status":"OPEN"},
                {"id":"#13","url":"https://github.com/acme/web/pull/13/files"},
                {"id":"#14","url":"https://bitbucket.org/acme/api/pull-requests/14"},
                {"id":"#15"}
            ],"_instance":{"type":"GitHub"}},
            {"pullRequests":[{"url":"https://github.com/acme/api/pull/12"}]}
        ]})
    }

    fn remote_links() -> Value {
        json!([
            {"id":1,"object":{"url":"https://github.com/acme/api/pull/99","title":"x"}},
            {"id":2,"object":{"url":"https://github.com/acme/api/issues/5"}},
            {"id":3,"object":{"url":"https://example.com/github.com/acme/api/pull/7"}},
            {"id":4,"object":{"title":"no url"}},
            {"id":5},
            {"id":6,"object":{"url":"https://github.com/acme/api/pull/99#discussion"}}
        ])
    }

    #[test]
    fn dev_status_payload_yields_deduped_github_pulls() {
        let links = resolve_pr_links(Some(&dev_status()), None);
        assert_eq!(links.source, "dev-status");
        assert_eq!(
            urls(&links),
            [
                "https://github.com/acme/api/pull/12",
                "https://github.com/acme/web/pull/13"
            ]
        );
    }

    #[test]
    fn remote_links_payload_ignores_non_pull_urls_and_dedups() {
        let links = resolve_pr_links(None, Some(&remote_links()));
        assert_eq!(links.source, "remote-links");
        assert_eq!(urls(&links), ["https://github.com/acme/api/pull/99"]);
    }

    #[test]
    fn dev_status_wins_over_remote_links() {
        let links = resolve_pr_links(Some(&dev_status()), Some(&remote_links()));
        assert_eq!(links.source, "dev-status");
        assert_eq!(links.refs.len(), 2);
    }

    #[test]
    fn remote_links_back_up_empty_or_failed_dev_status() {
        let empty = json!({"errors":[],"detail":[]});
        assert_eq!(
            resolve_pr_links(Some(&empty), Some(&remote_links())).source,
            "remote-links"
        );
        assert_eq!(
            resolve_pr_links(None, Some(&remote_links())).source,
            "remote-links"
        );
    }

    #[test]
    fn missing_or_malformed_payloads_give_none() {
        for payload in [
            json!({}),
            json!([]),
            json!(null),
            json!({"detail":"x"}),
            json!({"detail":[{}]}),
            json!({"detail":[{"pullRequests":[1,null]}]}),
        ] {
            assert_eq!(
                resolve_pr_links(Some(&payload), Some(&payload)),
                PrLinks::default()
            );
        }
        assert_eq!(resolve_pr_links(None, None), PrLinks::default());
    }

    #[test]
    fn normalize_attaches_pr_links_by_key() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/jira_status_input.json"
        ))
        .unwrap();
        let transitions = serde_json::from_value(fixture["transitions"].clone()).unwrap();
        let comments = serde_json::from_value(fixture["comments"].clone()).unwrap();
        let map = serde_json::from_value(fixture["map"].clone()).unwrap();
        let mut pr_links = BTreeMap::new();
        pr_links.insert(
            "ENG-1".to_string(),
            resolve_pr_links(Some(&dev_status()), None),
        );
        let nodes = normalize_status(
            "https://jira.example",
            fixture["issues"].as_array().unwrap().clone(),
            &transitions,
            &comments,
            &map,
            None,
            &pr_links,
        )
        .unwrap();
        let eng1 = nodes.iter().find(|n| n.key == "ENG-1").unwrap();
        assert_eq!(eng1.pr_refs.len(), 2);
        assert_eq!(eng1.pr_refs_source, "dev-status");
        let eng2 = nodes.iter().find(|n| n.key == "ENG-2").unwrap();
        assert!(eng2.pr_refs.is_empty());
        assert_eq!(eng2.pr_refs_source, "none");
    }
}
