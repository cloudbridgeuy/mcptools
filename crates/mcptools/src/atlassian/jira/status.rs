use crate::prelude::*;
use futures::{stream, StreamExt, TryStreamExt};
use mcptools_core::atlassian::jira::status::{
    empty_result_hint, normalize_status, render_status_text, resolve_filters, resolve_pr_links,
    status_jql, PrLinks, StatusListOutput, StatusMap, StatusSourceError, STATUS_FIELDS,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Deserialize, JsonSchema, clap::Args)]
pub struct StatusArgs {
    #[arg(long)]
    #[schemars(description = "Assignee account or `me`. Default: me, applied when omitted.")]
    pub assignee: Option<String>,
    #[arg(long)]
    #[schemars(description = "Jira project key. No default; omitted means all projects.")]
    pub project: Option<String>,
    #[arg(long, action = clap::ArgAction::Set)]
    #[schemars(
        description = "Only issues not in the Done category. Default: true, applied when omitted; pass false to include done issues."
    )]
    pub open: Option<bool>,
    #[arg(long)]
    #[schemars(description = "Extra JQL, combined with the other filters using AND. No default.")]
    pub jql: Option<String>,
}

#[derive(Debug, clap::Subcommand)]
pub enum StatusCommands {
    List(StatusOptions),
}

#[derive(Debug, clap::Args)]
pub struct StatusOptions {
    #[command(flatten)]
    pub args: StatusArgs,
    #[arg(long)]
    pub json: bool,
}

pub async fn handler(command: StatusCommands, config: &super::super::JiraConfig) -> Result<()> {
    let StatusCommands::List(options) = command;
    let output = list(&options.args, config).await?;
    if options.json {
        std::println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        std::println!("{}", render_status_text(&output));
    }
    Ok(())
}

pub async fn list(
    args: &StatusArgs,
    config: &super::super::JiraConfig,
) -> Result<StatusListOutput> {
    let client = super::super::create_jira_client(config)?;
    let map = crate::config::atlassian()?.jira.status_map;
    list_with_client(args, &client, &config.base_url, &map).await
}

