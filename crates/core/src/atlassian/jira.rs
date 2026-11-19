//! Transformation functions for Jira API responses

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Jira issue response from API
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraIssueResponse {
    pub key: String,
    pub fields: JiraIssueFields,
}

/// Fields from Jira issue
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraIssueFields {
    pub summary: String,
    #[serde(default)]
    pub description: Option<serde_json::Value>,
    pub status: JiraStatus,
    #[serde(default)]
    pub assignee: Option<JiraAssignee>,
}

/// Jira status field
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraStatus {
    pub name: String,
}

/// Jira assignee field
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, JsonSchema)]
pub struct JiraAssignee {
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    #[serde(default)]
    #[serde(rename = "emailAddress")]
    pub email_address: Option<String>,
}

/// Search response from Jira API
/// The GET /rest/api/3/search/jql endpoint returns this structure
#[derive(Debug, Deserialize, Clone)]
pub struct JiraSearchResponse {
    pub issues: Vec<JiraIssueResponse>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    #[serde(rename = "isLast")]
    pub is_last: Option<bool>,
    #[serde(default)]
    #[serde(rename = "nextPageToken")]
    pub next_page_token: Option<String>,
    #[serde(default)]
    #[serde(rename = "startAt")]
    pub start_at: Option<u64>,
    #[serde(default)]
    #[serde(rename = "maxResults")]
    pub max_results: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, JsonSchema)]
pub struct IssueOutput {
    pub key: String,
    pub summary: String,
    pub description: Option<String>,
    pub status: String,
    pub assignee: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, JsonSchema)]
