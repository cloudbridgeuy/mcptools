use clap::Args;
use colored::Colorize;
use mcptools_core::atlassian::jira::fields::{
    parse_create_fields, parse_edit_fields, parse_field_metadata, parse_issue_type,
    parse_screen_fields, resolve_custom_fields, FieldListOutput, FieldMeta, IssueTypeRef,
    ScreenField, ScreenKind,
};
use serde_json::Value;

use crate::atlassian::create_jira_client;
use crate::prelude::*;

#[derive(Debug, clap::Subcommand)]
pub enum FieldCommands {
    #[clap(name = "list")]
    List(FieldListOptions),
}

#[derive(Args, Debug, Clone)]
pub struct FieldListOptions {
    #[arg(long)]
    pub project: String,
    #[arg(long = "issue-type")]
    pub issue_type: String,
    #[arg(long, global = true)]
    pub json: bool,
}

pub async fn fetch_field_metadata(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<Vec<FieldMeta>> {
    let response = client
        .get(format!("{base_url}/rest/api/3/field"))
        .send()
        .await
        .map_err(|error| eyre!("Failed to fetch Jira fields: {error}"))?;
    let body: Value = super::check_response(response, "Failed to list Jira fields")
        .await?
        .json()
        .await
        .map_err(|error| eyre!("Failed to parse Jira fields: {error}"))?;
    Ok(parse_field_metadata(&body))
}

async fn fetch_all(client: &reqwest::Client, url: &str, key: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for _ in 0..1000 {
        let start_at = items.len();
        let response = client
            .get(url)
            .query(&[
                ("startAt", start_at.to_string()),
                ("maxResults", "100".into()),
            ])
            .send()
            .await
            .map_err(|error| eyre!("Failed to fetch Jira create metadata: {error}"))?;
        let page: Value = super::check_response(response, "Failed to read Jira create metadata")
            .await?
            .json()
            .await
            .map_err(|error| eyre!("Failed to parse Jira create metadata: {error}"))?;
        let batch = page
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| eyre!("Jira create metadata missing {key}"))?;
        items.extend(batch.iter().cloned());
        let total = page.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
        if batch.is_empty() || items.len() >= total {
            return Ok(items);
        }
    }
    Err(eyre!("Jira create metadata pagination exceeded 1000 pages"))
}

async fn fetch_create_items(
    client: &reqwest::Client,
    base_url: &str,
    project: &str,
    issue_type: &str,
) -> Result<(IssueTypeRef, Vec<Value>)> {
    let project_path = urlencoding::encode(project);
    let types_url = format!("{base_url}/rest/api/3/issue/createmeta/{project_path}/issuetypes");
    let types = fetch_all(client, &types_url, "issueTypes").await?;
    let resolved = parse_issue_type(&types, issue_type).map_err(|error| eyre!(error))?;
    let fields_url = format!("{types_url}/{}", urlencoding::encode(&resolved.id));
    let items = fetch_all(client, &fields_url, "fields").await?;
    Ok((resolved, items))
}

pub async fn list_fields_data(
    project: String,
    issue_type: String,
    config: &super::super::JiraConfig,
) -> Result<FieldListOutput> {
    let client = create_jira_client(config)?;
    let (resolved, items) =
        fetch_create_items(&client, &config.base_url, &project, &issue_type).await?;
    Ok(FieldListOutput {
        project,
        issue_type: resolved,
        fields: parse_create_fields(&items),
    })
}

pub async fn fetch_create_screen(
    client: &reqwest::Client,
    base_url: &str,
    project: &str,
    issue_type: &str,
) -> Result<Vec<ScreenField>> {
    let (_, items) = fetch_create_items(client, base_url, project, issue_type).await?;
    Ok(parse_screen_fields(&items))
}

pub async fn fetch_edit_screen(
    client: &reqwest::Client,
    base_url: &str,
    ticket_key: &str,
) -> Result<Vec<ScreenField>> {
    let response = client
        .get(format!(
            "{base_url}/rest/api/3/issue/{}/editmeta",
            urlencoding::encode(ticket_key)
        ))
        .send()
        .await
        .map_err(|error| eyre!("Failed to fetch Jira edit metadata: {error}"))?;
    let body: Value = super::check_response(response, "Failed to read Jira edit metadata")
        .await?
        .json()
        .await
        .map_err(|error| eyre!("Failed to parse Jira edit metadata: {error}"))?;
    Ok(parse_edit_fields(&body))
}

pub async fn resolve_custom_values(
    client: &reqwest::Client,
    base_url: &str,
    inputs: &[(String, Value)],
    screen: &[ScreenField],
    kind: ScreenKind,
) -> Result<Vec<(String, Value)>> {
    let meta = fetch_field_metadata(client, base_url).await?;
    let resolved =
        resolve_custom_fields(inputs, screen, &meta, kind).map_err(|error| eyre!(error))?;
    let mut values = Vec::new();
    for field in resolved {
        let mut account_ids = Vec::new();
        for query in field.user_queries() {
            let account_id = super::update::lookup_assignee(client, base_url, query)
                .await
                .map_err(|error| {
                    eyre!("Field '{}': failed to resolve user: {error}", field.name)
                })?;
            account_ids.push(account_id);
        }
        values.push((field.id.clone(), field.finish(&account_ids)));
    }
    Ok(values)
}

pub async fn handler(cmd: FieldCommands, config: &super::super::JiraConfig) -> Result<()> {
    let FieldCommands::List(options) = cmd;
    let output = list_fields_data(options.project, options.issue_type, config).await?;
    if options.json {
        std::println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }
    let mut table = new_table();
    table.add_row(prettytable::row![
        "ID".bold().cyan(),
        "Name".bold().cyan(),
        "Type".bold().cyan(),
        "Required".bold().cyan(),
        "Allowed values".bold().cyan()
    ]);
    for field in output.fields {
        let allowed = field
            .allowed_values
            .iter()
            .map(|value| value.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        table.add_row(prettytable::row![
            field.id.green(),
            field.name.bright_white(),
            field.field_type.as_deref().unwrap_or("-"),
            if field.required { "yes" } else { "no" },
            allowed
        ]);
    }
    table.printstd();
    Ok(())
}