async fn list_with_client(
    args: &StatusArgs,
    client: &reqwest::Client,
    base: &str,
    map: &StatusMap,
) -> Result<StatusListOutput> {
    let (filters, defaults) = resolve_filters(
        args.assignee.as_deref(),
        args.open,
        args.project.as_deref(),
        args.jql.as_deref(),
    );
    let jql = status_jql(
        &filters.assignee,
        filters.project.as_deref(),
        filters.open,
        filters.jql.as_deref(),
    )
    .map_err(|e| eyre!(e))?;
    let mut cursor: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut ids = BTreeMap::new();
    let mut issues = Vec::new();
    let mut sprint_field = None;
    loop {
        let mut request = client
            .get(format!(
                "{}/rest/api/3/search/jql",
                base.trim_end_matches('/')
            ))
            .query(&[
                ("jql", jql.as_str()),
                ("maxResults", "100"),
                ("fields", STATUS_FIELDS),
                ("expand", "names"),
            ]);
        if let Some(token) = &cursor {
            request = request.query(&[("nextPageToken", token)]);
        }
        let page: Value = super::check_response(request.send().await?, "Jira search failed")
            .await?
            .json()
            .await?;
        if let Some(names) = page.get("names").and_then(Value::as_object) {
            sprint_field = names
                .iter()
                .find(|(_, name)| {
                    name.as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case("sprint"))
                })
                .map(|(id, _)| id.clone())
                .or(sprint_field);
        }
        let items = page
            .get("issues")
            .and_then(Value::as_array)
            .ok_or_else(|| eyre!("Jira search missing issues"))?;
        for item in items {
            let key = item
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| eyre!("Jira issue missing key"))?;
            if !keys.insert(key.to_string()) {
                return Err(eyre!("Jira search returned a repeated issue"));
            }
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                ids.insert(key.to_string(), id.to_string());
            }
            issues.push(item.clone());
        }
        let next = page.get("nextPageToken").and_then(Value::as_str);
        if page.get("isLast").and_then(Value::as_bool) == Some(true)
            || next.is_none() && page.get("isLast").and_then(Value::as_bool) != Some(false)
        {
            break;
        }
        let token = next
            .filter(|v| !v.is_empty())
            .ok_or_else(|| eyre!("Jira search missing continuation"))?;
        if items.is_empty() || !seen.insert(token.to_string()) {
            return Err(eyre!("Jira search pagination did not advance"));
        }
        cursor = Some(token.to_string());
    }
    let ids_or_keys = keys.clone();
    let results: Vec<(String, Value, Value)> =
        stream::iter(keys.into_iter().map(|key| async move {
            let mut url =
                reqwest::Url::parse(&format!("{}/rest/api/3/issue/", base.trim_end_matches('/')))?;
            url.path_segments_mut()
                .map_err(|_| eyre!("Invalid Jira base URL"))?
                .pop_if_empty()
                .push(&key)
                .push("transitions");
            let transitions: Value = super::check_response(
                client.get(url.clone()).send().await?,
                "Jira transitions failed",
            )
            .await?
            .json()
            .await?;
            url.path_segments_mut()
                .map_err(|_| eyre!("Invalid Jira base URL"))?
                .pop()
                .push("comment");
            let comments: Value = super::check_response(
                client
                    .get(url)
                    .query(&[("maxResults", "1"), ("orderBy", "-created")])
                    .send()
                    .await?,
                "Jira comments failed",
            )
            .await?
            .json()
            .await?;
            Ok::<_, color_eyre::Report>((key, transitions, comments))
        }))
        .buffer_unordered(4)
        .try_collect()
        .await?;
    let fetched: Vec<(String, PrLinks, Vec<StatusSourceError>)> =
        stream::iter(ids_or_keys.into_iter().map(|key| {
            let id = ids.get(&key).cloned();
            async move {
                let (links, errors) = fetch_pr_links(client, base, &key, id.as_deref()).await;
                (key, links, errors)
            }
        }))
        .buffer_unordered(4)
        .collect()
        .await;
    let mut pr_links = BTreeMap::new();
    let mut source_errors = Vec::new();
    for (key, links, errors) in fetched {
        pr_links.insert(key, links);
        source_errors.extend(errors);
    }
    source_errors.sort_by(|a, b| (&a.key, &a.source).cmp(&(&b.key, &b.source)));
    let mut transitions = BTreeMap::new();
    let mut comments = BTreeMap::new();
    for (key, moves, comment) in results {
        transitions.insert(key.clone(), moves);
        comments.insert(key, comment);
    }
    let nodes = normalize_status(
        base,
        issues,
        &transitions,
        &comments,
        map,
        sprint_field.as_deref(),
        &pr_links,
    )
    .map_err(|e| eyre!(e))?;
    let hint = nodes
        .is_empty()
        .then(|| empty_result_hint(defaults))
        .flatten();
    Ok(StatusListOutput {
        filters,
        nodes,
        hint,
        source_errors,
    })
}

async fn fetch_json(request: reqwest::RequestBuilder, context: &str) -> Result<Value> {
    Ok(super::check_response(request.send().await?, context)
        .await?
        .json()
        .await?)
}