pub struct SearchOutput {
    pub issues: Vec<IssueOutput>,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// Jira priority field
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraPriority {
    #[serde(default)]
    pub name: String,
}

/// Jira issue type field
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraIssueType {
    pub name: String,
}

/// Jira component field
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraComponent {
    pub name: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraExtendedFields {
    pub summary: String,
    #[serde(default)]
    pub description: Option<serde_json::Value>,
    pub status: JiraStatus,
    #[serde(default)]
    pub assignee: Option<JiraAssignee>,
    #[serde(default)]
    pub priority: Option<JiraPriority>,
    #[serde(default)]
    pub issuetype: Option<JiraIssueType>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub duedate: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub components: Vec<JiraComponent>,
    #[serde(default)]
    pub parent: Option<IssueLinkIssueReference>,
}

/// Extended issue response for detailed read
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraExtendedIssueResponse {
    pub key: String,
    pub fields: JiraExtendedFields,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct JiraComment {
    #[serde(rename = "id")]
    pub comment_id: String,
    #[serde(rename = "body")]
    pub body: serde_json::Value,
    #[serde(rename = "created")]
    pub created_at: String,
    pub author: Option<JiraAssignee>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct TicketOutput {
    pub key: String,
    pub summary: String,
    pub description: Option<String>,
    pub status: String,
    pub priority: Option<String>,
    pub issue_type: Option<String>,
    pub assignee: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub due_date: Option<String>,
    pub labels: Vec<String>,
    pub components: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprint: Option<status::StatusSprint>,
    #[serde(default, rename = "customFields")]
    pub custom_fields: Vec<fields::CustomField>,
    pub comments: Vec<CommentOutput>,
    pub attachments: Vec<AttachmentOutput>,
}

/// Jira attachment response from API
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraAttachmentResponse {
    pub id: String,
    pub filename: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub size: u64,
    pub created: String,
    pub content: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct AttachmentOutput {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub created: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct CommentOutput {
    pub ticket_key: String,
    pub comment_id: String,
    pub author: Option<String>,
    pub body: Option<String>,
    pub created_at: String,
}

/// Extract description from Jira field (handles both string and ADF)
///
/// Jira descriptions can be either plain strings or ADF (Atlassian Document Format) JSON.
/// This function handles both cases and extracts readable text.
///
/// # Arguments
/// * `value` - The description field value from Jira API
///
/// # Returns
/// * `Option<String>` - Extracted text, or None if empty/invalid
pub fn extract_description(value: Option<serde_json::Value>) -> Option<String> {
    value.and_then(|v| match &v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Object(_) => {
            // Check if this is an ADF (Atlassian Document Format) object
            if v.get("type").and_then(|t| t.as_str()) == Some("doc") {
                // Extract text from ADF content
                render_adf(&v)
            } else {
                // For other objects, just return empty
                None
            }
        }
        _ => None,
    })
}

pub fn render_adf(value: &serde_json::Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(trimmed.to_string());
    }
    let mut output = String::new();
    if let Some(content) = value.get("content").and_then(|c| c.as_array()) {
        for node in content {
            if let Some(rendered) = render_adf_node(node, 0) {
                output.push_str(&rendered);
                if !rendered.ends_with('\n') {
                    output.push('\n');
                }
            }
        }
    }
    if output.is_empty() {
        None
    } else {
        Some(output.trim().to_string())
    }
}

fn render_list_item(node: &serde_json::Value, depth: usize, marker: &str) -> Option<String> {
    let indent = "  ".repeat(depth);
    let mut text = String::new();
    if let Some(content) = node.get("content").and_then(|c| c.as_array()) {
        for child in content {
            if let Some(rendered) = render_adf_node(child, depth) {
                text.push_str(&rendered);
            }
        }
    }
    Some(format!("{}{} {}\n", indent, marker, text.trim()))
}

fn render_table_cell(cell: &serde_json::Value, depth: usize) -> String {
    let mut text = String::new();
    if let Some(content) = cell.get("content").and_then(|c| c.as_array()) {
        for child in content {
            if let Some(rendered) = render_adf_node(child, depth) {
                text.push_str(&rendered);
            }
        }
    }
    text.trim().replace('\n', " ")
}

fn render_adf_node(node: &serde_json::Value, depth: usize) -> Option<String> {
    let node_type = node.get("type")?.as_str()?;
    let indent = "  ".repeat(depth);

    match node_type {
        "paragraph" => {
            let mut text = String::new();
            if let Some(content) = node.get("content").and_then(|c| c.as_array()) {
                for child in content {
                    if let Some(rendered) = render_adf_node(child, depth) {
                        text.push_str(&rendered);
                    }
                }
            }
            if text.is_empty() {
                Some("\n".to_string())
            } else {
                Some(format!("{text}\n"))
            }
        }
        "heading" => {
            let level = node
                .get("attrs")
                .and_then(|a| a.get("level"))
                .and_then(|l| l.as_u64())
                .unwrap_or(1) as usize;
            let heading_marker = "#".repeat(level.min(6));
            let mut text = String::new();
            if let Some(content) = node.get("content").and_then(|c| c.as_array()) {
                for child in content {
                    if let Some(rendered) = render_adf_node(child, 0) {
                        text.push_str(&rendered);
                    }
                }
            }
            Some(format!("{}{} {}\n", indent, heading_marker, text.trim()))
        }
        "bulletList" => {
            let mut text = String::new();
            if let Some(items) = node.get("content").and_then(|c| c.as_array()) {
                for item in items {
                    if let Some(rendered) = render_adf_node(item, depth + 1) {
                        text.push_str(&rendered);
                    }
                }
            }
            Some(text)
        }
        "listItem" => render_list_item(node, depth, "•"),
        "orderedList" => {
            let first = node
                .get("attrs")
                .and_then(|a| a.get("order"))
                .and_then(|o| o.as_u64())
                .unwrap_or(1);
            let mut text = String::new();
            if let Some(items) = node.get("content").and_then(|c| c.as_array()) {
                for (offset, item) in items.iter().enumerate() {
                    let marker = format!("{}.", first + offset as u64);
                    if let Some(rendered) = render_list_item(item, depth, &marker) {
                        text.push_str(&rendered);
                    }
                }
            }
            Some(text)
        }
        "table" => {
            let mut text = String::new();
            if let Some(rows) = node.get("content").and_then(|c| c.as_array()) {
                for (index, row) in rows.iter().enumerate() {
                    let cells: Vec<String> = row
                        .get("content")
                        .and_then(|c| c.as_array())
                        .map(|cells| {
                            cells
                                .iter()
                                .map(|cell| render_table_cell(cell, depth))
                                .collect()
                        })
                        .unwrap_or_default();
                    text.push_str(&format!("{}| {} |\n", indent, cells.join(" | ")));
                    if index == 0 {
                        let divider = vec!["---"; cells.len()].join(" | ");
                        text.push_str(&format!("{}| {} |\n", indent, divider));
                    }
                }
            }
            Some(text)
        }
        "codeBlock" => {
            let mut text = String::new();
            if let Some(content) = node.get("content").and_then(|c| c.as_array()) {
                for child in content {
                    if let Some(rendered) = render_adf_node(child, 0) {
                        text.push_str(&rendered);
                    }
                }
            }
            Some(format!(
                "{}```\n{}{}\n{}```\n",
                indent,
                indent,
                text.trim(),
                indent
            ))
        }
        "text" => node
            .get("text")
            .and_then(|t| t.as_str())
            .map(|text| text.to_string()),
        "hardBreak" => Some("\n".to_string()),
        "mention" => node
            .get("attrs")
            .and_then(|a| a.get("text"))
            .and_then(|t| t.as_str())
            .map(|t| {
                if t.starts_with('@') {
                    t.to_string()
                } else {
                    format!("@{}", t)
                }
            }),
        _ => {
            if let Some(content) = node.get("content").and_then(|c| c.as_array()) {
                let mut text = String::new();
                for child in content {
                    if let Some(rendered) = render_adf_node(child, depth) {
                        text.push_str(&rendered);
                    }
                }
                if !text.is_empty() {
                    return Some(text);
                }
            }
            None
        }
    }
}

/// Convert Jira API response to domain model
///
/// Transforms the raw API response into our clean domain model.
///
/// # Arguments
/// * `search_response` - The raw response from Jira search API
///
/// # Returns
/// * `SearchOutput` - Cleaned and transformed search results
pub fn transform_search_response(search_response: JiraSearchResponse) -> SearchOutput {
    let issues: Vec<IssueOutput> = search_response
        .issues
        .into_iter()
        .map(|issue| {
            // Prefer displayName over emailAddress for assignee
            let assignee = issue
                .fields
                .assignee
                .and_then(|a| a.display_name.or(a.email_address));

            IssueOutput {
                key: issue.key,
                summary: issue.fields.summary,
                description: None, // Description is now ADF format, skip for now
                status: issue.fields.status.name,
                assignee,
            }
        })
        .collect();

    // GET /rest/api/3/search/jql always returns 'total' field
    let total = search_response.total.map(|t| t as usize).unwrap_or(0);

    SearchOutput {
        issues,
        total,
        next_page_token: search_response.next_page_token,
    }
}

pub fn transform_ticket_response(
    issue: JiraExtendedIssueResponse,
    comments: Vec<JiraComment>,
    attachments: Vec<AttachmentOutput>,
) -> TicketOutput {
    let key = issue.key;
    let mapped_comments: Vec<CommentOutput> = comments
        .into_iter()
        .map(|c| transform_comment_response(&key, c))
        .collect();
    TicketOutput {
        key,
        summary: issue.fields.summary,
        description: extract_description(issue.fields.description),
        status: issue.fields.status.name,
        priority: issue
            .fields
            .priority
            .as_ref()
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty()),
        issue_type: issue.fields.issuetype.as_ref().map(|it| it.name.clone()),
        assignee: issue
            .fields
            .assignee
            .as_ref()
            .and_then(|a| a.display_name.clone()),
        created: issue.fields.created,
        updated: issue.fields.updated,
        due_date: issue.fields.duedate,
        parent: issue.fields.parent.map(|parent| parent.key),
        labels: issue.fields.labels,
        components: issue
            .fields
            .components
            .into_iter()
            .map(|c| c.name)
            .collect(),
        sprint: None,
        custom_fields: Vec::new(),
        comments: mapped_comments,
        attachments,
    }
}

/// Transition representation from Jira API
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraTransition {
    pub id: String,
    pub name: String,
    pub to: JiraStatus,
    #[serde(rename = "isAvailable", default)]
    pub is_available: Option<bool>,
    #[serde(rename = "hasScreen", default)]
    pub has_screen: Option<bool>,
}

/// Transitions response from Jira API
#[derive(Debug, Deserialize, Clone)]
pub struct JiraTransitionsResponse {
    pub transitions: Vec<JiraTransition>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransitionListRequest {
    pub url: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct TransitionOutput {
    pub id: String,
    pub name: String,
    pub to_status: String,
    pub is_available: Option<bool>,
    pub has_screen: Option<bool>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct TransitionListOutput {
    pub issue_key: String,
    pub transitions: Vec<TransitionOutput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IssueLinkListRequest {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IssueLinkTypeListRequest {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IssueLinkDeleteRequest {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IssueLinkCreateRequest {
    pub url: String,
    pub body: LinkIssueRequest,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq)]
pub struct LinkIssueRequest {
    #[serde(rename = "type")]
    pub link_type: IssueLinkTypeReference,
    #[serde(rename = "outwardIssue")]
    pub outward_issue: IssueLinkIssueReference,
    #[serde(rename = "inwardIssue")]
    pub inward_issue: IssueLinkIssueReference,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq)]
pub struct IssueLinkTypeReference {
    pub name: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq)]
pub struct IssueLinkIssueReference {
    pub key: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct JiraIssueLinkType {
    pub id: String,
    pub name: String,
    pub inward: String,
    pub outward: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct JiraIssueLink {
    pub id: String,
    #[serde(rename = "type")]
    pub link_type: JiraIssueLinkType,
    #[serde(rename = "inwardIssue", default)]
    pub inward_issue: Option<JiraLinkedIssue>,
    #[serde(rename = "outwardIssue", default)]
    pub outward_issue: Option<JiraLinkedIssue>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct JiraLinkedIssue {
    pub key: String,
    pub fields: JiraLinkedIssueFields,
}

#[derive(Debug, Deserialize, Clone)]
pub struct JiraLinkedIssueFields {
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub status: Option<JiraStatus>,
}

#[derive(Debug, Deserialize)]
struct JiraIssueLinksResponse {
    fields: JiraIssueLinksFields,
}

#[derive(Debug, Deserialize)]
struct JiraIssueLinksFields {
    #[serde(rename = "issuelinks", default)]
    issue_links: Vec<JiraIssueLink>,
}

#[derive(Debug, Deserialize)]
struct JiraIssueLinkTypesResponse {
    #[serde(rename = "issueLinkTypes", default)]
    issue_link_types: Vec<JiraIssueLinkType>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum IssueLinkDirection {
    Inward,
    Outward,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkOutput {
    pub id: String,
    pub link_type: String,
    pub direction: IssueLinkDirection,
    pub relation: String,
    pub other_issue_key: String,
    pub summary: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkListOutput {
    pub issue_key: String,
    pub links: Vec<IssueLinkOutput>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkTypeOutput {
    pub id: String,
    pub name: String,
    pub inward: String,
    pub outward: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkTypeListOutput {
    pub link_types: Vec<IssueLinkTypeOutput>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkCreateOutput {
    pub created: bool,
    pub from_issue: String,
    pub link_type: String,
    pub to_issue: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct IssueLinkDeleteOutput {
    pub deleted: bool,
    pub link_id: String,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum JiraRequestError {
    #[error("invalid Jira base URL: {0}")]
    InvalidBaseUrl(String),
    #[error("{0} must not be blank")]
    BlankValue(&'static str),
    #[error("invalid Jira response: {0}")]
    InvalidResponse(String),
    #[error("due date must be a valid date in YYYY-MM-DD format")]
    InvalidDueDate,
    #[error("cannot set and clear {0} together")]
    SetClearConflict(&'static str),
}

pub fn build_transition_list_request(
    base_url: &str,
    issue_key: &str,
) -> Result<TransitionListRequest, JiraRequestError> {
    Ok(TransitionListRequest {
        url: build_jira_url(
            base_url,
            &["issue", nonblank("issue key", issue_key)?, "transitions"],
        )?,
    })
}

pub fn parse_transitions_response(
    response: &str,
) -> Result<JiraTransitionsResponse, JiraRequestError> {
    serde_json::from_str(response)
        .map_err(|error| JiraRequestError::InvalidResponse(error.to_string()))
}

pub fn build_transition_list_output(
    issue_key: &str,
    response: JiraTransitionsResponse,
) -> TransitionListOutput {
    TransitionListOutput {
        issue_key: issue_key.to_string(),
        transitions: response
            .transitions
            .into_iter()
            .map(|transition| TransitionOutput {
                id: transition.id,
                name: transition.name,
                to_status: transition.to.name,
                is_available: transition.is_available,
                has_screen: transition.has_screen,
            })
            .collect(),
    }
}

pub fn build_issue_link_list_request(
    base_url: &str,
    issue_key: &str,
) -> Result<IssueLinkListRequest, JiraRequestError> {
    let mut url = build_jira_url(base_url, &["issue", nonblank("issue key", issue_key)?])?;
    let mut parsed = reqwest::Url::parse(&url)
        .map_err(|error| JiraRequestError::InvalidBaseUrl(error.to_string()))?;
    parsed.query_pairs_mut().append_pair("fields", "issuelinks");
    url = parsed.into();
    Ok(IssueLinkListRequest { url })
}

pub fn parse_issue_links_response(
    issue_key: &str,
    response: &str,
) -> Result<IssueLinkListOutput, JiraRequestError> {
    let response: JiraIssueLinksResponse = serde_json::from_str(response)
        .map_err(|error| JiraRequestError::InvalidResponse(error.to_string()))?;
    let links = response
        .fields
        .issue_links
        .into_iter()
        .map(flatten_issue_link)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(IssueLinkListOutput {
        issue_key: issue_key.to_string(),
        links,
    })
}

pub fn build_issue_link_type_list_request(
    base_url: &str,
) -> Result<IssueLinkTypeListRequest, JiraRequestError> {
    Ok(IssueLinkTypeListRequest {
        url: build_jira_url(base_url, &["issueLinkType"])?,
    })
}

pub fn parse_issue_link_types_response(
    response: &str,
) -> Result<IssueLinkTypeListOutput, JiraRequestError> {
    let response: JiraIssueLinkTypesResponse = serde_json::from_str(response)
        .map_err(|error| JiraRequestError::InvalidResponse(error.to_string()))?;
    Ok(IssueLinkTypeListOutput {
        link_types: response
            .issue_link_types
            .into_iter()
            .map(|link_type| IssueLinkTypeOutput {
                id: link_type.id,
                name: link_type.name,
                inward: link_type.inward,
                outward: link_type.outward,
            })
            .collect(),
    })
}

pub fn build_issue_link_create_request(
    base_url: &str,
    from_issue: &str,
    link_type: &str,
    to_issue: &str,
) -> Result<IssueLinkCreateRequest, JiraRequestError> {
    Ok(IssueLinkCreateRequest {
        url: build_jira_url(base_url, &["issueLink"])?,
        body: LinkIssueRequest {
            link_type: IssueLinkTypeReference {
                name: nonblank("link type", link_type)?.to_string(),
            },
            outward_issue: IssueLinkIssueReference {
                key: nonblank("to issue", to_issue)?.to_string(),
            },
            inward_issue: IssueLinkIssueReference {
                key: nonblank("from issue", from_issue)?.to_string(),
            },
        },
    })
}

pub fn build_issue_link_delete_request(
    base_url: &str,
    link_id: &str,
) -> Result<IssueLinkDeleteRequest, JiraRequestError> {
    Ok(IssueLinkDeleteRequest {
        url: build_jira_url(base_url, &["issueLink", nonblank("link id", link_id)?])?,
    })
}

fn nonblank<'a>(name: &'static str, value: &'a str) -> Result<&'a str, JiraRequestError> {
    let value = value.trim();
    if value.is_empty() {
        Err(JiraRequestError::BlankValue(name))
    } else {
        Ok(value)
    }
}

fn build_jira_url(base_url: &str, segments: &[&str]) -> Result<String, JiraRequestError> {
    let mut url = reqwest::Url::parse(base_url)
        .map_err(|error| JiraRequestError::InvalidBaseUrl(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(JiraRequestError::InvalidBaseUrl(base_url.to_string()));
    }
    url.set_query(None);
    url.set_fragment(None);
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| JiraRequestError::InvalidBaseUrl(base_url.to_string()))?;
        path.pop_if_empty();
        path.extend(["rest", "api", "3"]);
        path.extend(segments.iter().copied());
    }
    Ok(url.into())
}

fn flatten_issue_link(link: JiraIssueLink) -> Result<IssueLinkOutput, JiraRequestError> {
    let (direction, relation, issue) = match (link.inward_issue, link.outward_issue) {
        (Some(issue), None) => (IssueLinkDirection::Inward, link.link_type.inward, issue),
        (None, Some(issue)) => (IssueLinkDirection::Outward, link.link_type.outward, issue),
        _ => {
            return Err(JiraRequestError::InvalidResponse(format!(
                "issue link {} must contain exactly one linked issue",
                link.id
            )))
        }
    };
    Ok(IssueLinkOutput {
        id: link.id,
        link_type: link.link_type.name,
        direction,
        relation,
        other_issue_key: issue.key,
        summary: issue.fields.summary,
        status: issue.fields.status.map(|status| status.name),
    })
}

/// User search result from Jira API
#[derive(Debug, Deserialize, Clone)]
pub struct JiraUser {
    #[serde(rename = "accountId")]
    pub account_id: String,
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
    #[serde(default)]
    #[serde(rename = "emailAddress")]
    pub email_address: Option<String>,
}

pub fn parse_user_search_response(body: &str) -> Result<Vec<JiraUser>, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let list = match value {
        serde_json::Value::Array(_) => value,
        serde_json::Value::Object(mut map) => {
            match map.remove("values").or_else(|| map.remove("users")) {
                Some(list) => list,
                None => return Ok(Vec::new()),
            }
        }
        other => return Err(format!("unexpected user search response: {other}")),
    };
    serde_json::from_value(list).map_err(|e| e.to_string())
}

pub fn find_user_by_email<'a>(users: &'a [JiraUser], email: &str) -> Option<&'a JiraUser> {
    let wanted = email.to_lowercase();
    let email_of = |u: &JiraUser| u.email_address.as_deref().map(str::to_lowercase);
    users
        .iter()
        .find(|u| email_of(u).is_some_and(|e| e == wanted))
        .or_else(|| {
            users
                .iter()
                .find(|u| email_of(u).is_some_and(|e| e.contains(&wanted)))
        })
}

pub fn find_user_by_name<'a>(users: &'a [JiraUser], name: &str) -> Option<&'a JiraUser> {
    let wanted = name.to_lowercase();
    let name_of = |u: &JiraUser| u.display_name.as_deref().map(str::to_lowercase);
    users
        .iter()
        .find(|u| name_of(u).is_some_and(|n| n == wanted))
        .or_else(|| {
            users.iter().find(|u| {
                name_of(u).is_some_and(|n| wanted.split_whitespace().all(|w| n.contains(w)))
            })
        })
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct FieldUpdateResult {
    pub field: String,
    pub success: bool,
    pub value: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct UpdateOutput {
    pub ticket_key: String,
    pub fields_updated: Vec<FieldUpdateResult>,
    pub partial_failure: bool,
}

/// Represents an assignee identifier in various formats
#[derive(Debug, Clone, PartialEq)]
pub enum AssigneeIdentifier {
    Email(String),
    DisplayName(String),
    AccountId(String),
    CurrentUser,
}

fn is_account_id(input: &str) -> bool {
    if input.contains(' ') {
        return false;
    }
    if let Some((prefix, rest)) = input.split_once(':') {
        return !prefix.is_empty()
            && prefix.chars().all(|c| c.is_ascii_digit())
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    }
    input.len() > 10 && input.chars().all(|c| c.is_alphanumeric())
}

/// Parse assignee string to identify its format
///
/// # Arguments
/// * `input` - The assignee identifier string
///
/// # Returns
/// * `AssigneeIdentifier` - The identified format
pub fn parse_assignee_identifier(input: &str) -> AssigneeIdentifier {
    // Check if it's the special "me" keyword
    if input.eq_ignore_ascii_case("me") {
        return AssigneeIdentifier::CurrentUser;
    }

    // Check if it looks like an email
    if input.contains('@') && input.contains('.') {
        return AssigneeIdentifier::Email(input.to_string());
    }

    if is_account_id(input) {
        return AssigneeIdentifier::AccountId(input.to_string());
    }

    // Otherwise treat as display name
    AssigneeIdentifier::DisplayName(input.to_string())
}

/// Find transition by status name
///
/// # Arguments
/// * `transitions` - List of available transitions
/// * `target_status` - The status name to find
///
/// # Returns
/// * `Option<String>` - The transition ID if found
pub fn find_transition_by_status(
    transitions: &[JiraTransition],
    target_status: &str,
) -> Option<String> {
    transitions
        .iter()
        .find(|t| t.to.name.eq_ignore_ascii_case(target_status))
        .map(|t| t.id.clone())
}

#[derive(Debug, Default)]
pub struct IssueFieldOptions<'a> {
    pub summary: Option<&'a str>,
    pub labels: Option<&'a [String]>,
    pub components: Option<&'a [String]>,
    pub due_date: Option<&'a str>,
    pub parent: Option<&'a str>,
    pub clear_labels: bool,
    pub clear_components: bool,
    pub clear_due_date: bool,
    pub clear_parent: bool,
    pub custom_fields: &'a [(String, serde_json::Value)],
}

impl IssueFieldOptions<'_> {
    pub fn validate(&self) -> Result<(), JiraRequestError> {
        for (field, set, clear) in [
            ("labels", self.labels.is_some(), self.clear_labels),
            (
                "components",
                self.components.is_some(),
                self.clear_components,
            ),
            ("due date", self.due_date.is_some(), self.clear_due_date),
            ("parent", self.parent.is_some(), self.clear_parent),
        ] {
            if set && clear {
                return Err(JiraRequestError::SetClearConflict(field));
            }
        }
        if let Some(date) = self.due_date {
            let bytes = date.as_bytes();
            if bytes.len() != 10
                || bytes[4] != b'-'
                || bytes[7] != b'-'
                || !bytes
                    .iter()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
                || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
            {
                return Err(JiraRequestError::InvalidDueDate);
            }
        }
        for (field, values) in [("label", self.labels), ("component", self.components)] {
            if let Some(values) = values {
                for value in values {
                    nonblank(field, value)?;
                }
            }
        }
        if let Some(parent) = self.parent {
            nonblank("parent", parent)?;
        }
        if let Some(summary) = self.summary {
            nonblank("summary", summary)?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct CreatePayloadInput<'a> {
    pub summary: &'a str,
    pub project: &'a str,
    pub issue_type: &'a str,
    pub priority: Option<&'a str>,
    pub assignee_account_id: Option<&'a str>,
    pub description: Option<&'a serde_json::Value>,
}

pub fn build_create_payload(
    input: &CreatePayloadInput<'_>,
    options: &IssueFieldOptions<'_>,
) -> Result<serde_json::Value, JiraRequestError> {
    let mut payload = build_update_payload(
        input.priority,
        Some(input.issue_type),
        input.assignee_account_id,
        input.description,
        options,
    )?;
    payload["fields"]["summary"] = serde_json::json!(input.summary);
    payload["fields"]["project"] = serde_json::json!({ "key": input.project });
    Ok(payload)
}

pub fn build_update_payload(
    priority: Option<&str>,
    issue_type: Option<&str>,
    assignee_account_id: Option<&str>,
    description: Option<&serde_json::Value>,
    options: &IssueFieldOptions<'_>,
) -> Result<serde_json::Value, JiraRequestError> {
    options.validate()?;
    let mut fields = serde_json::json!({});

    if let Some(summary) = options.summary {
        fields["summary"] = serde_json::json!(summary.trim());
    }

    if let Some(priority_name) = priority {
        fields["priority"] = serde_json::json!({ "name": priority_name });
    }

    if let Some(type_name) = issue_type {
        fields["issuetype"] = serde_json::json!({ "name": type_name });
    }

    if let Some(account_id) = assignee_account_id {
        fields["assignee"] = serde_json::json!({ "id": account_id });
    }

    if let Some(desc) = description {
        fields["description"] = desc.clone();
    }

    if let Some(labels) = options.labels {
        fields["labels"] = serde_json::json!(labels);
    } else if options.clear_labels {
        fields["labels"] = serde_json::json!([]);
    }
    if let Some(components) = options.components {
        fields["components"] = components
            .iter()
            .map(|name| serde_json::json!({ "name": name }))
            .collect();
    } else if options.clear_components {
        fields["components"] = serde_json::json!([]);
    }
    if let Some(date) = options.due_date {
        fields["duedate"] = serde_json::json!(date);
    } else if options.clear_due_date {
        fields["duedate"] = serde_json::Value::Null;
    }
    if let Some(parent) = options.parent {
        fields["parent"] = serde_json::json!({ "key": parent });
    }
    for (id, value) in options.custom_fields {
        fields[id] = value.clone();
    }
    let mut payload = serde_json::json!({ "fields": fields });
    if options.clear_parent {
        payload["update"] = serde_json::json!({ "parent": [{ "set": { "none": true } }] });
    }
    Ok(payload)
}

pub fn update_payload_results(payload: &serde_json::Value) -> Vec<FieldUpdateResult> {
    let mut results = Vec::new();
    if let Some(fields) = payload["fields"].as_object() {
        for (key, field_value) in fields {
            let value = if field_value.is_null() {
                Some("(cleared)".to_string())
            } else if key == "description" {
                Some("(updated)".to_string())
            } else {
                field_value
                    .as_str()
                    .or_else(|| field_value["key"].as_str())
                    .or_else(|| field_value["id"].as_str())
                    .or_else(|| field_value["name"].as_str())
                    .or_else(|| field_value["value"].as_str())
                    .map(str::to_string)
                    .or_else(|| Some(field_value.to_string()))
            };
            results.push(FieldUpdateResult {
                field: if key == "issuetype" {
                    "issue_type"
                } else {
                    key
                }
                .to_string(),
                success: true,
                value,
                error: None,
            });
        }
    }
    if payload["update"]["parent"][0]["set"]["none"] == true {
        results.push(FieldUpdateResult {
            field: "parent".to_string(),
            success: true,
            value: Some("(cleared)".to_string()),
            error: None,
        });
    }
    results
}

/// Format a byte count as a human-readable size string (e.g., "1.5 KB", "3.0 MB").
pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let size_float = bytes as f64;
    if bytes == 0 {
        return "0 B".to_string();
    }
    if size_float < KB {
        format!("{} B", bytes)
    } else if size_float < MB {
        format!("{:.1} KB", size_float / KB)
    } else if size_float < GB {
        format!("{:.1} MB", size_float / MB)
    } else {
        format!("{:.1} GB", size_float / GB)
    }
}

/// Convert raw Jira attachment API responses into the domain output model.
pub fn transform_attachment_response(raw: Vec<JiraAttachmentResponse>) -> Vec<AttachmentOutput> {
    raw.into_iter()
        .map(|resp| AttachmentOutput {
            id: resp.id,
            filename: resp.filename,
            mime_type: resp.mime_type,
            size_bytes: resp.size,
            size_human: format_file_size(resp.size),
            created: resp.created,
        })
        .collect()
}

/// Transform a raw Jira comment API response into the domain output model.
pub fn transform_comment_response(ticket_key: &str, comment: JiraComment) -> CommentOutput {
    let author = comment
        .author
        .and_then(|a| a.display_name.or(a.email_address));

    CommentOutput {
        ticket_key: ticket_key.to_string(),
        comment_id: comment.comment_id,
        author,
        body: render_adf(&comment.body),
        created_at: comment.created_at,
    }
}

/// Convert a vector of raw Jira comments into the domain output model.
pub fn transform_comment_list_response(
    ticket_key: &str,
    comments: Vec<JiraComment>,
) -> Vec<CommentOutput> {
    comments
        .into_iter()
        .map(|c| transform_comment_response(ticket_key, c))
        .collect()
}

/// Convert markdown text to Atlassian Document Format (ADF) JSON.
///
/// Handles block-level elements (headings, code blocks, lists, paragraphs)
/// and inline marks (bold, italic, code, links). Never fails — malformed
/// markdown degrades to plain text paragraphs.
pub fn markdown_to_adf(input: &str) -> serde_json::Value {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks: Vec<serde_json::Value> = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];

        // Fenced code block
        if let Some(rest) = line.strip_prefix("```") {
            let language = rest.trim().to_string();
            let mut code_lines: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // skip closing fence
            }
            let code_text = code_lines.join("\n");
            let mut node = serde_json::json!({
                "type": "codeBlock",
                "content": [{
                    "type": "text",
                    "text": code_text
                }]
            });
            if !language.is_empty() {
                node["attrs"] = serde_json::json!({ "language": language });
            }
            blocks.push(node);
            continue;
        }

        // Heading
        if is_heading_line(line) {
            let level = line.chars().take_while(|c| *c == '#').count().min(6);
            let text = line[level..].trim();
            if !text.is_empty() {
                blocks.push(serde_json::json!({
                    "type": "heading",
                    "attrs": { "level": level },
                    "content": parse_inline_marks(text)
                }));
            }
            i += 1;
            continue;
        }

        // Unordered list
        if is_unordered_list_item(line) {
            let mut items: Vec<serde_json::Value> = Vec::new();
            while i < lines.len() && is_unordered_list_item(lines[i]) {
                let item_text = strip_unordered_prefix(lines[i]);
                items.push(serde_json::json!({
                    "type": "listItem",
                    "content": [{
                        "type": "paragraph",
                        "content": parse_inline_marks(item_text)
                    }]
                }));
                i += 1;
            }
            blocks.push(serde_json::json!({
                "type": "bulletList",
                "content": items
            }));
            continue;
        }

        if is_table_start(&lines, i) {
            let mut rows: Vec<serde_json::Value> = vec![table_row(line, "tableHeader")];
            i += 2;
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(table_row(lines[i], "tableCell"));
                i += 1;
            }
            blocks.push(serde_json::json!({ "type": "table", "content": rows }));
            continue;
        }

        // Ordered list
        if is_ordered_list_item(line) {
            let first_number = ordered_list_number(line);
            let mut items: Vec<serde_json::Value> = Vec::new();
            while i < lines.len() && is_ordered_list_item(lines[i]) {
                let item_text = strip_ordered_prefix(lines[i]);
                items.push(serde_json::json!({
                    "type": "listItem",
                    "content": [{
                        "type": "paragraph",
                        "content": parse_inline_marks(item_text)
                    }]
                }));
                i += 1;
            }
            let mut list = serde_json::json!({
                "type": "orderedList",
                "content": items
            });
            if first_number != 1 {
                list["attrs"] = serde_json::json!({ "order": first_number });
            }
            blocks.push(list);
            continue;
        }

        // Blank line — skip
        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        // Paragraph — collect consecutive non-empty, non-special lines
        let mut para_text = String::new();
        while i < lines.len()
            && !lines[i].trim().is_empty()
            && !is_heading_line(lines[i])
            && !lines[i].starts_with("```")
            && !is_unordered_list_item(lines[i])
            && !is_ordered_list_item(lines[i])
            && !is_table_start(&lines, i)
        {
            if !para_text.is_empty() {
                para_text.push(' ');
            }
            para_text.push_str(lines[i]);
            i += 1;
        }
        if !para_text.is_empty() {
            blocks.push(serde_json::json!({
                "type": "paragraph",
                "content": parse_inline_marks(&para_text)
            }));
        }
    }

    serde_json::json!({
        "version": 1,
        "type": "doc",
        "content": blocks
    })
}

fn ordered_list_number(line: &str) -> u64 {
    line.trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(1)
}

fn split_table_cells(line: &str) -> Vec<&str> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(str::trim).collect()
}

fn is_table_delimiter_row(line: &str) -> bool {
    line.contains('-')
        && split_table_cells(line).iter().all(|cell| {
            let dashes = cell.strip_prefix(':').unwrap_or(cell);
            let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
            !dashes.is_empty() && dashes.chars().all(|c| c == '-')
        })
}

fn is_table_start(lines: &[&str], index: usize) -> bool {
    lines[index].contains('|')
        && lines
            .get(index + 1)
            .is_some_and(|next| is_table_delimiter_row(next))
        && split_table_cells(lines[index]).len() == split_table_cells(lines[index + 1]).len()
}

fn table_row(line: &str, cell_type: &str) -> serde_json::Value {
    let cells: Vec<serde_json::Value> = split_table_cells(line)
        .into_iter()
        .map(|cell| {
            let content = if cell.is_empty() {
                Vec::new()
            } else {
                parse_inline_marks(cell)
            };
            serde_json::json!({
                "type": cell_type,
                "content": [{ "type": "paragraph", "content": content }]
            })
        })
        .collect();
    serde_json::json!({ "type": "tableRow", "content": cells })
}

/// Check if a line is a CommonMark heading (starts with 1-6 `#` followed by a space or end of string).
fn is_heading_line(line: &str) -> bool {
    if !line.starts_with('#') {
        return false;
    }
    let level = line.chars().take_while(|c| *c == '#').count();
    if level > 6 {
        return false;
    }
    let rest = &line[level..];
    rest.is_empty() || rest.starts_with(' ')
}

/// Check if a line is an unordered list item (starts with `- ` or `* `).
fn is_unordered_list_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("- ") || trimmed.starts_with("* ")
}

/// Strip the unordered list prefix from a line.
fn strip_unordered_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .map(|s| s.trim_start())
        .unwrap_or(trimmed)
}

/// Check if a line is an ordered list item (starts with `N. `).
fn is_ordered_list_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    let mut chars = trimmed.chars();
    // Must start with at least one digit
    match chars.next() {
        Some(c) if c.is_ascii_digit() => {}
        _ => return false,
    }
    // Skip remaining digits
    for c in chars.by_ref() {
        if c == '.' {
            // Must be followed by a space
            return chars.next() == Some(' ');
        }
        if !c.is_ascii_digit() {
            return false;
        }
    }
    false
}

/// Strip the ordered list prefix from a line.
fn strip_ordered_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    if let Some(dot_pos) = trimmed.find(". ") {
        let prefix = &trimmed[..dot_pos];
        if prefix.chars().all(|c| c.is_ascii_digit()) {
            return trimmed[dot_pos + 2..].trim_start();
        }
    }
    trimmed
}

/// Parse inline markdown marks into ADF text nodes.
///
/// Handles: **bold**, *italic*, ***bold italic***, `code`, [text](url).
/// Unclosed marks are treated as literal text.
fn parse_inline_marks(text: &str) -> Vec<serde_json::Value> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut result: Vec<serde_json::Value> = Vec::new();
    let mut buf = String::new();
    let mut i = 0;

    while i < len {
        // Backtick — inline code
        if chars[i] == '`' {
            if let Some(close) = find_char(&chars, '`', i + 1) {
                flush_text(&mut buf, &mut result);
                let content: String = chars[i + 1..close].iter().collect();
                result.push(serde_json::json!({
                    "type": "text",
                    "text": content,
                    "marks": [{ "type": "code" }]
                }));
                i = close + 1;
                continue;
            }
            // No closing backtick — literal
            buf.push('`');
            i += 1;
            continue;
        }

        // Link — [text](url)
        if chars[i] == '[' {
            if let Some(close_bracket) = find_char(&chars, ']', i + 1) {
                if close_bracket + 1 < len && chars[close_bracket + 1] == '(' {
                    if let Some(close_paren) = find_char(&chars, ')', close_bracket + 2) {
                        flush_text(&mut buf, &mut result);
                        let link_text: String = chars[i + 1..close_bracket].iter().collect();
                        let href: String = chars[close_bracket + 2..close_paren].iter().collect();
                        result.push(serde_json::json!({
                            "type": "text",
                            "text": link_text,
                            "marks": [{
                                "type": "link",
                                "attrs": { "href": href }
                            }]
                        }));
                        i = close_paren + 1;
                        continue;
                    }
                }
            }
            // Malformed link — literal
            buf.push('[');
            i += 1;
            continue;
        }

        // Bold+italic (***), bold (**), or italic (*)
        if chars[i] == '*' {
            // Count consecutive asterisks
            let star_count = chars[i..].iter().take_while(|c| **c == '*').count();

            if star_count >= 3 {
                // Try ***bold italic***
                if let Some(close) = find_sequence(&chars, "***", i + 3) {
                    flush_text(&mut buf, &mut result);
                    let content: String = chars[i + 3..close].iter().collect();
                    result.push(serde_json::json!({
                        "type": "text",
                        "text": content,
                        "marks": [{ "type": "strong" }, { "type": "em" }]
                    }));
                    i = close + 3;
                    continue;
                }
            }

            if star_count >= 2 {
                // Try **bold**
                if let Some(close) = find_sequence(&chars, "**", i + 2) {
                    flush_text(&mut buf, &mut result);
                    let content: String = chars[i + 2..close].iter().collect();
                    result.push(serde_json::json!({
                        "type": "text",
                        "text": content,
                        "marks": [{ "type": "strong" }]
                    }));
                    i = close + 2;
                    continue;
                }
            }

            // Try *italic* — closing must be single * not followed by *
            if let Some(close) = find_single_star_close(&chars, i + 1) {
                flush_text(&mut buf, &mut result);
                let content: String = chars[i + 1..close].iter().collect();
                result.push(serde_json::json!({
                    "type": "text",
                    "text": content,
                    "marks": [{ "type": "em" }]
                }));
                i = close + 1;
                continue;
            }

            // Unclosed — treat stars as literal
            for _ in 0..star_count {
                buf.push('*');
            }
            i += star_count;
            continue;
        }

        // Regular character
        buf.push(chars[i]);
        i += 1;
    }

    flush_text(&mut buf, &mut result);
    result
}

/// Flush accumulated plain text into a text node.
fn flush_text(buf: &mut String, result: &mut Vec<serde_json::Value>) {
    if !buf.is_empty() {
        result.push(serde_json::json!({ "type": "text", "text": buf.clone() }));
        buf.clear();
    }
}

/// Find the first occurrence of `target` in `chars` starting at index `from`.
fn find_char(chars: &[char], target: char, from: usize) -> Option<usize> {
    (from..chars.len()).find(|&j| chars[j] == target)
}

/// Find the first occurrence of a multi-character sequence starting at `from`.
fn find_sequence(chars: &[char], seq: &str, from: usize) -> Option<usize> {
    let seq_chars: Vec<char> = seq.chars().collect();
    let seq_len = seq_chars.len();
    if chars.len() < from + seq_len {
        return None;
    }
    (from..=chars.len() - seq_len).find(|&j| chars[j..j + seq_len] == seq_chars[..])
}

/// Find closing single `*` that is NOT part of `**`.
fn find_single_star_close(chars: &[char], from: usize) -> Option<usize> {
    let len = chars.len();
    for j in from..len {
        if chars[j] == '*' {
            // Check it's a single star (not preceded or followed by *)
            let preceded_by_star = j > 0 && chars[j - 1] == '*';
            let followed_by_star = j + 1 < len && chars[j + 1] == '*';
            if !preceded_by_star && !followed_by_star {
                return Some(j);
            }
        }
    }
    None
}

/// Representation of a single sprint from the Jira Agile API
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JiraSprintResponse {
    pub id: u64,
    pub name: String,
    pub state: String,
    #[serde(rename = "startDate", default)]
    pub start_date: Option<String>,
    #[serde(rename = "endDate", default)]
    pub end_date: Option<String>,
    #[serde(rename = "completeDate", default)]
    pub complete_date: Option<String>,
}

/// Container for a paginated list of sprints
#[derive(Debug, Deserialize, Clone)]
pub struct JiraSprintListResponse {
    #[serde(rename = "maxResults")]
    pub max_results: u64,
    #[serde(rename = "startAt")]
    pub start_at: u64,
    #[serde(rename = "isLast")]
    pub is_last: bool,
    pub values: Vec<JiraSprintResponse>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct SprintOutput {
    pub id: u64,
    pub name: String,
    pub state: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub complete_date: Option<String>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct SprintListOutput {
    pub sprints: Vec<SprintOutput>,
    pub total: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum JiraBoardType {
    Scrum,
    Kanban,
}

impl std::fmt::Display for JiraBoardType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Scrum => "scrum",
            Self::Kanban => "kanban",
        })
    }
}

impl std::str::FromStr for JiraBoardType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "scrum" => Ok(Self::Scrum),
            "kanban" => Ok(Self::Kanban),
            _ => Err("board type must be scrum or kanban".to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardListRequest {
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardListFilter {
    pub project: Option<String>,
    pub name: Option<String>,
    pub board_type: Option<JiraBoardType>,
}

#[derive(Debug, Deserialize)]
pub struct JiraBoardLocationResponse {
    #[serde(rename = "projectId", default)]
    pub project_id: Option<u64>,
    #[serde(rename = "projectKey", default)]
    pub project_key: Option<String>,
    #[serde(rename = "projectName", default)]
    pub project_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct JiraBoardResponse {
    pub id: u64,
    pub name: String,
    #[serde(rename = "type")]
    pub board_type: String,
    #[serde(default)]
    pub location: Option<JiraBoardLocationResponse>,
}

#[derive(Debug, Deserialize)]
pub struct JiraBoardListResponse {
    #[serde(rename = "maxResults")]
    pub max_results: u64,
    #[serde(rename = "startAt")]
    pub start_at: u64,
    #[serde(rename = "isLast")]
    pub is_last: bool,
    pub total: u64,
    pub values: Vec<JiraBoardResponse>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct BoardOutput {
    pub id: u64,
    pub name: String,
    pub board_type: String,
    pub project_id: Option<u64>,
    pub project_key: Option<String>,
    pub project_name: Option<String>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct BoardListOutput {
    pub boards: Vec<BoardOutput>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardListPage {
    pub boards: Vec<BoardOutput>,
    pub total: u64,
    pub next_start_at: Option<u64>,
}

pub fn build_board_list_request(
    base_url: &str,
    filter: &BoardListFilter,
    start_at: u64,
    max_results: u64,
) -> Result<BoardListRequest, JiraRequestError> {
    let mut url = build_jira_agile_url(base_url, &["board"])?;
    let mut parsed = reqwest::Url::parse(&url)
        .map_err(|error| JiraRequestError::InvalidBaseUrl(error.to_string()))?;
    {
        let mut query = parsed.query_pairs_mut();
        query.append_pair("startAt", &start_at.to_string());
        query.append_pair("maxResults", &max_results.to_string());
        if let Some(board_type) = filter.board_type {
            query.append_pair("type", &board_type.to_string());
        }
        if let Some(name) = filter.name.as_deref() {
            query.append_pair("name", nonblank("board name", name)?);
        }
        if let Some(project) = filter.project.as_deref() {
            query.append_pair("projectKeyOrId", nonblank("project", project)?);
        }
    }
    url = parsed.into();
    Ok(BoardListRequest { url })
}

pub fn parse_board_list_response(response: &str) -> Result<BoardListPage, JiraRequestError> {
    let response: JiraBoardListResponse = serde_json::from_str(response)
        .map_err(|error| JiraRequestError::InvalidResponse(error.to_string()))?;
    let next_start_at = if response.is_last {
        None
    } else {
        Some(
            response
                .start_at
                .checked_add(response.max_results)
                .filter(|next| *next > response.start_at)
                .ok_or_else(|| {
                    JiraRequestError::InvalidResponse(
                        "Jira board pagination did not advance".to_string(),
                    )
                })?,
        )
    };
    let boards = response
        .values
        .into_iter()
        .map(|board| {
            let location = board.location;
            BoardOutput {
                id: board.id,
                name: board.name,
                board_type: board.board_type,
                project_id: location.as_ref().and_then(|value| value.project_id),
                project_key: location
                    .as_ref()
                    .and_then(|value| value.project_key.clone()),
                project_name: location.and_then(|value| value.project_name),
            }
        })
        .collect();
    Ok(BoardListPage {
        boards,
        total: response.total,
        next_start_at,
    })
}

/// Convert raw sprint list response to the clean domain model.
pub fn transform_sprint_list_response(response: JiraSprintListResponse) -> SprintListOutput {
    let sprints: Vec<SprintOutput> = response
        .values
        .into_iter()
        .map(|s| SprintOutput {
            id: s.id,
            name: s.name,
            state: s.state,
            start_date: s.start_date,
            end_date: s.end_date,
            complete_date: s.complete_date,
        })
        .collect();

    let total = sprints.len();

    SprintListOutput {
        sprints,
        total,
        has_more: !response.is_last,
    }
}

/// Find a sprint by name (case-insensitive) in the provided list.
/// Returns the sprint ID if found.
pub fn find_sprint_by_name(sprints: &[JiraSprintResponse], target_name: &str) -> Option<u64> {
    sprints
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(target_name))
        .map(|s| s.id)
}

fn build_jira_agile_url(base_url: &str, segments: &[&str]) -> Result<String, JiraRequestError> {
    let mut url = reqwest::Url::parse(base_url)
        .map_err(|error| JiraRequestError::InvalidBaseUrl(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(JiraRequestError::InvalidBaseUrl(base_url.to_string()));
    }
    url.set_query(None);
    url.set_fragment(None);
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| JiraRequestError::InvalidBaseUrl(base_url.to_string()))?;
        path.pop_if_empty();
        path.extend(["rest", "agile", "1.0"]);
        path.extend(segments.iter().copied());
    }
    Ok(url.into())
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct QueryListOutput {
    pub queries: Vec<String>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct QueryStatusOutput {
    pub status: String,
    pub message: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct QueryLoadOutput {
    pub name: String,
    pub query: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct AttachmentListOutput {
    pub attachments: Vec<AttachmentOutput>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct AttachmentDownloadOutput {
    pub path: String,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct CommentListOutput {
    pub comments: Vec<CommentOutput>,
}

#[derive(Debug, Serialize, Clone, Deserialize, PartialEq, JsonSchema)]
pub struct CommentDeleteOutput {
    pub deleted: bool,
    pub issue_key: String,
    pub comment_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_request_and_parser_build_structured_output() {
        let request =
            build_transition_list_request("https://example.atlassian.net/", "PROJ-1").unwrap();
        assert_eq!(
            request.url,
            "https://example.atlassian.net/rest/api/3/issue/PROJ-1/transitions"
        );
        let parsed = parse_transitions_response(
            r#"{"transitions":[{"id":"21","name":"Start progress","to":{"name":"In Progress"},"isAvailable":true,"hasScreen":false},{"id":"31","name":"Done","to":{"name":"Done"}}]}"#,
        )
        .unwrap();
        let output = build_transition_list_output("PROJ-1", parsed);
        assert_eq!(output.issue_key, "PROJ-1");
        assert_eq!(output.transitions.len(), 2);
        assert_eq!(output.transitions[0].to_status, "In Progress");
        assert_eq!(output.transitions[0].is_available, Some(true));
        assert_eq!(output.transitions[0].has_screen, Some(false));
        assert_eq!(output.transitions[1].is_available, None);
    }

    #[test]
    fn issue_link_list_parser_uses_the_matching_relation_text() {
        let request =
            build_issue_link_list_request("https://example.atlassian.net", "PROJ-1").unwrap();
        assert_eq!(
            request.url,
            "https://example.atlassian.net/rest/api/3/issue/PROJ-1?fields=issuelinks"
        );
        let output = parse_issue_links_response(
            "PROJ-1",
            r#"{"fields":{"issuelinks":[{"id":"10001","type":{"id":"10000","name":"Blocks","inward":"is blocked by","outward":"blocks"},"outwardIssue":{"key":"PROJ-2","fields":{"summary":"Second","status":{"name":"Open"}}}},{"id":"10002","type":{"id":"10000","name":"Blocks","inward":"is blocked by","outward":"blocks"},"inwardIssue":{"key":"PROJ-3","fields":{"summary":"Third","status":{"name":"Done"}}}}]}}"#,
        )
        .unwrap();
        assert_eq!(output.links.len(), 2);
        assert_eq!(output.links[0].direction, IssueLinkDirection::Outward);
        assert_eq!(output.links[0].relation, "blocks");
        assert_eq!(output.links[0].other_issue_key, "PROJ-2");
        assert_eq!(output.links[1].direction, IssueLinkDirection::Inward);
        assert_eq!(output.links[1].relation, "is blocked by");
        assert_eq!(output.links[1].status.as_deref(), Some("Done"));
    }

    #[test]
    fn issue_link_parser_rejects_ambiguous_link_ends() {
        let error = parse_issue_links_response(
            "PROJ-1",
            r#"{"fields":{"issuelinks":[{"id":"10001","type":{"id":"10000","name":"Blocks","inward":"is blocked by","outward":"blocks"}}]}}"#,
        )
        .unwrap_err();
        assert_eq!(
            error,
            JiraRequestError::InvalidResponse(
                "issue link 10001 must contain exactly one linked issue".to_string()
            )
        );
    }

    #[test]
    fn issue_link_create_maps_outward_relation_to_jira_opposite_end_fields() {
        let request = build_issue_link_create_request(
            "https://example.atlassian.net",
            "PROJ-1",
            "Blocks",
            "PROJ-2",
        )
        .unwrap();
        assert_eq!(
            request.url,
            "https://example.atlassian.net/rest/api/3/issueLink"
        );
        assert_eq!(
            serde_json::to_value(request.body).unwrap(),
            serde_json::json!({
                "type": {"name": "Blocks"},
                "inwardIssue": {"key": "PROJ-1"},
                "outwardIssue": {"key": "PROJ-2"}
            })
        );
    }

    #[test]
    fn issue_link_type_and_delete_requests_parse_and_escape() {
        let types = build_issue_link_type_list_request("https://example.atlassian.net").unwrap();
        assert_eq!(
            types.url,
            "https://example.atlassian.net/rest/api/3/issueLinkType"
        );
        let output = parse_issue_link_types_response(
            r#"{"issueLinkTypes":[{"id":"10000","name":"Blocks","inward":"is blocked by","outward":"blocks"}]}"#,
        )
        .unwrap();
        assert_eq!(output.link_types[0].outward, "blocks");
        let delete =
            build_issue_link_delete_request("https://example.atlassian.net", "10/20").unwrap();
        assert_eq!(
            delete.url,
            "https://example.atlassian.net/rest/api/3/issueLink/10%2F20"
        );
    }

    // Helper to create a basic issue response for testing
    fn create_issue_response(
        key: &str,
        summary: &str,
        status: &str,
        assignee: Option<JiraAssignee>,
    ) -> JiraIssueResponse {
        JiraIssueResponse {
            key: key.to_string(),
            fields: JiraIssueFields {
                summary: summary.to_string(),
                description: None,
                status: JiraStatus {
                    name: status.to_string(),
                },
                assignee,
            },
        }
    }

    #[test]
    fn test_transform_search_response_basic() {
        // Arrange: Create a basic search response with one issue
        let response = JiraSearchResponse {
            issues: vec![create_issue_response(
                "PROJ-123",
                "Fix bug in authentication",
                "In Progress",
                Some(JiraAssignee {
                    display_name: Some("John Doe".to_string()),
                    email_address: Some("john@example.com".to_string()),
                }),
            )],
            total: Some(1),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify the transformation
        assert_eq!(output.total, 1);
        assert_eq!(output.issues.len(), 1);
        assert_eq!(output.next_page_token, None);

        let issue = &output.issues[0];
        assert_eq!(issue.key, "PROJ-123");
        assert_eq!(issue.summary, "Fix bug in authentication");
        assert_eq!(issue.status, "In Progress");
        assert_eq!(issue.assignee, Some("John Doe".to_string()));
        assert_eq!(issue.description, None);
    }

    #[test]
    fn test_transform_search_response_empty() {
        // Arrange: Create an empty search response
        let response = JiraSearchResponse {
            issues: vec![],
            total: Some(0),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify empty results
        assert_eq!(output.total, 0);
        assert_eq!(output.issues.len(), 0);
        assert_eq!(output.next_page_token, None);
    }

    #[test]
    fn test_transform_search_response_multiple_issues() {
        // Arrange: Create a search response with multiple issues
        let response = JiraSearchResponse {
            issues: vec![
                create_issue_response(
                    "PROJ-1",
                    "First issue",
                    "Open",
                    Some(JiraAssignee {
                        display_name: Some("Alice".to_string()),
                        email_address: None,
                    }),
                ),
                create_issue_response(
                    "PROJ-2",
                    "Second issue",
                    "Done",
                    Some(JiraAssignee {
                        display_name: Some("Bob".to_string()),
                        email_address: None,
                    }),
                ),
                create_issue_response("PROJ-3", "Third issue", "Closed", None),
            ],
            total: Some(3),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify all issues transformed correctly
        assert_eq!(output.total, 3);
        assert_eq!(output.issues.len(), 3);

        // Check first issue
        assert_eq!(output.issues[0].key, "PROJ-1");
        assert_eq!(output.issues[0].summary, "First issue");
        assert_eq!(output.issues[0].status, "Open");
        assert_eq!(output.issues[0].assignee, Some("Alice".to_string()));

        // Check second issue
        assert_eq!(output.issues[1].key, "PROJ-2");
        assert_eq!(output.issues[1].summary, "Second issue");
        assert_eq!(output.issues[1].status, "Done");

        // Check third issue (no assignee)
        assert_eq!(output.issues[2].key, "PROJ-3");
        assert_eq!(output.issues[2].assignee, None);
    }

    #[test]
    fn test_transform_search_response_missing_assignee() {
        // Arrange: Create an issue without assignee
        let response = JiraSearchResponse {
            issues: vec![create_issue_response(
                "PROJ-456",
                "Unassigned issue",
                "To Do",
                None, // No assignee
            )],
            total: Some(1),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify issue with no assignee
        assert_eq!(output.issues.len(), 1);
        let issue = &output.issues[0];
        assert_eq!(issue.key, "PROJ-456");
        assert_eq!(issue.assignee, None);
    }

    #[test]
    fn test_transform_search_response_assignee_with_display_name() {
        // Arrange: Create an issue with assignee having displayName
        let response = JiraSearchResponse {
            issues: vec![create_issue_response(
                "PROJ-789",
                "Issue with display name",
                "In Review",
                Some(JiraAssignee {
                    display_name: Some("Jane Smith".to_string()),
                    email_address: Some("jane@example.com".to_string()),
                }),
            )],
            total: Some(1),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify displayName is preferred over emailAddress
        assert_eq!(output.issues.len(), 1);
        assert_eq!(
            output.issues[0].assignee,
            Some("Jane Smith".to_string()),
            "Should use displayName when available"
        );
    }

    #[test]
    fn test_transform_search_response_assignee_email_only() {
        // Arrange: Create an issue with assignee having only emailAddress
        let response = JiraSearchResponse {
            issues: vec![create_issue_response(
                "PROJ-999",
                "Issue with email only",
                "Blocked",
                Some(JiraAssignee {
                    display_name: None,
                    email_address: Some("user@example.com".to_string()),
                }),
            )],
            total: Some(1),
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify emailAddress is used as fallback
        assert_eq!(output.issues.len(), 1);
        assert_eq!(
            output.issues[0].assignee,
            Some("user@example.com".to_string()),
            "Should use emailAddress when displayName is not available"
        );
    }

    #[test]
    fn test_transform_search_response_with_pagination() {
        // Arrange: Create a search response with pagination token
        let response = JiraSearchResponse {
            issues: vec![
                create_issue_response("PROJ-1", "First", "Open", None),
                create_issue_response("PROJ-2", "Second", "Open", None),
            ],
            total: Some(100), // More results available
            is_last: Some(false),
            next_page_token: Some("pagination-token-abc123".to_string()),
            start_at: Some(0),
            max_results: Some(2),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify pagination info is preserved
        assert_eq!(output.total, 100);
        assert_eq!(output.issues.len(), 2);
        assert_eq!(
            output.next_page_token,
            Some("pagination-token-abc123".to_string())
        );
    }

    #[test]
    fn test_transform_search_response_total_missing() {
        // Arrange: Create a response without total field (edge case)
        let response = JiraSearchResponse {
            issues: vec![create_issue_response("PROJ-1", "Test", "Open", None)],
            total: None, // Missing total
            is_last: Some(true),
            next_page_token: None,
            start_at: Some(0),
            max_results: Some(10),
        };

        // Act: Transform the response
        let output = transform_search_response(response);

        // Assert: Verify default value of 0 for missing total
        assert_eq!(output.total, 0);
        assert_eq!(output.issues.len(), 1);
    }

    fn create_extended_issue_response(
        key: &str,
        summary: &str,
        status: &str,
        priority: Option<String>,
    ) -> JiraExtendedIssueResponse {
        JiraExtendedIssueResponse {
            key: key.to_string(),
            fields: JiraExtendedFields {
                summary: summary.to_string(),
                description: Some(serde_json::Value::String("Test description".to_string())),
                status: JiraStatus {
                    name: status.to_string(),
                },
                assignee: Some(JiraAssignee {
                    display_name: Some("John Doe".to_string()),
                    email_address: Some("john@example.com".to_string()),
                }),
                priority: priority.map(|name| JiraPriority { name }),
                issuetype: Some(JiraIssueType {
                    name: "Story".to_string(),
                }),
                created: Some("2024-01-01T10:00:00Z".to_string()),
                updated: Some("2024-01-02T10:00:00Z".to_string()),
                duedate: Some("2024-01-15".to_string()),
                parent: Some(IssueLinkIssueReference {
                    key: "PROJ-1".to_string(),
                }),
                labels: vec!["backend".to_string(), "api".to_string()],
                components: vec![
                    JiraComponent {
                        name: "Auth".to_string(),
                    },
                    JiraComponent {
                        name: "API".to_string(),
                    },
                ],
            },
        }
    }

    #[test]
    fn test_transform_ticket_response_full() {
        let issue = create_extended_issue_response(
            "PROJ-456",
            "Implement authentication",
            "In Progress",
            Some("High".to_string()),
        );

        let comments = vec![JiraComment {
            comment_id: "1".to_string(),
            body: serde_json::Value::String("Great work!".to_string()),
            created_at: "2024-01-01T12:00:00Z".to_string(),
            author: Some(JiraAssignee {
                display_name: Some("Jane".to_string()),
                email_address: None,
            }),
        }];

        let output = transform_ticket_response(issue, comments.clone(), vec![]);

        assert_eq!(output.key, "PROJ-456");
        assert_eq!(output.summary, "Implement authentication");
        assert_eq!(output.description, Some("Test description".to_string()));
        assert_eq!(output.status, "In Progress");
        assert_eq!(output.priority, Some("High".to_string()));
        assert_eq!(output.issue_type, Some("Story".to_string()));
        assert_eq!(output.assignee, Some("John Doe".to_string()));
        assert_eq!(output.created, Some("2024-01-01T10:00:00Z".to_string()));
        assert_eq!(output.updated, Some("2024-01-02T10:00:00Z".to_string()));
        assert_eq!(output.due_date, Some("2024-01-15".to_string()));
        assert_eq!(output.parent.as_deref(), Some("PROJ-1"));
        assert_eq!(output.labels, vec!["backend", "api"]);
        assert_eq!(output.components, vec!["Auth", "API"]);
        assert_eq!(output.comments.len(), 1);
    }

    #[test]
    fn test_transform_ticket_response_minimal() {
        let issue = JiraExtendedIssueResponse {
            key: "PROJ-789".to_string(),
            fields: JiraExtendedFields {
                summary: "Minimal ticket".to_string(),
                description: None,
                status: JiraStatus {
                    name: "Open".to_string(),
                },
                assignee: None,
                priority: None,
                issuetype: None,
                created: None,
                updated: None,
                duedate: None,
                parent: None,
                labels: vec![],
                components: vec![],
            },
        };

        let output = transform_ticket_response(issue, vec![], vec![]);

        assert_eq!(output.key, "PROJ-789");
        assert_eq!(output.summary, "Minimal ticket");
        assert_eq!(output.description, None);
        assert_eq!(output.status, "Open");
        assert_eq!(output.priority, None);
        assert_eq!(output.issue_type, None);
        assert_eq!(output.assignee, None);
        assert_eq!(output.created, None);
        assert_eq!(output.updated, None);
        assert_eq!(output.due_date, None);
        assert_eq!(output.parent, None);
        assert!(output.labels.is_empty());
        assert!(output.components.is_empty());
        assert!(output.comments.is_empty());
    }

    #[test]
    fn test_transform_ticket_response_with_comments() {
        // Arrange: Create a ticket with multiple comments
        let issue = create_extended_issue_response("PROJ-200", "Comment test", "In Review", None);

        let comments = vec![
            JiraComment {
                comment_id: "1".to_string(),
                body: serde_json::Value::String("First comment".to_string()),
                created_at: "2024-01-01T10:00:00Z".to_string(),
                author: Some(JiraAssignee {
                    display_name: Some("Alice".to_string()),
                    email_address: None,
                }),
            },
            JiraComment {
                comment_id: "2".to_string(),
                body: serde_json::Value::String("Second comment".to_string()),
                created_at: "2024-01-02T10:00:00Z".to_string(),
                author: Some(JiraAssignee {
                    display_name: Some("Bob".to_string()),
                    email_address: None,
                }),
            },
        ];

        // Act: Transform the ticket
        let output = transform_ticket_response(issue, comments, vec![]);

        // Assert: Verify comments are preserved
        assert_eq!(output.comments.len(), 2);
        assert_eq!(output.comments[0].comment_id, "1");
        assert_eq!(output.comments[1].comment_id, "2");
    }

    #[test]
    fn test_transform_ticket_response_empty_priority() {
        let issue = JiraExtendedIssueResponse {
            key: "PROJ-300".to_string(),
            fields: JiraExtendedFields {
                summary: "Empty priority test".to_string(),
                description: None,
                status: JiraStatus {
                    name: "Open".to_string(),
                },
                assignee: None,
                priority: Some(JiraPriority {
                    name: "".to_string(),
                }),
                issuetype: None,
                created: None,
                updated: None,
                duedate: None,
                parent: None,
                labels: vec![],
                components: vec![],
            },
        };

        let output = transform_ticket_response(issue, vec![], vec![]);

        assert_eq!(output.priority, None);
    }

    #[test]
    fn test_extract_description_string() {
        // Arrange: Create a simple string description
        let value = Some(serde_json::Value::String(
            "This is a plain text description".to_string(),
        ));

        // Act: Extract description
        let result = extract_description(value);

        // Assert: Verify string is returned as-is
        assert_eq!(result, Some("This is a plain text description".to_string()));
    }

    #[test]
    fn test_extract_description_adf_simple() {
        // Arrange: Create a simple ADF document
        let adf = serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "paragraph",
                    "content": [
                        {
                            "type": "text",
                            "text": "Hello world"
                        }
                    ]
                }
            ]
        });

        // Act: Extract description
        let result = extract_description(Some(adf));

        // Assert: Verify ADF is rendered to text
        assert_eq!(result, Some("Hello world".to_string()));
    }

    #[test]
    fn test_extract_description_adf_with_heading() {
        // Arrange: Create an ADF document with heading
        let adf = serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "heading",
                    "attrs": {"level": 2},
                    "content": [
                        {
                            "type": "text",
                            "text": "Important"
                        }
                    ]
                },
                {
                    "type": "paragraph",
                    "content": [
                        {
                            "type": "text",
                            "text": "This is important info"
                        }
                    ]
                }
            ]
        });

        // Act: Extract description
        let result = extract_description(Some(adf));

        // Assert: Verify heading is rendered with markdown
        let expected = "## Important\nThis is important info";
        assert_eq!(result, Some(expected.to_string()));
    }

    #[test]
    fn test_extract_description_adf_with_list() {
        // Arrange: Create an ADF document with bullet list
        let adf = serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "bulletList",
                    "content": [
                        {
                            "type": "listItem",
                            "content": [
                                {
                                    "type": "paragraph",
                                    "content": [
                                        {
                                            "type": "text",
                                            "text": "First item"
                                        }
                                    ]
                                }
                            ]
                        },
                        {
                            "type": "listItem",
                            "content": [
                                {
                                    "type": "paragraph",
                                    "content": [
                                        {
                                            "type": "text",
                                            "text": "Second item"
                                        }
                                    ]
                                }
                            ]
                        }
                    ]
                }
            ]
        });

        // Act: Extract description
        let result = extract_description(Some(adf));

        // Assert: Verify list is rendered with bullets (note: first item has no indent, nested items do)
        let expected = "• First item\n  • Second item";
        assert_eq!(result, Some(expected.to_string()));
    }

    #[test]
    fn test_extract_description_none() {
        // Arrange: None value
        let value = None;

        // Act: Extract description
        let result = extract_description(value);

        // Assert: Verify None is returned
        assert_eq!(result, None);
    }

    #[test]
    fn test_extract_description_non_adf_object() {
        // Arrange: Create a non-ADF object
        let value = Some(serde_json::json!({"foo": "bar"}));

        // Act: Extract description
        let result = extract_description(value);

        // Assert: Verify None is returned for non-ADF objects
        assert_eq!(result, None);
    }

    // Tests for parse_assignee_identifier
    #[test]
    fn test_parse_assignee_identifier_email() {
        // Arrange: Email string
        let input = "user@example.com";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify email is identified
        assert_eq!(
            result,
            AssigneeIdentifier::Email("user@example.com".to_string())
        );
    }

    #[test]
    fn test_parse_assignee_identifier_account_id() {
        // Arrange: Long alphanumeric string that looks like Jira accountId
        let input = "5b10a2844c20165700edge21g";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify accountId is identified
        assert_eq!(result, AssigneeIdentifier::AccountId(input.to_string()));
    }

    #[test]
    fn test_parse_assignee_identifier_display_name() {
        // Arrange: Display name with spaces
        let input = "John Doe";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify display name is identified
        assert_eq!(
            result,
            AssigneeIdentifier::DisplayName("John Doe".to_string())
        );
    }

    #[test]
    fn test_parse_assignee_identifier_single_word_name() {
        // Arrange: Single word display name
        let input = "Alice";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify display name is identified
        assert_eq!(result, AssigneeIdentifier::DisplayName("Alice".to_string()));
    }

    #[test]
    fn test_parse_assignee_identifier_me() {
        // Arrange: Special "me" keyword
        let input = "me";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify current user is identified
        assert_eq!(result, AssigneeIdentifier::CurrentUser);
    }

    #[test]
    fn test_parse_assignee_identifier_me_uppercase() {
        // Arrange: Special "ME" keyword (case-insensitive)
        let input = "ME";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify current user is identified (case-insensitive)
        assert_eq!(result, AssigneeIdentifier::CurrentUser);
    }

    #[test]
    fn test_parse_assignee_identifier_me_mixed_case() {
        // Arrange: Special "Me" keyword (case-insensitive)
        let input = "Me";

        // Act: Parse identifier
        let result = parse_assignee_identifier(input);

        // Assert: Verify current user is identified (case-insensitive)
        assert_eq!(result, AssigneeIdentifier::CurrentUser);
    }

    // Tests for find_transition_by_status
    #[test]
    fn test_find_transition_by_status_found() {
        // Arrange: Create transitions
        let transitions = vec![
            JiraTransition {
                id: "1".to_string(),
                name: "Start Progress".to_string(),
                to: JiraStatus {
                    name: "In Progress".to_string(),
                },
                is_available: None,
                has_screen: None,
            },
            JiraTransition {
                id: "2".to_string(),
                name: "Done".to_string(),
                to: JiraStatus {
                    name: "Done".to_string(),
                },
                is_available: None,
                has_screen: None,
            },
        ];

        // Act: Find transition
        let result = find_transition_by_status(&transitions, "In Progress");

        // Assert: Verify correct transition ID is returned
        assert_eq!(result, Some("1".to_string()));
    }

    #[test]
    fn test_find_transition_by_status_case_insensitive() {
        // Arrange: Create transitions
        let transitions = vec![JiraTransition {
            id: "3".to_string(),
            name: "Close".to_string(),
            to: JiraStatus {
                name: "Done".to_string(),
            },
            is_available: None,
            has_screen: None,
        }];

        // Act: Find transition with different case
        let result = find_transition_by_status(&transitions, "DONE");

        // Assert: Verify case-insensitive match works
        assert_eq!(result, Some("3".to_string()));
    }

    #[test]
    fn test_find_transition_by_status_not_found() {
        // Arrange: Create transitions
        let transitions = vec![JiraTransition {
            id: "1".to_string(),
            name: "Start".to_string(),
            to: JiraStatus {
                name: "In Progress".to_string(),
            },
            is_available: None,
            has_screen: None,
        }];

        // Act: Find non-existent transition
        let result = find_transition_by_status(&transitions, "Blocked");

        // Assert: Verify None is returned
        assert_eq!(result, None);
    }

    #[test]
    fn test_find_transition_by_status_empty_list() {
        // Arrange: Empty transitions list
        let transitions = vec![];

        // Act: Find transition
        let result = find_transition_by_status(&transitions, "Done");

        // Assert: Verify None is returned
        assert_eq!(result, None);
    }

    #[test]
    fn test_build_update_payload_all_fields() {
        let payload = build_update_payload(
            Some("High"),
            Some("Story"),
            Some("5b10a2844c20165700edge21g"),
            None,
            &IssueFieldOptions::default(),
        )
        .unwrap();

        assert_eq!(payload["fields"]["priority"]["name"], "High");
        assert_eq!(payload["fields"]["issuetype"]["name"], "Story");
        assert_eq!(
            payload["fields"]["assignee"]["id"],
            "5b10a2844c20165700edge21g"
        );
    }

    #[test]
    fn test_build_update_payload_single_field() {
        let payload =
            build_update_payload(Some("Low"), None, None, None, &IssueFieldOptions::default())
                .unwrap();

        assert_eq!(payload["fields"]["priority"]["name"], "Low");
        assert!(payload["fields"].get("issuetype").is_none());
        assert!(payload["fields"].get("assignee").is_none());
    }

    #[test]
    fn custom_fields_are_written_into_payloads_and_results() {
        let custom = vec![
            ("customfield_10016".to_string(), serde_json::json!(5)),
            (
                "customfield_10040".to_string(),
                serde_json::json!({"value": "Sweet"}),
            ),
        ];
        let options = IssueFieldOptions {
            custom_fields: &custom,
            ..Default::default()
        };
        let payload = build_update_payload(None, None, None, None, &options).unwrap();
        assert_eq!(payload["fields"]["customfield_10016"], 5);
        assert_eq!(payload["fields"]["customfield_10040"]["value"], "Sweet");
        let results = update_payload_results(&payload);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.success && r.value.is_some()));
    }

    #[test]
    fn test_build_update_payload_empty() {
        let payload =
            build_update_payload(None, None, None, None, &IssueFieldOptions::default()).unwrap();

        assert_eq!(payload, serde_json::json!({"fields": {}}));
        assert!(update_payload_results(&payload).is_empty());
    }

    #[test]
    fn test_build_update_payload_with_assignee() {
        let payload = build_update_payload(
            None,
            None,
            Some("account123"),
            None,
            &IssueFieldOptions::default(),
        )
        .unwrap();

        assert_eq!(payload["fields"]["assignee"]["id"], "account123");
    }

    #[test]
    fn test_build_update_payload_with_description() {
        let adf = serde_json::json!({
            "version": 1,
            "type": "doc",
            "content": [{
                "type": "paragraph",
                "content": [{ "type": "text", "text": "Updated description" }]
            }]
        });
        let payload =
            build_update_payload(None, None, None, Some(&adf), &IssueFieldOptions::default())
                .unwrap();

        assert_eq!(payload["fields"]["description"]["type"], "doc");
        assert_eq!(payload["fields"]["description"]["version"], 1);
        assert_eq!(
            payload["fields"]["description"]["content"][0]["content"][0]["text"],
            "Updated description"
        );
    }

    #[test]
    fn issue_payloads_set_each_metadata_field_and_combinations() {
        let labels = vec!["bug".to_string(), "api".to_string()];
        let components = vec!["Backend".to_string()];
        let cases = [
            IssueFieldOptions {
                labels: Some(&labels),
                ..Default::default()
            },
            IssueFieldOptions {
                components: Some(&components),
                ..Default::default()
            },
            IssueFieldOptions {
                due_date: Some("2024-02-29"),
                ..Default::default()
            },
            IssueFieldOptions {
                parent: Some("PROJ-1"),
                ..Default::default()
            },
            IssueFieldOptions {
                labels: Some(&labels),
                components: Some(&components),
                due_date: Some("2024-02-29"),
                parent: Some("PROJ-1"),
                ..Default::default()
            },
        ];
        let expected = [
            serde_json::json!({"labels": ["bug", "api"]}),
            serde_json::json!({"components": [{"name": "Backend"}]}),
            serde_json::json!({"duedate": "2024-02-29"}),
            serde_json::json!({"parent": {"key": "PROJ-1"}}),
            serde_json::json!({"labels": ["bug", "api"], "components": [{"name": "Backend"}], "duedate": "2024-02-29", "parent": {"key": "PROJ-1"}}),
        ];
        for (options, expected) in cases.iter().zip(expected) {
            let update = build_update_payload(None, None, None, None, options).unwrap();
            assert_eq!(update, serde_json::json!({"fields": expected}));
            let create = build_create_payload(
                &CreatePayloadInput {
                    summary: "Fix bug",
                    project: "PROJ",
                    issue_type: "Bug",
                    priority: None,
                    assignee_account_id: None,
                    description: None,
                },
                options,
            )
            .unwrap();
            let mut fields = expected;
            fields["summary"] = serde_json::json!("Fix bug");
            fields["project"] = serde_json::json!({"key": "PROJ"});
            fields["issuetype"] = serde_json::json!({"name": "Bug"});
            assert_eq!(create, serde_json::json!({"fields": fields}));
        }
    }

    #[test]
    fn metadata_clears_and_empty_sets_replace_values() {
        let clears = IssueFieldOptions {
            clear_labels: true,
            clear_components: true,
            clear_due_date: true,
            clear_parent: true,
            ..Default::default()
        };
        assert_eq!(
            build_update_payload(None, None, None, None, &clears).unwrap(),
            serde_json::json!({"fields": {"labels": [], "components": [], "duedate": null}, "update": {"parent": [{"set": {"none": true}}]}})
        );
        let empty = IssueFieldOptions {
            labels: Some(&[]),
            components: Some(&[]),
            ..Default::default()
        };
        assert_eq!(
            build_update_payload(None, None, None, None, &empty).unwrap(),
            serde_json::json!({"fields": {"labels": [], "components": []}})
        );
    }

    #[test]
    fn summary_payload_sets_fields_summary_and_reports_it() {
        let options = IssueFieldOptions {
            summary: Some("  New title "),
            ..Default::default()
        };
        let payload = build_update_payload(None, None, None, None, &options).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"fields": {"summary": "New title"}})
        );
        let results = update_payload_results(&payload);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].field, "summary");
        assert!(results[0].success);
        assert_eq!(results[0].value.as_deref(), Some("New title"));
    }

    #[test]
    fn summary_blank_is_rejected_before_payload() {
        for summary in ["", " ", "\t\n "] {
            let options = IssueFieldOptions {
                summary: Some(summary),
                ..Default::default()
            };
            assert_eq!(
                options.validate().unwrap_err(),
                JiraRequestError::BlankValue("summary")
            );
            assert_eq!(
                build_update_payload(None, None, None, None, &options).unwrap_err(),
                JiraRequestError::BlankValue("summary")
            );
        }
    }

    #[test]
    fn parent_clear_payload_and_results() {
        let options = IssueFieldOptions {
            clear_parent: true,
            ..Default::default()
        };
        let payload = build_update_payload(None, None, None, None, &options).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"fields": {}, "update": {"parent": [{"set": {"none": true}}]}})
        );
        let results = update_payload_results(&payload);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].field, "parent");
        assert!(results[0].success);
        assert_eq!(results[0].value.as_deref(), Some("(cleared)"));
        assert!(results[0].error.is_none());
        let payload = build_update_payload(Some("High"), None, None, None, &options).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"fields": {"priority": {"name": "High"}}, "update": {"parent": [{"set": {"none": true}}]}})
        );
        let results = update_payload_results(&payload);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].field, "priority");
        assert_eq!(results[0].value.as_deref(), Some("High"));
        assert_eq!(results[1].field, "parent");
    }

    #[test]
    fn metadata_rejects_conflicts_blank_values_and_invalid_dates() {
        let values = vec!["value".to_string()];
        for options in [
            IssueFieldOptions {
                labels: Some(&values),
                clear_labels: true,
                ..Default::default()
            },
            IssueFieldOptions {
                components: Some(&values),
                clear_components: true,
                ..Default::default()
            },
            IssueFieldOptions {
                due_date: Some("2026-01-01"),
                clear_due_date: true,
                ..Default::default()
            },
            IssueFieldOptions {
                parent: Some("PROJ-1"),
                clear_parent: true,
                ..Default::default()
            },
        ] {
            assert!(matches!(
                options.validate(),
                Err(JiraRequestError::SetClearConflict(_))
            ));
        }
        for date in [
            "",
            "2026-2-01",
            "2026-02-1",
            "2026-02-29",
            "2024-02-30",
            "2026-13-01",
            "2026-01-00",
            "2026-01-01T00:00:00Z",
            " 2026-01-01",
        ] {
            let options = IssueFieldOptions {
                due_date: Some(date),
                ..Default::default()
            };
            assert_eq!(
                build_update_payload(None, None, None, None, &options).unwrap_err(),
                JiraRequestError::InvalidDueDate
            );
        }
        let blank = vec![" ".to_string()];
        for options in [
            IssueFieldOptions {
                labels: Some(&blank),
                ..Default::default()
            },
            IssueFieldOptions {
                components: Some(&blank),
                ..Default::default()
            },
            IssueFieldOptions {
                parent: Some(""),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                options.validate(),
                Err(JiraRequestError::BlankValue(_))
            ));
        }
    }

    #[test]
    fn create_payload_preserves_existing_fields_and_omits_missing_metadata() {
        let description = markdown_to_adf("**Details**");
        let payload = build_create_payload(
            &CreatePayloadInput {
                summary: "Task",
                project: "PROD",
                issue_type: "Task",
                priority: Some("High"),
                assignee_account_id: Some("account123"),
                description: Some(&description),
            },
            &IssueFieldOptions::default(),
        )
        .unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"fields": {"summary": "Task", "project": {"key": "PROD"}, "issuetype": {"name": "Task"}, "priority": {"name": "High"}, "assignee": {"id": "account123"}, "description": description}})
        );
    }

    #[test]
    fn test_format_file_size_zero() {
        assert_eq!(format_file_size(0), "0 B");
    }

    #[test]
    fn test_format_file_size_bytes() {
        assert_eq!(format_file_size(500), "500 B");
        assert_eq!(format_file_size(1), "1 B");
        assert_eq!(format_file_size(1023), "1023 B");
    }

    #[test]
    fn test_format_file_size_kilobytes() {
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(10240), "10.0 KB");
    }

    #[test]
    fn test_format_file_size_megabytes() {
        assert_eq!(format_file_size(1048576), "1.0 MB");
        assert_eq!(format_file_size(5242880), "5.0 MB");
    }

    #[test]
    fn test_format_file_size_gigabytes() {
        assert_eq!(format_file_size(1073741824), "1.0 GB");
        assert_eq!(format_file_size(2147483648), "2.0 GB");
    }

    // Tests for transform_attachment_response
    #[test]
    fn test_transform_attachment_response_empty() {
        let result = transform_attachment_response(vec![]);
        assert!(result.is_empty());
    }

    #[test]
    fn test_transform_attachment_response_single() {
        let raw = vec![JiraAttachmentResponse {
            id: "12345".to_string(),
            filename: "report.pdf".to_string(),
            mime_type: "application/pdf".to_string(),
            size: 2048,
            created: "2024-01-15T10:30:00Z".to_string(),
            content: "https://example.com/attachments/12345".to_string(),
        }];

        let result = transform_attachment_response(raw);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, "12345");
        assert_eq!(result[0].filename, "report.pdf");
        assert_eq!(result[0].mime_type, "application/pdf");
        assert_eq!(result[0].size_bytes, 2048);
        assert_eq!(result[0].size_human, "2.0 KB");
        assert_eq!(result[0].created, "2024-01-15T10:30:00Z");
    }

    #[test]
    fn test_transform_attachment_response_multiple() {
        let raw = vec![
            JiraAttachmentResponse {
                id: "1".to_string(),
                filename: "small.txt".to_string(),
                mime_type: "text/plain".to_string(),
                size: 100,
                created: "2024-01-01T00:00:00Z".to_string(),
                content: "https://example.com/1".to_string(),
            },
            JiraAttachmentResponse {
                id: "2".to_string(),
                filename: "large.zip".to_string(),
                mime_type: "application/zip".to_string(),
                size: 5242880,
                created: "2024-01-02T00:00:00Z".to_string(),
                content: "https://example.com/2".to_string(),
            },
        ];

        let result = transform_attachment_response(raw);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].size_human, "100 B");
        assert_eq!(result[1].size_human, "5.0 MB");
    }

    // Tests for transform_ticket_response with attachments
    #[test]
    fn test_transform_ticket_response_with_attachments() {
        let issue = create_extended_issue_response("PROJ-500", "Attachment test", "Open", None);

        let attachments = vec![AttachmentOutput {
            id: "att-1".to_string(),
            filename: "screenshot.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 4096,
            size_human: "4.0 KB".to_string(),
            created: "2024-06-01T12:00:00Z".to_string(),
        }];

        let output = transform_ticket_response(issue, vec![], attachments);
        assert_eq!(output.attachments.len(), 1);
        assert_eq!(output.attachments[0].filename, "screenshot.png");
    }

    // Tests for markdown_to_adf

    #[test]
    fn test_markdown_to_adf_empty_input() {
        let result = markdown_to_adf("");
        assert_eq!(result["version"], 1);
        assert_eq!(result["type"], "doc");
        assert_eq!(result["content"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn test_markdown_to_adf_single_paragraph() {
        let result = markdown_to_adf("Hello world");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "paragraph");
        assert_eq!(content[0]["content"][0]["text"], "Hello world");
    }

    #[test]
    fn test_markdown_to_adf_heading() {
        let result = markdown_to_adf("## My Heading");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "heading");
        assert_eq!(content[0]["attrs"]["level"], 2);
        assert_eq!(content[0]["content"][0]["text"], "My Heading");
    }

    #[test]
    fn test_markdown_to_adf_code_block() {
        let result = markdown_to_adf("```rust\nfn main() {}\n```");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "codeBlock");
        assert_eq!(content[0]["attrs"]["language"], "rust");
        assert_eq!(content[0]["content"][0]["text"], "fn main() {}");
    }

    #[test]
    fn test_markdown_to_adf_code_block_no_language() {
        let result = markdown_to_adf("```\nsome code\n```");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "codeBlock");
        assert!(content[0].get("attrs").is_none());
    }

    #[test]
    fn test_markdown_to_adf_bullet_list() {
        let result = markdown_to_adf("- first\n- second\n- third");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "bulletList");
        let items = content[0]["content"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["content"][0]["content"][0]["text"], "first");
    }

    #[test]
    fn test_markdown_to_adf_ordered_list() {
        let result = markdown_to_adf("1. first\n2. second");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "orderedList");
        let items = content[0]["content"].as_array().unwrap();
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn test_markdown_to_adf_mixed_content() {
        let md =
            "# Title\n\nA paragraph with **bold**.\n\n- item one\n- item two\n\n```\ncode\n```";
        let result = markdown_to_adf(md);
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "heading");
        assert_eq!(content[1]["type"], "paragraph");
        assert_eq!(content[2]["type"], "bulletList");
        assert_eq!(content[3]["type"], "codeBlock");
    }

    #[test]
    fn test_markdown_to_adf_two_paragraphs() {
        let result = markdown_to_adf("First paragraph.\n\nSecond paragraph.");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "paragraph");
        assert_eq!(content[1]["type"], "paragraph");
    }

    // Tests for parse_inline_marks (via markdown_to_adf)

    #[test]
    fn test_inline_bold_in_paragraph() {
        let result = markdown_to_adf("hello **bold** world");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 3);
        assert_eq!(inlines[0]["text"], "hello ");
        assert_eq!(inlines[1]["text"], "bold");
        assert_eq!(inlines[1]["marks"][0]["type"], "strong");
        assert_eq!(inlines[2]["text"], " world");
    }

    #[test]
    fn test_inline_italic_in_paragraph() {
        let result = markdown_to_adf("hello *italic* world");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines[1]["text"], "italic");
        assert_eq!(inlines[1]["marks"][0]["type"], "em");
    }

    #[test]
    fn test_inline_bold_italic_in_paragraph() {
        let result = markdown_to_adf("***both***");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 1);
        assert_eq!(inlines[0]["text"], "both");
        assert_eq!(inlines[0]["marks"][0]["type"], "strong");
        assert_eq!(inlines[0]["marks"][1]["type"], "em");
    }

    #[test]
    fn test_inline_code_in_paragraph() {
        let result = markdown_to_adf("use `println!` macro");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 3);
        assert_eq!(inlines[1]["text"], "println!");
        assert_eq!(inlines[1]["marks"][0]["type"], "code");
    }

    #[test]
    fn test_inline_link_in_paragraph() {
        let result = markdown_to_adf("click [here](https://example.com) now");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 3);
        assert_eq!(inlines[1]["text"], "here");
        assert_eq!(inlines[1]["marks"][0]["type"], "link");
        assert_eq!(
            inlines[1]["marks"][0]["attrs"]["href"],
            "https://example.com"
        );
    }

    #[test]
    fn test_inline_unclosed_bold() {
        let result = markdown_to_adf("hello **unclosed");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 1);
        assert_eq!(inlines[0]["text"], "hello **unclosed");
    }

    #[test]
    fn test_inline_unclosed_backtick() {
        let result = markdown_to_adf("hello `unclosed");
        let inlines = result["content"][0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 1);
        assert_eq!(inlines[0]["text"], "hello `unclosed");
    }

    #[test]
    fn test_markdown_to_adf_heading_with_inline_marks() {
        let result = markdown_to_adf("# Title with **bold**");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "heading");
        let inlines = content[0]["content"].as_array().unwrap();
        assert_eq!(inlines.len(), 2);
        assert_eq!(inlines[0]["text"], "Title with ");
        assert_eq!(inlines[1]["text"], "bold");
        assert_eq!(inlines[1]["marks"][0]["type"], "strong");
    }

    #[test]
    fn test_markdown_to_adf_star_bullet_list() {
        let result = markdown_to_adf("* alpha\n* beta");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "bulletList");
        let items = content[0]["content"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["content"][0]["content"][0]["text"], "alpha");
    }

    #[test]
    fn test_markdown_to_adf_hashtag_is_paragraph_not_heading() {
        // CommonMark requires a space after # for headings; #hashtag should be a paragraph
        let result = markdown_to_adf("#hashtag");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "paragraph");
        assert_eq!(content[0]["content"][0]["text"], "#hashtag");
    }

    const MRR_TABLE_THEN_LIST: &str = "| Account | Start MRR (Sep 1) | End MRR |\n| --- | ---: | ---: |\n| A | $100 | $104 |\n| **B** | $200 | $210 |\n\n1. first\n2. second\n3. third";

    #[test]
    fn test_markdown_to_adf_table_structure() {
        let result = markdown_to_adf(MRR_TABLE_THEN_LIST);
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "table");
        let rows = content[0]["content"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r["type"] == "tableRow"));
        let header = rows[0]["content"].as_array().unwrap();
        assert_eq!(header.len(), 3);
        assert!(header.iter().all(|c| c["type"] == "tableHeader"));
        assert_eq!(header[1]["content"][0]["type"], "paragraph");
        assert_eq!(
            header[1]["content"][0]["content"][0]["text"],
            "Start MRR (Sep 1)"
        );
        let body = rows[1]["content"].as_array().unwrap();
        assert!(body.iter().all(|c| c["type"] == "tableCell"));
        assert_eq!(body[2]["content"][0]["content"][0]["text"], "$104");
    }

    #[test]
    fn test_markdown_to_adf_table_cell_inline_marks() {
        let result = markdown_to_adf(MRR_TABLE_THEN_LIST);
        let cell = &result["content"][0]["content"][2]["content"][0];
        assert_eq!(cell["content"][0]["content"][0]["text"], "B");
        assert_eq!(
            cell["content"][0]["content"][0]["marks"][0]["type"],
            "strong"
        );
    }

    #[test]
    fn test_markdown_to_adf_table_alignment_markers_accepted() {
        let result = markdown_to_adf("| L | C | R |\n| :--- | :---: | ---: |\n| a | b | c |");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "table");
        assert_eq!(
            content[0]["content"][1]["content"][1]["content"][0]["content"][0]["text"],
            "b"
        );
    }

    #[test]
    fn test_markdown_to_adf_table_then_ordered_list() {
        let result = markdown_to_adf(MRR_TABLE_THEN_LIST);
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[1]["type"], "orderedList");
        assert_eq!(content[1]["content"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn test_markdown_to_adf_pipe_line_without_delimiter_is_paragraph() {
        let result = markdown_to_adf("a | b | c");
        assert_eq!(result["content"][0]["type"], "paragraph");
    }

    #[test]
    fn test_markdown_to_adf_ordered_list_default_start_has_no_order_attr() {
        let result = markdown_to_adf("1. a\n2. b");
        assert_eq!(result["content"][0]["type"], "orderedList");
        assert!(result["content"][0].get("attrs").is_none());
    }

    #[test]
    fn test_markdown_to_adf_ordered_list_keeps_start_number() {
        let result = markdown_to_adf("3. a\n4. b");
        assert_eq!(result["content"][0]["type"], "orderedList");
        assert_eq!(result["content"][0]["attrs"]["order"], 3);
    }

    #[test]
    fn test_markdown_to_adf_ordered_list_after_paragraph_without_blank_line() {
        let result = markdown_to_adf("Steps:\n1. a\n2. b");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "paragraph");
        assert_eq!(content[1]["type"], "orderedList");
    }

    #[test]
    fn test_render_adf_ordered_list_is_numbered_not_bulleted() {
        let adf = markdown_to_adf("1. first\n2. second\n3. third");
        let rendered = render_adf(&adf).unwrap();
        assert_eq!(rendered, "1. first\n2. second\n3. third");
    }

    #[test]
    fn test_render_adf_ordered_list_honors_start_number() {
        let adf = markdown_to_adf("3. a\n4. b");
        assert_eq!(render_adf(&adf).unwrap(), "3. a\n4. b");
    }

    #[test]
    fn test_render_adf_table_then_ordered_list_round_trip() {
        let rendered = render_adf(&markdown_to_adf(MRR_TABLE_THEN_LIST)).unwrap();
        assert!(rendered.starts_with(
            "| Account | Start MRR (Sep 1) | End MRR |\n| --- | --- | --- |\n| A | $100 | $104 |\n"
        ));
        assert!(rendered.contains("1. first\n2. second\n3. third"));
        assert!(!rendered.contains('•'));
    }

    #[test]
    fn test_transform_sprint_list_response_basic() {
        let response = JiraSprintListResponse {
            max_results: 50,
            start_at: 0,
            is_last: true,
            values: vec![JiraSprintResponse {
                id: 42,
                name: "Sprint 30".to_string(),
                state: "active".to_string(),
                start_date: Some("2026-02-10T00:00:00.000Z".to_string()),
                end_date: Some("2026-02-24T00:00:00.000Z".to_string()),
                complete_date: None,
            }],
        };
        let output = transform_sprint_list_response(response);
        assert_eq!(output.sprints.len(), 1);
        assert_eq!(output.total, 1);
        assert!(!output.has_more);
        assert_eq!(output.sprints[0].id, 42);
        assert_eq!(output.sprints[0].name, "Sprint 30");
    }

    #[test]
    fn test_transform_sprint_list_response_empty() {
        let response = JiraSprintListResponse {
            max_results: 50,
            start_at: 0,
            is_last: true,
            values: vec![],
        };
        let output = transform_sprint_list_response(response);
        assert!(output.sprints.is_empty());
        assert_eq!(output.total, 0);
        assert!(!output.has_more);
    }

    #[test]
    fn test_transform_sprint_list_response_has_more() {
        let response = JiraSprintListResponse {
            max_results: 50,
            start_at: 0,
            is_last: false,
            values: vec![JiraSprintResponse {
                id: 1,
                name: "Sprint 1".to_string(),
                state: "closed".to_string(),
                start_date: None,
                end_date: None,
                complete_date: Some("2026-01-15T00:00:00.000Z".to_string()),
            }],
        };
        let output = transform_sprint_list_response(response);
        assert!(output.has_more);
        assert_eq!(output.total, 1);
    }

    #[test]
    fn board_list_request_encodes_pagination_and_filters() {
        let request = build_board_list_request(
            "https://example.atlassian.net/",
            &BoardListFilter {
                project: Some("PROJ".to_string()),
                name: Some("Delivery board".to_string()),
                board_type: Some(JiraBoardType::Scrum),
            },
            50,
            50,
        )
        .unwrap();
        let url = reqwest::Url::parse(&request.url).unwrap();
        assert_eq!(url.path(), "/rest/agile/1.0/board");
        let query = url
            .query_pairs()
            .into_owned()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(query["startAt"], "50");
        assert_eq!(query["maxResults"], "50");
        assert_eq!(query["type"], "scrum");
        assert_eq!(query["name"], "Delivery board");
        assert_eq!(query["projectKeyOrId"], "PROJ");
    }

    #[test]
    fn board_list_request_rejects_blank_filter() {
        let error = build_board_list_request(
            "https://example.atlassian.net",
            &BoardListFilter {
                project: Some("  ".to_string()),
                ..BoardListFilter::default()
            },
            0,
            50,
        )
        .unwrap_err();
        assert_eq!(error, JiraRequestError::BlankValue("project"));
    }

    #[test]
    fn board_list_parser_flattens_project_location_and_next_page() {
        let page = parse_board_list_response(
            r#"{"maxResults":50,"startAt":0,"isLast":false,"total":51,"values":[{"id":7,"name":"Delivery","type":"scrum","location":{"projectId":10001,"projectKey":"PROJ","projectName":"Project"}}]}"#,
        )
        .unwrap();
        assert_eq!(page.total, 51);
        assert_eq!(page.next_start_at, Some(50));
        assert_eq!(page.boards.len(), 1);
        assert_eq!(page.boards[0].id, 7);
        assert_eq!(page.boards[0].project_key.as_deref(), Some("PROJ"));
    }

    #[test]
    fn board_list_parser_handles_board_without_project_location() {
        let page = parse_board_list_response(
            r#"{"maxResults":50,"startAt":0,"isLast":true,"total":1,"values":[{"id":8,"name":"Personal","type":"kanban"}]}"#,
        )
        .unwrap();
        assert_eq!(page.next_start_at, None);
        assert_eq!(page.boards[0].project_id, None);
        assert_eq!(page.boards[0].project_name, None);
    }

    #[test]
    fn board_list_parser_rejects_non_advancing_page() {
        let error = parse_board_list_response(
            r#"{"maxResults":0,"startAt":0,"isLast":false,"total":1,"values":[]}"#,
        )
        .unwrap_err();
        assert!(matches!(error, JiraRequestError::InvalidResponse(_)));
    }

    #[test]
    fn test_find_sprint_by_name_exact() {
        let sprints = vec![
            JiraSprintResponse {
                id: 155,
                name: "Sprint 29".to_string(),
                state: "active".to_string(),
                start_date: None,
                end_date: None,
                complete_date: None,
            },
            JiraSprintResponse {
                id: 156,
                name: "Sprint 30".to_string(),
                state: "future".to_string(),
                start_date: None,
                end_date: None,
                complete_date: None,
            },
        ];
        assert_eq!(find_sprint_by_name(&sprints, "Sprint 30"), Some(156));
    }

    #[test]
    fn test_find_sprint_by_name_case_insensitive() {
        let sprints = vec![JiraSprintResponse {
            id: 156,
            name: "Sprint 30".to_string(),
            state: "future".to_string(),
            start_date: None,
            end_date: None,
            complete_date: None,
        }];
        assert_eq!(find_sprint_by_name(&sprints, "sprint 30"), Some(156));
    }

    #[test]
    fn test_find_sprint_by_name_not_found() {
        let sprints = vec![JiraSprintResponse {
            id: 156,
            name: "Sprint 30".to_string(),
            state: "future".to_string(),
            start_date: None,
            end_date: None,
            complete_date: None,
        }];
        assert_eq!(find_sprint_by_name(&sprints, "Sprint 99"), None);
    }

    #[test]
    fn test_find_sprint_by_name_empty_list() {
        let sprints: Vec<JiraSprintResponse> = vec![];
        assert_eq!(find_sprint_by_name(&sprints, "Sprint 30"), None);
    }

    #[test]
    fn test_transform_comment_response_basic() {
        let raw = JiraComment {
            comment_id: "1".to_string(),
            body: serde_json::json!({
                "type": "doc",
                "content": [{
                    "type": "paragraph",
                    "content": [{ "type": "text", "text": "This is a test" }]
                }]
            }),
            created_at: "2024-10-01T12:00:00Z".to_string(),
            author: Some(JiraAssignee {
                display_name: Some("John Doe".to_string()),
                email_address: Some("john@example.com".to_string()),
            }),
        };
        let output = transform_comment_response("PROJ-1", raw);
        assert_eq!(output.ticket_key, "PROJ-1");
        assert_eq!(output.comment_id, "1");
        assert_eq!(output.author, Some("John Doe".to_string()));
        assert_eq!(output.body, Some("This is a test".to_string()));
        assert_eq!(output.created_at, "2024-10-01T12:00:00Z");
    }

    #[test]
    fn test_transform_comment_response_no_author() {
        let raw = JiraComment {
            comment_id: "2".to_string(),
            body: serde_json::json!({
                "type": "doc",
                "content": [{ "type": "paragraph", "content": [] }]
            }),
            created_at: "2024-10-02T13:00:00Z".to_string(),
            author: None,
        };
        let output = transform_comment_response("PROJ-2", raw);
        assert_eq!(output.author, None);
    }

    #[test]
    fn test_transform_comment_response_email_fallback() {
        let raw = JiraComment {
            comment_id: "3".to_string(),
            body: serde_json::json!({
                "type": "doc",
                "content": [{ "type": "paragraph", "content": [] }]
            }),
            created_at: "2024-10-03T14:00:00Z".to_string(),
            author: Some(JiraAssignee {
                display_name: None,
                email_address: Some("jane@example.com".to_string()),
            }),
        };
        let output = transform_comment_response("PROJ-3", raw);
        assert_eq!(output.author, Some("jane@example.com".to_string()));
    }

    #[test]
    fn test_transform_comment_list_response_empty() {
        let result = transform_comment_list_response("PROJ-1", vec![]);
        assert!(result.is_empty());
    }

    #[test]
    fn test_transform_comment_list_response_multiple() {
        let comments = vec![
            JiraComment {
                comment_id: "1".to_string(),
                body: serde_json::json!({
                    "type": "doc",
                    "content": [{
                        "type": "paragraph",
                        "content": [{ "type": "text", "text": "First comment" }]
                    }]
                }),
                created_at: "2024-10-01T12:00:00Z".to_string(),
                author: Some(JiraAssignee {
                    display_name: Some("John Doe".to_string()),
                    email_address: None,
                }),
            },
            JiraComment {
                comment_id: "2".to_string(),
                body: serde_json::json!({
                    "type": "doc",
                    "content": [{
                        "type": "paragraph",
                        "content": [{ "type": "text", "text": "Second comment" }]
                    }]
                }),
                created_at: "2024-10-02T13:00:00Z".to_string(),
                author: None,
            },
        ];

        let result = transform_comment_list_response("PROJ-1", comments);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].comment_id, "1");
        assert_eq!(result[0].ticket_key, "PROJ-1");
        assert_eq!(result[0].author, Some("John Doe".to_string()));
        assert_eq!(result[1].comment_id, "2");
        assert_eq!(result[1].ticket_key, "PROJ-1");
        assert_eq!(result[1].author, None);
    }

    #[test]
    fn parse_user_search_accepts_bare_array() {
        let body = r#"[{"accountId":"a1","displayName":"Ann","emailAddress":"ann@x.io"}]"#;
        let users = parse_user_search_response(body).unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].account_id, "a1");
    }

    #[test]
    fn parse_user_search_accepts_values_object() {
        let body = r#"{"startAt":0,"maxResults":50,"total":1,"isLast":true,"values":[{"accountId":"a2","displayName":"Bob"}]}"#;
        let users = parse_user_search_response(body).unwrap();
        assert_eq!(users[0].account_id, "a2");
    }

    #[test]
    fn parse_user_search_accepts_users_object() {
        let body = r#"{"users":[{"accountId":"a3"}]}"#;
        let users = parse_user_search_response(body).unwrap();
        assert_eq!(users[0].account_id, "a3");
    }

    #[test]
    fn parse_user_search_empty_object_is_empty() {
        assert!(parse_user_search_response("{}").unwrap().is_empty());
    }

    #[test]
    fn parse_user_search_rejects_garbage() {
        assert!(parse_user_search_response("\"nope\"").is_err());
    }

    #[test]
    fn parse_assignee_identifier_colon_account_id() {
        let input = "712020:1b2c3d4e-5f60-4a7b-8c9d-0e1f2a3b4c5d";
        assert_eq!(
            parse_assignee_identifier(input),
            AssigneeIdentifier::AccountId(input.to_string())
        );
    }

    #[test]
    fn parse_assignee_identifier_hex24_account_id() {
        let hex = "5b10a2844c20165700ab21ac";
        assert_eq!(hex.len(), 24);
        assert_eq!(
            parse_assignee_identifier(hex),
            AssigneeIdentifier::AccountId(hex.to_string())
        );
    }

    fn sample_users() -> Vec<JiraUser> {
        vec![
            JiraUser {
                account_id: "a1".into(),
                display_name: Some("Luis Ramirez".into()),
                email_address: Some("luis@x.io".into()),
            },
            JiraUser {
                account_id: "a2".into(),
                display_name: Some("Ann Lee".into()),
                email_address: None,
            },
        ]
    }

    #[test]
    fn find_user_by_name_is_case_insensitive_word_match() {
        let users = sample_users();
        assert_eq!(
            find_user_by_name(&users, "luis ramirez")
                .unwrap()
                .account_id,
            "a1"
        );
        assert!(find_user_by_name(&users, "zed").is_none());
    }

    #[test]
    fn find_user_by_email_matches_exact_then_partial() {
        let users = sample_users();
        assert_eq!(
            find_user_by_email(&users, "LUIS@x.io").unwrap().account_id,
            "a1"
        );
        assert!(find_user_by_email(&users, "ann@x.io").is_none());
    }
}

pub mod status;

pub mod fields;