async fn fetch_pr_links(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    id: Option<&str>,
) -> (PrLinks, Vec<StatusSourceError>) {
    let base = base.trim_end_matches('/');
    let mut errors = Vec::new();
    let mut record = |source: &str, error: color_eyre::Report| {
        errors.push(StatusSourceError {
            key: key.to_string(),
            source: source.to_string(),
            message: error.to_string(),
        })
    };
    let mut dev_status = None;
    if let Some(id) = id {
        let request = client
            .get(format!("{base}/rest/dev-status/latest/issue/detail"))
            .query(&[
                ("issueId", id),
                ("applicationType", "GitHub"),
                ("dataType", "pullrequest"),
            ]);
        match fetch_json(request, "Jira dev-status failed").await {
            Ok(value) => dev_status = Some(value),
            Err(error) => record("dev-status", error),
        }
    }
    let mut remote_links = None;
    if resolve_pr_links(dev_status.as_ref(), None).refs.is_empty() {
        let url = reqwest::Url::parse(&format!("{base}/rest/api/3/issue/"))
            .ok()
            .and_then(|mut url| {
                url.path_segments_mut()
                    .ok()?
                    .pop_if_empty()
                    .push(key)
                    .push("remotelink");
                Some(url)
            });
        match url {
            Some(url) => match fetch_json(client.get(url), "Jira remote links failed").await {
                Ok(value) => remote_links = Some(value),
                Err(error) => record("remote-links", error),
            },
            None => record("remote-links", eyre!("Invalid Jira base URL")),
        }
    }
    (
        resolve_pr_links(dev_status.as_ref(), remote_links.as_ref()),
        errors,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        matchers::{method, path, query_param},
        Mock, MockServer, ResponseTemplate,
    };

    #[tokio::test]
    async fn pages_and_fetches_details_without_live_jira() {
        let server = MockServer::start().await;
        let fixture: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../core/tests/fixtures/jira_status_input.json"
        )))
        .unwrap();
        let issues = fixture["issues"].as_array().unwrap();
        Mock::given(method("GET")).and(path("/rest/api/3/search/jql")).and(query_param("jql", "assignee = currentUser() AND statusCategory != Done"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"issues": &issues[..2], "isLast":false, "nextPageToken":"next", "names":{"customfield_10020":"Sprint"}}))).up_to_n_times(1).expect(1).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/rest/api/3/search/jql"))
            .and(query_param("nextPageToken", "next"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"issues": &issues[2..], "isLast":true})),
            )
            .expect(1)
            .mount(&server)
            .await;
        for n in 1..=4 {
            let key = format!("ENG-{n}");
            Mock::given(method("GET"))
                .and(path(format!("/rest/api/3/issue/{key}/transitions")))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(&fixture["transitions"][&key]),
                )
                .expect(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/rest/api/3/issue/{key}/comment")))
                .and(query_param("orderBy", "-created"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&fixture["comments"][&key]))
                .expect(1)
                .mount(&server)
                .await;
        }
        let args = StatusArgs {
            assignee: None,
            project: None,
            open: None,
            jql: None,
        };
        let map = serde_json::from_value(fixture["map"].clone()).unwrap();
        let result = list_with_client(&args, &reqwest::Client::new(), &server.uri(), &map)
            .await
            .unwrap();
        assert_eq!(result.nodes.len(), 4);
        assert_eq!(result.nodes[0].key, "ENG-1");
        assert!(result.nodes[0].transitions[0].has_screen);
        server.verify().await;
    }

    #[tokio::test]
    async fn rejects_repeated_pagination_tokens() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/rest/api/3/search/jql"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"issues":[],"isLast":false,"nextPageToken":"stuck"}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let args = StatusArgs {
            assignee: None,
            project: None,
            open: None,
            jql: None,
        };
        assert!(list_with_client(
            &args,
            &reqwest::Client::new(),
            &server.uri(),
            &StatusMap::new()
        )
        .await
        .is_err());
        server.verify().await;
    }
    #[tokio::test]
    async fn rejects_repeated_nonempty_page_token() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/rest/api/3/search/jql"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"issues":[{"key":"ENG-1"}],"isLast":false,"nextPageToken":"same"})))
            .up_to_n_times(1).expect(1).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/rest/api/3/search/jql"))
            .and(query_param("nextPageToken", "same"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"issues":[{"key":"ENG-2"}],"isLast":false,"nextPageToken":"same"})))
            .expect(1).mount(&server).await;
        let args = StatusArgs {
            assignee: None,
            project: None,
            open: None,
            jql: None,
        };
        let error = list_with_client(
            &args,
            &reqwest::Client::new(),
            &server.uri(),
            &StatusMap::new(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("pagination did not advance"));
        server.verify().await;
    }

    async fn mount_issue_details(server: &MockServer, fixture: &Value, key: &str) {
        Mock::given(method("GET"))
            .and(path(format!("/rest/api/3/issue/{key}/transitions")))
            .respond_with(ResponseTemplate::new(200).set_body_json(&fixture["transitions"][key]))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/rest/api/3/issue/{key}/comment")))
            .respond_with(ResponseTemplate::new(200).set_body_json(&fixture["comments"][key]))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn populates_pr_refs_from_dev_status_and_remote_links_with_isolated_failures() {
        let server = MockServer::start().await;
        let fixture: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../core/tests/fixtures/jira_status_input.json"
        )))
        .unwrap();
        let mut issues = fixture["issues"].as_array().unwrap().clone();
        for (issue, id) in issues.iter_mut().zip(["10004", "10002", "10003", "10001"]) {
            issue["id"] = serde_json::json!(id);
        }
        let keys: Vec<String> = issues
            .iter()
            .map(|i| i["key"].as_str().unwrap().to_string())
            .collect();
        Mock::given(method("GET"))
            .and(path("/rest/api/3/search/jql"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"issues": issues, "isLast":true})),
            )
            .mount(&server)
            .await;
        for key in &keys {
            mount_issue_details(&server, &fixture, key).await;
        }
        let dev_for = |id: &str, body: ResponseTemplate| {
            Mock::given(method("GET"))
                .and(path("/rest/dev-status/latest/issue/detail"))
                .and(query_param("issueId", id))
                .and(query_param("applicationType", "GitHub"))
                .and(query_param("dataType", "pullrequest"))
                .respond_with(body)
        };
        let dev_ok = serde_json::json!({"detail":[{"pullRequests":[{"url":"https://github.com/acme/api/pull/12"}]}]});
        dev_for("10001", ResponseTemplate::new(200).set_body_json(&dev_ok))
            .mount(&server)
            .await;
        let dev_empty = serde_json::json!({"detail":[]});
        for id in ["10002", "10003"] {
            dev_for(id, ResponseTemplate::new(200).set_body_json(&dev_empty))
                .mount(&server)
                .await;
        }
        dev_for("10004", ResponseTemplate::new(500))
            .mount(&server)
            .await;
        let remote = |key: &str, body: ResponseTemplate| {
            Mock::given(method("GET"))
                .and(path(format!("/rest/api/3/issue/{key}/remotelink")))
                .respond_with(body)
        };
        remote(
            "ENG-1",
            ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        )
        .mount(&server)
        .await;
        remote(
            "ENG-2",
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!([{"object":{"url":"https://github.com/acme/web/pull/7"}}]),
            ),
        )
        .mount(&server)
        .await;
        remote("ENG-3", ResponseTemplate::new(403))
            .mount(&server)
            .await;
        remote(
            "ENG-4",
            ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
        )
        .mount(&server)
        .await;
        let args = StatusArgs {
            assignee: None,
            project: None,
            open: None,
            jql: None,
        };
        let map = serde_json::from_value(fixture["map"].clone()).unwrap();
        let result = list_with_client(&args, &reqwest::Client::new(), &server.uri(), &map)
            .await
            .unwrap();
        let node = |key: &str| result.nodes.iter().find(|n| n.key == key).unwrap();
        assert_eq!(node("ENG-1").pr_refs_source, "dev-status");
        assert_eq!(
            node("ENG-1").pr_refs[0].url,
            "https://github.com/acme/api/pull/12"
        );
        assert_eq!(node("ENG-2").pr_refs_source, "remote-links");
        assert_eq!(
            node("ENG-2").pr_refs[0].url,
            "https://github.com/acme/web/pull/7"
        );
        assert_eq!(node("ENG-3").pr_refs_source, "none");
        assert_eq!(node("ENG-4").pr_refs_source, "none");
        let mut errored: Vec<_> = result
            .source_errors
            .iter()
            .map(|e| (e.key.as_str(), e.source.as_str()))
            .collect();
        errored.sort();
        assert_eq!(
            errored,
            [("ENG-3", "remote-links"), ("ENG-4", "dev-status")]
        );
    }
}
