pub mod aliases;
mod annotations;
mod atlassian;
mod call_tool;
mod execute;
pub mod find_tools;
mod gateway;
mod github;
mod hn;
pub(crate) mod http_request;
mod images;
mod linear;
mod md;
mod mermaid;
mod pdf;
mod plan;
pub mod schema;
mod trace;
mod work_status;

#[cfg(test)]
mod conformance_tests;
#[cfg(test)]
mod http_tests;

use crate::sandbox::trace::{operator_policy, permission};
use mcptools_core::gateway::ToolSource;
use mcptools_core::trace::{
    authorize, operator_denial_message, Access, Grants, PermissionKind, POLICY_UNAVAILABLE_MESSAGE,
};
use serde::{Deserialize, Serialize};

pub use super::{JsonRpcError, ServeFlags, Tool, ToolKind};
pub use find_tools::find_tools;

#[derive(Debug, Serialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Serialize)]
pub struct ServerCapabilities {
    pub tools: Option<ToolsCapability>,
    pub resources: Option<ResourcesCapability>,
}

#[derive(Debug, Serialize)]
pub struct ToolsCapability {}

#[derive(Debug, Serialize)]
pub struct ResourcesCapability {}

#[derive(Debug, Serialize)]
pub struct InitializeResult {
    #[serde(rename = "protocolVersion")]
    pub protocol_version: String,
    pub capabilities: ServerCapabilities,
    #[serde(rename = "serverInfo")]
    pub server_info: ServerInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ToolsList {
    pub tools: Vec<Tool>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ToolAnnotations {
    #[serde(rename = "readOnlyHint")]
    pub read_only: bool,
    #[serde(rename = "destructiveHint")]
    pub destructive: bool,
}

pub fn annotations_for(tool: &Tool) -> ToolAnnotations {
    ToolAnnotations {
        read_only: tool.kind == ToolKind::Read,
        destructive: tool.destructive,
    }
}

#[derive(Debug, Deserialize)]
pub struct CallToolParams {
    pub name: String,
    pub arguments: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct CallToolResult {
    pub content: Vec<Content>,
    #[serde(rename = "structuredContent", skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<serde_json::Value>,
    #[serde(rename = "isError", skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum Content {
    #[serde(rename = "text")]
    Text { text: String },
}

pub fn to_dual_result(value: impl Serialize) -> Result<serde_json::Value, JsonRpcError> {
    let structured = serde_json::to_value(&value).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Serialization error: {e}"),
        data: None,
    })?;
    let text = serde_json::to_string_pretty(&structured).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Serialization error: {e}"),
        data: None,
    })?;
    let result = CallToolResult {
        content: vec![Content::Text { text }],
        structured_content: Some(structured),
        is_error: None,
    };
    serde_json::to_value(result).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Internal error: {e}"),
        data: None,
    })
}

pub fn to_dual_result_projected(
    value: impl Serialize,
    fields: Option<&[String]>,
    tool: &str,
) -> Result<serde_json::Value, JsonRpcError> {
    let Some(fields) = fields.filter(|fields| !fields.is_empty()) else {
        return to_dual_result(value);
    };
    let structured = serde_json::to_value(&value).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Serialization error: {e}"),
        data: None,
    })?;
    let schema = registered_tools()
        .into_iter()
        .find(|candidate| candidate.name == tool)
        .map(|candidate| candidate.output_schema);
    let projected = mcptools_core::projection::project(structured, fields, schema.as_ref())
        .map_err(|e| JsonRpcError {
            code: -32602,
            message: format!("Unknown field path: \"{}\"", e.path),
            data: None,
        })?;
    to_dual_result(projected)
}

pub const CODE_MODE_INSTRUCTIONS: &str = "Plan the whole task first, then write one script and run it with execute; do not chain single call_tool calls. Poll or wait inside the script with setTimeout (timeoutSecs raises the limit), and use fetch for allowlisted HTTP (GET/HEAD are reads; other methods need allowWrites). Use find_tools for tool names and shapes. Read errors to self-correct: did-you-mean names the right tool, denied needs allowWrites or allowSpend.";

pub fn handle_initialize(flags: ServeFlags) -> Result<serde_json::Value, JsonRpcError> {
    let result = InitializeResult {
        protocol_version: "2025-06-18".to_string(),
        capabilities: ServerCapabilities {
            tools: Some(ToolsCapability {}),
            resources: Some(ResourcesCapability {}),
        },
        server_info: ServerInfo {
            name: "mcptools".to_string(),
            version: env!("MCPTOOLS_VERSION").to_string(),
        },
        instructions: flags.code_mode.then(|| CODE_MODE_INSTRUCTIONS.to_string()),
    };

    serde_json::to_value(result).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Internal error: {e}"),
        data: None,
    })
}

pub fn registered_tools() -> Vec<Tool> {
    let mut tools = builtin_tools();
    tools.extend(crate::gateway::tools().iter().map(|tool| Tool {
        name: tool.name.clone(),
        description: tool.description.clone(),
        input_schema: tool.input_schema.clone(),
        output_schema: match tool.source {
            ToolSource::Mcp(_) => {
                serde_json::json!({"type": "object", "additionalProperties": true})
            }
            ToolSource::Cli(_) => schema::output_schema_for::<crate::gateway::CliOutput>(),
        },
        summary: match tool.source {
            ToolSource::Mcp(_) => "Local upstream MCP tool",
            ToolSource::Cli(_) => "Local command-line program",
        },
        kind: if tool.requires_spend {
            ToolKind::Spend
        } else if tool.requires_writes {
            ToolKind::Write
        } else {
            ToolKind::Read
        },
        destructive: true,
    }));
    tools
}

pub fn reserved_names() -> impl Iterator<Item = String> {
    builtin_tools().into_iter().map(|tool| tool.name).chain(
        aliases::HIDDEN_ALIASES
            .iter()
            .map(|(alias, _)| (*alias).to_string()),
    )
}

pub fn builtin_tools() -> Vec<Tool> {
    static BUILTINS: std::sync::OnceLock<Vec<Tool>> = std::sync::OnceLock::new();
    BUILTINS.get_or_init(build_builtin_tools).clone()
}

#[cfg(test)]
static BUILTIN_BUILDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn build_builtin_tools() -> Vec<Tool> {
    #[cfg(test)]
    BUILTIN_BUILDS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    vec![
        Tool {
            name: "plan_close".into(),
            description: "Close a plan share window immediately. The persisted token and plan remain unchanged. Page, snapshot and save requests return 404 until plan_url or plan_write opens a fresh window. Requires allowWrites.".into(),
            summary: "Revoke access to a shared plan",
            kind: ToolKind::Write,
            destructive: true,
            input_schema: schema::input_schema_for::<mcptools_core::plan_store::UrlArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::plan_store::CloseOutput>(),
        },
        Tool {
            name: "plan_diff".into(),
            description: "Return {diff}, the text changes since the last plan_diff call, then atomically replace baseline.tldr with the current snapshot. A missing baseline starts at the current snapshot and returns an empty diff. Unknown plans or malformed snapshots fail without advancing the baseline. Requires allowWrites because reading advances the baseline.".into(),
            summary: "Read plan changes and advance the stored baseline",
            kind: ToolKind::Write,
            destructive: true,
            input_schema: schema::input_schema_for::<mcptools_core::plan_store::UrlArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::plan_store::DiffOutput>(),
        },
        Tool {
            name: "mermaid_to_tldraw".into(),
            description: "Render Mermaid flowchart, sequence, state, class or ER source in headless Chrome (bundled Mermaid 11.12.0), map its geometry to tldraw ops and apply them to a board through tldraw_apply_ops in batches (env MCPTOOLS_MERMAID_OP_LIMIT or [mcp].mermaid_op_limit, default 200). routes 'bound' (default) draws arrows bound to shapes; 'path' draws Mermaid's own routes as paths. Never takes a screenshot; above ~200 shapes tldraw_get_cluster_screenshot fails, so screenshot smaller clusters. Other diagram types return an \"unsupported diagram type\" error. Requires allowWrites and a visible tldraw board tab.".into(),
            summary: "Draw a Mermaid flowchart, sequence, state, class or ER diagram on a tldraw board",
            kind: ToolKind::Write,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::mermaid_tldraw::MermaidToTldrawArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::mermaid_tldraw::MermaidToTldrawOutput>(),
        },
        Tool {
            name: "plan_png".into(),
            description: "Return {path}, the absolute path of the latest plan PNG. If the PNG is missing or older than the board, renders it in headless Chrome 156+ (~3-5 s) and writes latest.png.".into(),
            summary: "Get the absolute path of the latest saved plan PNG",
            kind: ToolKind::Read,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::plan_store::UrlArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::plan_store::PngOutput>(),
        },
        Tool {
            name: "plan_write".into(),
            description: "Validate, lay out and store a short-form plan as a tldraw snapshot. Updates preserve existing node positions and the per-plan URL token, and increment the revision. Opens a share window to now plus share_seconds (60–86400, default MCPTOOLS_DIAGRAM_SHARE_SECONDS or 1800). Invalid input writes nothing. Requires allowWrites. URL host and port use MCPTOOLS_DIAGRAM_HOST and MCPTOOLS_DIAGRAM_PORT, defaulting to 127.0.0.1:5199.".into(),
            summary: "Store a laid-out plan diagram and return its URL and revision",
            kind: ToolKind::Write,
            destructive: true,
            input_schema: schema::input_schema_for::<mcptools_core::plan_store::WriteArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::plan_store::WriteOutput>(),
        },
        Tool {
            name: "plan_url".into(),
            description: "Return the URL for an existing stored plan using its persisted 128-bit token and open or extend its share window to now plus share_seconds (60–86400, default MCPTOOLS_DIAGRAM_SHARE_SECONDS or 1800). Unknown plans fail. URL host and port use MCPTOOLS_DIAGRAM_HOST and MCPTOOLS_DIAGRAM_PORT, defaulting to 127.0.0.1:5199.".into(),
            summary: "Open a share window and get a stored plan URL",
            kind: ToolKind::Read,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::plan_store::ShareArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::plan_store::UrlOutput>(),
        },
        Tool {
            name: "http_request".into(),
            description: "Send an HTTP request to an exact host in config.toml [http].allowed_hosts, overridden by MCPTOOLS_HTTP_ALLOWED_HOSTS. Empty denies all; broken config refuses requests. Requires allowWrites even for GET. Redirects are not followed. bodyPath streams any readable regular file with its exact length; beware local file exfiltration. body and bodyPath are exclusive, capped at 32 MiB. Responses are UTF-8, capped at 1 MiB; requests time out after 10 seconds. Returns content-type, content-length, location, retry-after, etag and last-modified response headers only. No credentials are added.".into(),
            summary: "Send an allowlisted HTTP request",
            kind: ToolKind::Write,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::http_request::RequestArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::http_request::Response>(),
        },
        Tool {
            name: "file_stat".into(),
            description: "Get a path's byte size and isFile regular-file status. Follows symbolic links. Missing or unreadable paths fail.".into(),
            summary: "Get a file size in bytes",
            kind: ToolKind::Read,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::http_request::StatArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::http_request::StatOutput>(),
        },
        Tool {
            name: "gateway_status".into(),
            description: "Report the state of each configured gateway upstream: name, transport, auth, state, reason. Live check by default; offline true reads only configuration and credential files. States: ok, expired, refreshable, not_logged_in, unreachable, failed, pending (an OAuth login is in progress). Never returns tokens, codes, secrets or header values.".into(),
            summary: "List gateway upstream connection and login states",
            kind: ToolKind::Read,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::gateway_login::StatusArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::gateway_login::StatusOutput>(),
        },
        Tool {
            name: "gateway_login".into(),
            description: "Start the OAuth login for one configured OAuth gateway upstream and return at once with state pending and the authorization url; the browser is opened too. The callback listener keeps running in the background for 180 seconds. A repeat call while pending returns the same login. After the callback succeeds the upstream reconnects inside this server and its tools become available without a restart. Poll gateway_status for pending, ok or failed. Requires allowWrites. The url is untrusted-initiated: approve only logins you asked for.".into(),
            summary: "Start OAuth login for a gateway upstream",
            kind: ToolKind::Write,
            destructive: false,
            input_schema: schema::input_schema_for::<mcptools_core::gateway_login::LoginArgs>(),
            output_schema: schema::output_schema_for::<mcptools_core::gateway_login::LoginOutput>(),
        },
        Tool {
            output_schema: schema::projected_output_schema_for::<mcptools_core::atlassian::jira::SearchOutput>(),
            name: "jira_search".to_string(),
            description: "Search Jira issues using JQL (Jira Query Language) or a saved query. Returns a list of issues matching the query with details like key, summary, status, and assignee. Supports token-based pagination using nextPageToken. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback). Optional fields (array of dotted paths, e.g. [\"issues.key\",\"total\"]) returns only the named fields; omit it for the full output. Keep nextPageToken if you page further.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraSearchArgs>(),
            summary: "Search Jira issues with JQL or a saved query",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::confluence::SearchOutput>(),
            name: "confluence_search".to_string(),
            description: "Search Confluence pages using CQL (Confluence Query Language). Returns a list of pages matching the query with title, type, URL, and optionally the plain text content. Requires CONFLUENCE_BASE_URL, CONFLUENCE_EMAIL, and CONFLUENCE_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::ConfluenceSearchArgs>(),
            summary: "Search Confluence pages with CQL",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::confluence::GetPageOutput>(),
            name: "confluence_page_get".to_string(),
            description: "Read one Confluence page by numeric page ID or a URL containing its page ID. Returns its title, space ID, version, Markdown body, and web URL. Requires CONFLUENCE_BASE_URL, CONFLUENCE_EMAIL, and CONFLUENCE_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::ConfluencePageGetArgs>(),
            summary: "Read one Confluence page by ID or URL",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::confluence::WritePageOutput>(),
            name: "confluence_page_create".to_string(),
            description: "Create a published Confluence page in a space from storage-format XHTML, optionally below a parent page given by numeric ID or page URL. Returns the page ID, title, space ID, version, and web URL. Requires allowWrites plus CONFLUENCE_BASE_URL, CONFLUENCE_EMAIL, and CONFLUENCE_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::ConfluencePageCreateArgs>(),
            summary: "Publish Confluence storage XHTML in a space",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::confluence::WritePageOutput>(),
            name: "confluence_page_update".to_string(),
            description: "Update the title and/or storage-format XHTML body of a published Confluence page given by numeric ID or page URL. Reads the current page, preserves omitted content, and increments its version. Returns the page ID, title, space ID, version, and web URL. Requires allowWrites plus CONFLUENCE_BASE_URL, CONFLUENCE_EMAIL, and CONFLUENCE_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::ConfluencePageUpdateArgs>(),
            summary: "Edit Confluence storage XHTML and increment its version",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::hn::PostOutput>(),
            name: "hn_read_item".to_string(),
            description: "Read a HackerNews post and its comments. Accepts HackerNews item ID (e.g., '8863') or full URL (e.g., 'https://news.ycombinator.com/item?id=8863'). Returns post details with paginated comments.".to_string(),
            input_schema: schema::input_schema_for::<hn::HnReadItemArgs>(),
            summary: "Read a HackerNews post and its comments",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::hn::ListOutput>(),
            name: "hn_list_items".to_string(),
            description: "List HackerNews stories with pagination. Supports different story types: top, new, best, ask, show, job. Returns a paginated list of stories with their details.".to_string(),
            input_schema: schema::input_schema_for::<hn::HnListItemsArgs>(),
            summary: "List HackerNews stories: top, new, best, ask, show, job",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::hn_search::HnSearchOutput>(),
            name: "hn_search".to_string(),
            description: "Search Hacker News stories and comments by text, kind, points, date, site, author or thread, sorted by relevance or date. All filters are optional and combine. To follow up with hn_read_item, pass the id of a story, ask or show; for a comment, pass its story_id. Jobs, polls and poll options cannot be read, nor can comments on a poll. No matches returns an empty items list. Only the first 1000 results are reachable; truncated: true means more may exist, so narrow with since and until.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::hn_search::HnSearchArgs>(),
            summary: "Search Hacker News posts and discussions",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::trace::Trace>(),
            name: "trace_get".to_string(),
            description: "Read one stored execute or call_tool run trace by its 32 lowercase hex character traceId. Returns the run origin, grants, and one entry per nested tool attempt with tool, upstream, permission, decision, duration, byte sizes, and outcome. Arguments and error text appear only when trace payload capture is enabled (MCPTOOLS_TRACE_PAYLOADS or [mcp] trace_payloads); export_error is set when OTLP export failed.".to_string(),
            input_schema: schema::input_schema_for::<trace::TraceGetArgs>(),
            summary: "Read one stored execute run trace by traceId",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::trace::TraceListOutput>(),
            name: "trace_list".to_string(),
            description: "List stored execute and call_tool run traces, newest first, with trace ID, origin, start time, attempt count, and any export error. Use limit to cap the count (default 20); read one with trace_get.".to_string(),
            input_schema: schema::input_schema_for::<trace::TraceListArgs>(),
            summary: "List recent stored execute run traces, newest first",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::projected_output_schema_for::<mcptools_core::md::FetchOutput>(),
            name: "md_fetch".to_string(),
            description: "Fetch a web page using headless Chrome after navigation completes. Returns Markdown, or HTML with raw_html: true. Supports CSS selector filtering, first/last/all/n selection strategies (n requires index), and character-based pagination with offset, limit, and page. Returns the page title, content, selector metadata, pagination, and fetch statistics. Optional fields (array of dotted paths, e.g. [\"title\",\"content\"]) returns only the named fields; omit it for the full output. Keep the pagination fields if you page further.".to_string(),
            input_schema: schema::input_schema_for::<md::MdFetchArgs>(),
            summary: "Fetch web pages as Markdown or HTML with CSS selection and pagination",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::md::RenderOutput>(),
            name: "md_render".to_string(),
            description: "Render untrusted Markdown to a self-contained offline HTML file with Mermaid diagrams. Raw HTML is escaped; Mermaid uses strict security. Optional path selects the output file; otherwise saves under the mcptools data directory in renders/<slug>-<hash>.html. Returns an absolute path and file URL. Requires allowWrites; an existing output file is replaced atomically.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::md::RenderArgs>(),
            summary: "Render Markdown with Mermaid diagrams to an offline HTML file",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<crate::md::toc::TocOutput>(),
            name: "md_toc".to_string(),
            description: "Extract table of contents from a web page by parsing markdown headings (H1-H6). Fetches the page using headless Chrome with TLS certificate checks enabled, converts to markdown, and extracts all heading levels with their character offsets and limits. Each TOC entry includes char_offset and char_limit values that can be used with md_fetch to extract specific sections. Sections are defined as heading + content until the next same-or-higher-level heading. Supports CSS selector filtering. Structured content always contains TOC data. Text content is JSON by default; output: indented, markdown, or json selects its format.".to_string(),
            input_schema: schema::input_schema_for::<md::MdTocArgs>(),
            summary: "Show a web page URL's structure as headings and a table of contents",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::TicketOutput>(),
            name: "jira_create".to_string(),
            description: "Create a new Jira ticket with required summary. Supports description, issue type, priority, assignee, labels, component names, dueDate (YYYY-MM-DD), parent issue key, and sprint assignment. Returns full ticket details. Jira screen and project configuration can reject fields. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraCreateArgs>(),
            summary: "Create a Jira ticket",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::TicketOutput>(),
            name: "jira_get".to_string(),
            description: "Get detailed information about a Jira ticket. Returns comprehensive information about a specific issue using its issue key, including its sprint and every non-empty custom field as id, name, and value. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraGetArgs>(),
            summary: "Get one Jira ticket by key and who is assigned",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::UpdateOutput>(),
            name: "jira_update".to_string(),
            description: "Update Jira ticket fields: summary (title; must not be empty or whitespace-only), status, priority, issueType, assignee, description (Markdown: paragraphs, headings (# to ######), bold, italic, inline code, links, bullet lists (- or *), ordered lists (start number kept), fenced code blocks, and GFM tables (header row; column alignment markers accepted but alignment dropped). Not supported: nested lists, blockquotes, images, strikethrough), sprint, labels, component names, dueDate (YYYY-MM-DD), and parent issue key. Labels and components replace full sets; empty arrays clear them. clearLabels, clearComponents, clearDueDate, and clearParent remove values; setting and clearing the same field is rejected. Jira edit metadata and project configuration determine editable fields. Handles status transitions and assignee lookup. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraUpdateArgs>(),
            summary: "Change ticket status done; update/close/reopen/assignee/sprint/fields",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::TransitionListOutput>(),
            name: "jira_transition_list".to_string(),
            description: "List the transitions currently available for one Jira issue. Returns each transition ID, name, target status, availability, and whether it has a screen. Use this before jira_update status changes instead of guessing a status. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraTransitionListArgs>(),
            summary: "List available transitions for a Jira issue",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::IssueLinkListOutput>(),
            name: "jira_link_list".to_string(),
            description: "List issue links on one Jira issue. Returns link ID, type, inward or outward direction, relation text, other issue key, summary, and status. Use the link ID for jira_link_delete. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraLinkListArgs>(),
            summary: "List links on a Jira issue",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::IssueLinkTypeListOutput>(),
            name: "jira_link_type_list".to_string(),
            description: "List configured Jira issue link types with their names and inward and outward relation text. Use a returned type name with jira_link_create. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraLinkTypeListArgs>(),
            summary: "List Jira issue link types",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::IssueLinkCreateOutput>(),
            name: "jira_link_create".to_string(),
            description: "Create a Jira issue link using a configured link type name. The user-facing statement is fromIssue <outward relation> toIssue; for type Blocks, fromIssue blocks toIssue. Jira's endpoint naming is counterintuitive: the request maps fromIssue to inwardIssue and toIssue to outwardIssue. Requires allowWrites: true plus Jira credentials.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraLinkCreateArgs>(),
            summary: "Link two Jira issues with an explicit direction",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::IssueLinkDeleteOutput>(),
            name: "jira_link_delete".to_string(),
            description: "Delete a Jira issue link by its link ID. Use jira_link_list to obtain the ID. Requires allowWrites: true plus JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraLinkDeleteArgs>(),
            summary: "Delete a Jira issue link by ID",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::CommentOutput>(),
            name: "jira_comment_add".to_string(),
            description: "Post a comment on a Jira ticket. Supports Markdown in the comment body, converted to Atlassian Document Format: paragraphs, headings (# to ######), bold, italic, inline code, links, bullet lists (- or *), ordered lists (start number kept), fenced code blocks, and GFM tables (header row; column alignment markers accepted but alignment dropped). Not supported: nested lists, blockquotes, images, strikethrough. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraCommentAddArgs>(),
            summary: "Add a comment to a Jira ticket",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::CommentListOutput>(),
            name: "jira_comment_list".to_string(),
            description: "List all comments on a Jira ticket. Returns comment details including ID, author, body text, and creation date. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraCommentListArgs>(),
            summary: "List comments on a Jira ticket",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::CommentOutput>(),
            name: "jira_comment_update".to_string(),
            description: "Update an existing comment on a Jira ticket. Supports the same Markdown as jira_comment_add: paragraphs, headings (# to ######), bold, italic, inline code, links, bullet lists (- or *), ordered lists (start number kept), fenced code blocks, and GFM tables (header row; column alignment markers accepted but alignment dropped). Not supported: nested lists, blockquotes, images, strikethrough. Use jira_comment_list first to get comment IDs. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraCommentUpdateArgs>(),
            summary: "Edit a comment on a Jira ticket",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::CommentDeleteOutput>(),
            name: "jira_comment_delete".to_string(),
            description: "Delete a comment from a Jira ticket by comment ID. Use jira_comment_list first to get comment IDs. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraCommentDeleteArgs>(),
            summary: "Delete a comment from a Jira ticket",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::BoardListOutput>(),
            name: "jira_board_list".to_string(),
            description: "List all visible Jira Software boards, with optional project, partial name, and scrum or kanban type filters. Returns board IDs for jira_sprint_list. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraBoardListArgs>(),
            summary: "List visible Jira boards and their IDs",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::SprintListOutput>(),
            name: "jira_sprint_list".to_string(),
            description: "List sprints for a Jira board. Returns sprint metadata including ID, name, state, and dates. Use this to discover sprint IDs and names before assigning issues to sprints via jira_update or jira_create. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraSprintListArgs>(),
            summary: "List sprints of a Jira board",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::AttachmentListOutput>(),
            name: "jira_attachment_list".to_string(),
            description: "List all attachments on a Jira ticket. Returns attachment metadata including ID, filename, size, MIME type, and creation date. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraAttachmentListArgs>(),
            summary: "List attachments on a Jira ticket",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::AttachmentDownloadOutput>(),
            name: "jira_attachment_download".to_string(),
            description: "Download a specific attachment from a Jira ticket by attachment ID. Use jira_attachment_list first to get attachment IDs. Saves to a temp file by default, or to a specified output path. Returns the saved file path.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraAttachmentDownloadArgs>(),
            summary: "Download one attachment from a Jira ticket to a file",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::AttachmentListOutput>(),
            name: "jira_attachment_upload".to_string(),
            description: "Upload one or more files as attachments to a Jira ticket. Accepts an array of local file paths. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraAttachmentUploadArgs>(),
            summary: "Upload files as attachments to a Jira ticket",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::QueryListOutput>(),
            name: "jira_query_list".to_string(),
            description: "List all saved Jira queries. Returns a list of query names stored in ~/.config/mcptools/queries/".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraQueryListArgs>(),
            summary: "List saved Jira JQL queries",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::QueryStatusOutput>(),
            name: "jira_query_save".to_string(),
            description: "Save a Jira JQL query with a name for later reuse. Queries are stored in ~/.config/mcptools/queries/ as .jql files.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraQuerySaveArgs>(),
            summary: "Save a named Jira JQL query",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::QueryStatusOutput>(),
            name: "jira_query_delete".to_string(),
            description: "Delete a saved Jira query by name. Removes the query from ~/.config/mcptools/queries/".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraQueryDeleteArgs>(),
            summary: "Delete a saved Jira JQL query",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::QueryLoadOutput>(),
            name: "jira_query_load".to_string(),
            description: "Load and display the contents of a saved Jira query. Returns the query name and the JQL query text.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraQueryLoadArgs>(),
            summary: "Show the JQL text of a saved Jira query",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::work_status::Report>(),
            name: "work_status".to_string(),
            description: "Join Linear and Jira tickets to GitHub pull requests into one deterministic status report. Reuses linear_status_list, jira_status_list and github_pr_view. sources lists linear.teams, jira.projects and github.repos; github.author searches that author's open PRs across all of GitHub (repos not required; a failure adds a sourceErrors entry scoped author:<login>), while github.repos only scope PRs referenced by tickets (and their stack). Returns items (one per ticket with PRs and a stage), orphanPrs, flags, sourceErrors (failed sources, report still renders), markdown, and changes when snapshot names a saved snapshot. A PR is merged only with a mergedAt time. staleDays defaults to 7; asOf (YYYY-MM-DD) pins the clock; includeClosed also lists done tickets. format markdown puts the table in the text content. Requires the credentials of each queried source.".to_string(),
            input_schema: schema::input_schema_for::<work_status::Args>(),
            summary: "Report tickets joined to PRs with stage, flags and snapshot diff",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<work_status::SnapshotSaveOutput>(),
            name: "work_status_snapshot_save".to_string(),
            description: "Build the work_status report and save its item stages and flags as a named snapshot under the mcptools state directory (work-status/). name is 1-64 characters of A-Z, a-z, 0-9, _ or -; paths are rejected. Overwrites a snapshot of the same name. A degraded report (any sourceErrors, github status error, or an item with stage unknown) is refused with an error and the existing snapshot is kept; pass force: true to save it anyway (output degraded is then true, with degradedReasons). Pass the name as snapshot to work_status to see changes.".to_string(),
            input_schema: schema::input_schema_for::<work_status::SnapshotSaveArgs>(),
            summary: "Save a named work_status snapshot",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: github::output_schema(),
            name: "github_pr_view".to_string(),
            description: "Read deterministic GitHub pull request review, thread, CI and stack status. Requires a configured read-only GitHub gateway with bearer authorization.".to_string(),
            input_schema: schema::input_schema_for::<github::Args>(),
            summary: "Inspect GitHub PR reviews, CI checks and stack ancestry",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRListOutput>(),
            name: "bitbucket_pr_list".to_string(),
            description: "List pull requests for a Bitbucket repository. Returns PR details including ID, title, author, state, and branches. Supports filtering by state and pagination. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketPRListArgs>(),
            summary: "List pull requests of a Bitbucket repository",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::projected_output_schema_for::<
                mcptools_core::atlassian::bitbucket::PROutput,
            >(),
            name: "bitbucket_pr_read".to_string(),
            description: "Read details of a specific Bitbucket pull request including diff, diffstat, and comments. Use lineLimit to control diff output size (default: 500 lines, use -1 for unlimited). Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables. Optional fields (array of dotted paths, e.g. [\"id\",\"title\",\"diff_content\"]) returns only the named fields; omit it for the full output.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketPRReadArgs>(),
            summary: "Read one Bitbucket pull request with diff and comments",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCreateOutput>(),
            name: "bitbucket_pr_create".to_string(),
            description: "Create a new pull request in a Bitbucket repository. Requires repo, title, and source branch. Optionally specify destination branch (defaults to repo's main branch), description, and whether to close the source branch after merge. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketPRCreateArgs>(),
            summary: "Create a pull request in a Bitbucket repository",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentAddOutput>(),
            name: "bitbucket_pr_comment_add".to_string(),
            description: "Add a Markdown comment to a Bitbucket Cloud pull request. Requires repo (workspace/repo_slug), positive prNumber, and nonblank comment. Optional inline requires a nonblank file path and positive from (old version line) and/or to (new version line); omit inline for a general PR comment. Single-line anchors only, no ranges or replies. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentAddArgs>(),
            summary: "Add a general or inline Bitbucket pull request comment",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentListOutput>(),
            name: "bitbucket_pr_comment_list".to_string(),
            description: "List general, inline, and reply comments on a Bitbucket Cloud pull request, including resolution state and pagination.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentListArgs>(),
            summary: "List comments on a Bitbucket pull request",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentItem>(),
            name: "bitbucket_pr_comment_update".to_string(),
            description: "Replace the Markdown content of a Bitbucket Cloud pull request comment.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentUpdateArgs>(),
            summary: "Update a Bitbucket pull request comment",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentDeleteOutput>(),
            name: "bitbucket_pr_comment_delete".to_string(),
            description: "Delete a Bitbucket Cloud pull request comment.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentIdArgs>(),
            summary: "Delete a Bitbucket pull request comment",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentThreadOutput>(),
            name: "bitbucket_pr_comment_resolve".to_string(),
            description: "Resolve a Bitbucket Cloud pull request comment thread.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentIdArgs>(),
            summary: "Resolve a Bitbucket pull request comment thread",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentThreadOutput>(),
            name: "bitbucket_pr_comment_reopen".to_string(),
            description: "Reopen a resolved Bitbucket Cloud pull request comment thread.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::PRCommentIdArgs>(),
            summary: "Reopen a Bitbucket pull request comment thread",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::PRCreateOutput>(),
            name: "bitbucket_pr_update".to_string(),
            description: "Update a Bitbucket pull request: title, description, destination branch, reviewers, and state. Provide at least one metadata field or one state action (approve, unapprove, decline, merge); at most one state action per call. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketPRUpdateArgs>(),
            summary: "Update Bitbucket PR metadata/reviewers; approve, unapprove, decline, merge",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::WorkspaceListOutput>(),
            name: "bitbucket_workspace_list".to_string(),
            description: "List Bitbucket workspaces accessible to the authenticated user. Returns workspace slugs and names. Supports pagination. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketWorkspaceListArgs>(),
            summary: "List Bitbucket workspaces",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::RepoListOutput>(),
            name: "bitbucket_repo_list".to_string(),
            description: "List repositories in a Bitbucket workspace. Returns repository names, full names, and clone URLs (SSH and HTTPS). Supports pagination. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketRepoListArgs>(),
            summary: "List repositories in a Bitbucket workspace",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::BranchListOutput>(),
            name: "bitbucket_repo_branches".to_string(),
            description: "List branches in a Bitbucket repository. Returns branch names, latest commit hash, date, message, and author. Supports filtering and sorting. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketRepoBranchesArgs>(),
            summary: "List branches of a Bitbucket repository",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::BranchItem>(),
            name: "bitbucket_repo_branch_create".to_string(),
            description: "Create a Bitbucket Cloud repository branch from a commit hash or branch name.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::RepoBranchCreateArgs>(),
            summary: "Create a Bitbucket repository branch",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::RepoBranchDeleteOutput>(),
            name: "bitbucket_repo_branch_delete".to_string(),
            description: "Delete a Bitbucket Cloud repository branch. The main branch cannot be deleted.".to_string(),
            input_schema: schema::input_schema_for::<mcptools_core::atlassian::bitbucket::RepoBranchDeleteArgs>(),
            summary: "Delete a Bitbucket repository branch",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::DeployKeyListOutput>(),
            name: "bitbucket_deploy_key_list".to_string(),
            description: "List Bitbucket Cloud repository deploy keys. Supports pagination. Requires BITBUCKET_USERNAME and BITBUCKET_APP_PASSWORD environment variables.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketDeployKeyListArgs>(),
            summary: "List deploy keys on a Bitbucket repository",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::DeployKeyAddOutput>(),
            name: "bitbucket_deploy_key_add".to_string(),
            description: "Add an SSH public deploy key to a Bitbucket Cloud repository. Requires BITBUCKET_USERNAME, BITBUCKET_APP_PASSWORD, and allowWrites.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketDeployKeyAddArgs>(),
            summary: "Add a Bitbucket repository deploy key",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::bitbucket::DeployKeyRemoveOutput>(),
            name: "bitbucket_deploy_key_remove".to_string(),
            description: "Remove a deploy key from a Bitbucket Cloud repository by key ID. Requires BITBUCKET_USERNAME, BITBUCKET_APP_PASSWORD, and allowWrites.".to_string(),
            input_schema: schema::input_schema_for::<atlassian::BitbucketDeployKeyRemoveArgs>(),
            summary: "Remove a Bitbucket repository deploy key",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::annotations::ListAnnotationsResponse>(),
            name: "ui_annotations_list".to_string(),
            description: "List all UI annotations from the calendsync dev server. Returns annotations with element_path, component_name, comment, is_fixed, computed_styles, bounding_box, optional screenshot, and resolution_summary, plus aggregate status counts in summary.".to_string(),
            input_schema: schema::input_schema_for::<annotations::AnnotationsListArgs>(),
            summary: "List UI annotations from the calendsync dev overlay",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::annotations::DevAnnotation>(),
            name: "ui_annotations_get".to_string(),
            description: "Get a single UI annotation by ID with full details including computed styles, bounding box, and optional screenshot.".to_string(),
            input_schema: schema::input_schema_for::<annotations::AnnotationsGetArgs>(),
            summary: "Get one UI annotation with styles, bounding box, and screenshot",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<annotations::AnnotationResolveOutput>(),
            name: "ui_annotations_resolve".to_string(),
            description: "Mark a UI annotation as resolved with a summary of the changes made.".to_string(),
            input_schema: schema::input_schema_for::<annotations::AnnotationsResolveArgs>(),
            summary: "Mark a UI annotation as resolved with a change summary",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<annotations::AnnotationClearOutput>(),
            name: "ui_annotations_clear".to_string(),
            description: "Clear all UI annotations from the dev server.".to_string(),
            input_schema: schema::input_schema_for::<annotations::AnnotationsClearArgs>(),
            summary: "Delete all UI annotations",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<::pdf::DocumentTree>(),
            name: "pdf_toc".to_string(),
            description: "Parse a PDF file and return its document tree (table of contents) with section IDs, headings, content previews, and image counts. Use the section IDs with pdf_read to read specific sections.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfTocArgs>(),
            summary: "List the sections of a PDF as a table of contents",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::projected_output_schema_for::<::pdf::SectionContent>(),
            name: "pdf_read".to_string(),
            description: "Read a section of a PDF document as Markdown, or the entire document if no section specified. Returns the section title, rendered Markdown text, and image references. Optional fields (array of dotted paths, e.g. [\"title\",\"text\"]) returns only the named fields; omit it for the full output.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfReadArgs>(),
            summary: "Read a PDF section, or the whole PDF, as Markdown",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<::pdf::PeekContent>(),
            name: "pdf_peek".to_string(),
            description: "Sample a text snippet from a PDF section at a given position (beginning, middle, ending, random) without reading the full content. Returns the snippet with total character count so you know how much content remains. Defaults to the whole document if no section specified.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfPeekArgs>(),
            summary: "Sample text from a PDF section or whole document at a chosen or random position",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<pdf::PdfImagesOutput>(),
            name: "pdf_images".to_string(),
            description: "List all images in a PDF section or the whole document. Returns image IDs, formats, section IDs, section titles, and page numbers. Use with pdf_image to extract specific images. NOTE: PDFs often reuse decorative images (logos, backgrounds, headers) across many pages — the same image ID will appear on multiple pages. To find meaningful content images (screenshots, diagrams, photos), filter out IDs that repeat across many pages and focus on IDs that appear only within the target section.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfImagesArgs>(),
            summary: "List the images in a PDF or in one section",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<pdf::PdfImageOutput>(),
            name: "pdf_image".to_string(),
            description: "Extract a specific image from a PDF document by imageId, or pick a random image with random: true. Supply exactly one of imageId or random: true. sectionId scopes random selection only, not extraction by imageId. Returns base64-encoded data, format, image ID, and byte size.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfImageArgs>(),
            summary: "Extract one image from a PDF by id or at random",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<::pdf::DocumentMetadata>(),
            name: "pdf_info".to_string(),
            description: "Get metadata about a PDF document including title, author, page count, and creator.".to_string(),
            input_schema: schema::input_schema_for::<pdf::PdfInfoArgs>(),
            summary: "Get PDF metadata: title, author, page count",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<crate::images::SavedOutput>(),
            name: "images_generate".to_string(),
            description: "Generate images with GPT Image 2.6 (gpt-image-2.6-flare default). Saves PNG/JPEG/WebP files; GIF and SVG generation require api=openai. Defaults to the ChatGPT subscription (llm-stream auth.json); pass api=openai with OPENAI_API_KEY for the metered API.".to_string(),
            input_schema: schema::input_schema_for::<images::ImagesGenerateArgs>(),
            summary: "Generate images from a text prompt and save them to files",
            kind: ToolKind::Spend,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<crate::images::SavedOutput>(),
            name: "images_edit".to_string(),
            description: "Edit GPT images with a prompt plus 1-16 reference image file paths and optional mask or PNG markup. Markup requires api=openai and cannot be combined with a mask. GIF and SVG output and SVG input are not supported. Defaults to the ChatGPT subscription; pass api=openai for the metered API.".to_string(),
            input_schema: schema::input_schema_for::<images::ImagesEditArgs>(),
            summary: "Edit images with a prompt, reference image files, and an optional mask",
            kind: ToolKind::Spend,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<crate::images::SavedOutput>(),
            name: "images_vary".to_string(),
            description: "Create variations anchored to 1-16 reference images. Same as images_edit with a default prompt; GIF and SVG output and SVG input are not supported. Defaults to the ChatGPT subscription; pass api=openai for the metered API.".to_string(),
            input_schema: schema::input_schema_for::<images::ImagesVaryArgs>(),
            summary: "Create variations of reference images",
            kind: ToolKind::Spend,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Viewer>(),
            name: "linear_auth_status".to_string(),
            description: "Show the Linear viewer identity for LINEAR_API_KEY. Returns id, name, and email. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::AuthStatusArgs>(),
            summary: "Show the authenticated Linear user",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<
                mcptools_core::linear::IssueGetOutput,
            >(),
            name: "linear_issue_get".to_string(),
            description: "Get one Linear issue by id or identifier (e.g. GUZ-85), with comments and activity. historyLimit defaults to 5 entries (0 skips history, 50 restores the previous count; range 0–250). Activity includes the created row and can have multiple rows per history entry; it is not a complete audit log. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueGetArgs>(),
            summary: "Get one Linear issue with its comments and activity",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::projected_output_schema_for::<
                mcptools_core::linear::IssueListOutput,
            >(),
            name: "linear_issue_list".to_string(),
            description: "List Linear issues with filters; query matches a case-sensitive substring in title or description, not comments. Returns nodes plus pageInfo. limit defaults to 25 (1–250); when pageInfo.hasNextPage is true, pass pageInfo.endCursor as cursor with the same filters and sort. all fetches all remaining pages, without a 50-result cap. sort picks priority or updatedAt (default newest first). Requires LINEAR_API_KEY environment variable. Optional fields (array of dotted paths, e.g. [\"nodes.identifier\",\"nodes.title\",\"pageInfo\"]) returns only the named fields; omit it for full output. Keep pageInfo for continuation.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueListArgs>(),
            summary: "List Linear issues by team, state, assignee, project, label, or cycle",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::StatusListOutput>(),
            name: "linear_status_list".to_string(),
            description: "List all matching Linear issue status records, sorted by identifier. Assignee is me or a user UUID and defaults to me; open defaults to true. Team is a key or UUID; project is a name or UUID. Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::StatusListArgs>(),
            summary: "List Linear issue status records",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::IssueGraphOutput>(),
            name: "linear_issue_graph".to_string(),
            description: "Get a bounded structured Linear issue dependency closure from ids. Traverses children, parents, incoming blockers and outgoing blocks targets using the CLI chart traversal; no browser, HTML or local chart server. Returns canonical roots, nodes and relations, existing chart classes, frontier/inprogress lists, missing and unresolved blockers, and explicit issue/page limits, pending selectors and incomplete connections. Canceled nodes are retained with class null; stats exclude them. Frontier excludes nodes with incomplete blocked_by paging; their class/stats remain provisional chart classifications. Missing issues are reported; API failures remain errors. Default limit 100 (max 300), maxPages 2 (max 10). Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueGraphArgs>(),
            summary: "List a Linear issue's child issues, parents and blocking relations as a graph",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::CommentListOutput>(),
            name: "linear_comment_list".to_string(),
            description: "List comments on one Linear issue. Returns nodes with id, author, body, url, created_at plus pageInfo. Supports limit, cursor, and all-page retrieval. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::CommentListArgs>(),
            summary: "List comments on a Linear issue",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::RelationListOutput>(),
            name: "linear_relation_list".to_string(),
            description: "List relations on one Linear issue. Returns nodes with id, rel_type, issue, related_issue, direction plus pageInfo. Supports limit, cursor, and all-page retrieval. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::RelationListArgs>(),
            summary: "List relations of a Linear issue",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::TeamListOutput>(),
            name: "linear_team_list".to_string(),
            description: "List Linear teams. Returns nodes with id, key, name plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::TeamListArgs>(),
            summary: "List Linear teams",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Team>(),
            name: "linear_team_get".to_string(),
            description: "Get one Linear team by id, key, or name. Returns id, key, name. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::TeamGetArgs>(),
            summary: "Get one Linear team by id, key, or name",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectListOutput>(),
            name: "linear_project_list".to_string(),
            description: "List Linear projects in a team. Returns nodes with id, name plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectListArgs>(),
            summary: "List projects in a Linear team",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Project>(),
            name: "linear_project_get".to_string(),
            description: "Get one Linear project by id or name within a team. Returns id, name. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectGetArgs>(),
            summary: "Get one Linear project by id or name",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectStatusListOutput>(),
            name: "linear_project_status_list".to_string(),
            description: "List workspace Linear project statuses in API createdAt order. Project statuses, not issue workflow states; use linear_state_list for issue states. Returns id, name, type, color, position, optional description and pageInfo. Limit defaults to 25 (1–250); cursor must not be blank; all fetches every page with cursor progress checks. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectStatusListArgs>(),
            summary: "List workspace Linear project statuses",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            kind: ToolKind::Read,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::InitiativeListOutput>(),
            name: "linear_initiative_list".to_string(),
            summary: "List workspace Linear initiatives by name",
            description: "List workspace Linear initiatives, without team scoping. Optional query is a case-sensitive name substring (InitiativeFilter.name.contains). Returns id, name, nullable description, status, nullable targetDate and owner {id, name, email}, url, and pageInfo; excludes content and nested projects. IDs are initiative UUIDs. Limit defaults to 25 (1–250); cursor must not be blank; all traverses remaining pages with progress checks and a 1000-page cap. Preserves API createdAt order. Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::InitiativeListArgs>(),
        },
        Tool {
            kind: ToolKind::Read,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::InitiativeGetOutput>(),
            name: "linear_initiative_get".to_string(),
            summary: "Get a Linear initiative with Markdown and linked projects",
            description: "Get one workspace Linear initiative by required UUID, not name or identifier. Returns id, name, nullable description and Markdown content, status, nullable targetDate and owner {id, name, email}, url, and every directly linked project {id, name}, including archived projects but excluding sub-initiative projects. Projects preserve API createdAt order, fetched in pages of 250 with cursor progress checks and a 1000-page cap; overflow fails without partial output. Missing initiatives and malformed output fail; existing initiatives without projects return projects: []. MCP-only Read; requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::InitiativeGetArgs>(),
        },
        Tool {
            kind: ToolKind::Read,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::DocumentListOutput>(),
            name: "linear_document_list".to_string(),
            summary: "List Linear documents by project, issue, or title",
            description: "List Linear documents with optional project, issue, and case-insensitive title substring filters. Project names require team; project UUIDs do not. Issue accepts a UUID or identifier. Returns document metadata with nullable project and issue plus pageInfo; excludes document content. limit defaults to 25 (1–250); cursor continues a page and all fetches all remaining pages with cursor progress checks. Read-only; requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::DocumentListArgs>(),
        },
        Tool {
            kind: ToolKind::Read,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::DocumentGetOutput>(),
            name: "linear_document_get".to_string(),
            summary: "Get a Linear document with Markdown and parent project or issue",
            description: "Get one Linear document by UUID or Linear document URL. Returns id, title, nullable verbatim Markdown content, url, createdAt, updatedAt, nullable owner {id, name, email}, nullable project {id, name}, and nullable issue {id, identifier, title, url}. Missing documents, malformed output, and mismatched identities fail. Read-only; requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::DocumentGetArgs>(),
        },
        Tool {
            kind: ToolKind::Write,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::DocumentCreateOutput>(),
            name: "linear_document_create".to_string(),
            summary: "Create a Markdown document attached to a Linear project or issue",
            description: "Create a document attached to exactly one parent: an existing project (UUID, or name with team context) or an issue (UUID or identifier). Linear rejects project and issue together. Requires a nonblank title; optional Markdown content is sent verbatim and omitted when absent or null (Linear may normalize it server-side). Returns id, title, nullable content, url, createdAt, updatedAt, nullable project {id, name} and nullable issue {id, identifier}; the requested parent must match. Missing or ambiguous projects and missing issues fail before mutation; mutation success and complete output are checked. Write; requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::DocumentCreateArgs>(),
        },
        Tool {
            kind: ToolKind::Write,
            destructive: true,
            output_schema: schema::output_schema_for::<mcptools_core::linear::DocumentUpdateOutput>(),
            name: "linear_document_update".to_string(),
            summary: "Update a Linear document title or Markdown content",
            description: "Update an existing document by required UUID. Supply at least one nonblank title or Markdown content; omitted or null fields remain unchanged and are never sent as null. Title is trimmed; content preserves exact indentation and line breaks, and an empty string clears the body. Returns id, title, nullable content, url, createdAt, updatedAt and nullable project {id, name}. Does not change ownership, associations, or archive/delete state. Checks mutation success and complete output; missing documents and HTTP/GraphQL errors fail without partial success or automatic mutation retry. MCP-only Write; requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::DocumentUpdateArgs>(),
        },
        Tool {
            kind: ToolKind::Write,
            destructive: false,
            output_schema: schema::output_schema_for::<mcptools_core::linear::InitiativeProjectAddOutput>(),
            name: "linear_initiative_project_add".to_string(),
            summary: "Link an existing Linear project to an existing initiative",
            description: "Associate an existing initiative UUID with an existing project UUID, or project name with team context. Resolves both entities before initiativeToProjectCreate; creates neither entity. Returns association id and initiative/project identities {id, name}. Checks mutation success and complete output. Duplicate links and hierarchy conflicts surface Linear API errors without retry or claimed success. MCP-only Write; requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::InitiativeProjectAddArgs>(),
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectMilestoneListOutput>(),
            name: "linear_project_milestone_list".to_string(),
            description: "List milestones for exactly one Linear project UUID, or project name with team context. Returns project identity, nodes with id, name, nullable description and targetDate, status, sortOrder and project, plus pageInfo. Limit defaults to 25 (1–250); cursor must not be blank; all traverses every page. Missing or ambiguous projects and malformed responses fail. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectMilestoneListArgs>(),
            summary: "List milestones in one Linear project",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectMilestone>(),
            name: "linear_project_milestone_update".to_string(),
            description: "Partially update a Linear milestone by UUID. Supply at least one name, description, targetDate or sortOrder, or clearDescription/clearTargetDate. Omitted fields remain unchanged; clear flags set null and conflict with supplied values. Description whitespace is preserved, including empty strings. Name must not be blank; targetDate must be a valid YYYY-MM-DD date; sortOrder must be finite. No project reassignment. Returns complete milestone and project identity. MCP only; requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectMilestoneUpdateArgs>(),
            summary: "Partially update a Linear project milestone",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectMilestone>(),
            name: "linear_project_milestone_create".to_string(),
            description: "Create a milestone in one Linear project UUID, or project name with team context. Requires name; accepts verbatim Markdown description, targetDate YYYY-MM-DD, finite sortOrder. Omitted or null optional inputs are omitted from the mutation; no defaults. Returns id, name, nullable description and targetDate, status, sortOrder and project identity. Missing or ambiguous selectors and malformed responses fail. Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::output_schema_for::<crate::linear::args::ProjectMilestoneCreateArgs>(),
            summary: "Create a milestone in one Linear project",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::UserListOutput>(),
            name: "linear_user_list".to_string(),
            description: "List Linear users matching a name query. Returns nodes with id, name, email plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::UserListArgs>(),
            summary: "Find Linear users by name",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::StateListOutput>(),
            name: "linear_state_list".to_string(),
            description: "List Linear issue workflow states and categories in a team. Returns nodes with id, name, type plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::StateListArgs>(),
            summary: "List Linear issue workflow states and categories",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::LabelListOutput>(),
            name: "linear_label_list".to_string(),
            description: "List labels in a Linear team. Returns nodes with id, name plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::LabelListArgs>(),
            summary: "List labels of a Linear team",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::CycleListOutput>(),
            name: "linear_cycle_list".to_string(),
            description: "List cycles in a Linear team. Returns nodes with id, number, name plus pageInfo. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::CycleListArgs>(),
            summary: "List cycles of a Linear team",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Project>(),
            name: "linear_project_create".to_string(),
            description: "Create a Linear project in one team (id, key, or name). Requires a name; accepts a short description and Markdown content. Returns id, name. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectCreateArgs>(),
            summary: "Create a Linear project in a team",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectUpdateOutput>(),
            name: "linear_project_update".to_string(),
            description: "Partially update a Linear project by UUID or name with team. Omitted properties stay unchanged. Supports name, description, Markdown content, workspace project status, lead UUID or me, startDate, targetDate, priority 0–4. Explicit clear flags empty description/content or null lead/dates; set+clear conflicts reject. Returns full project identity and updated properties. Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectUpdateArgs>(),
            summary: "Update a Linear project: properties, project status, lead, dates, priority",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectUpdateCreateOutput>(),
            name: "linear_project_update_create".to_string(),
            description: "Create a Linear project progress report, distinct from linear_project_update property editing. MCP only. Requires project UUID or project name with team, and nonblank Markdown body (whitespace preserved). Optional health: onTrack, atRisk, offTrack; omitted health is not sent. Returns report id, body, API health, createdAt, url and project id/name. Requires LINEAR_API_KEY; allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectUpdateCreateArgs>(),
            summary: "Publish a Linear project progress update",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::ProjectUpdateListOutput>(),
            name: "linear_project_update_list".to_string(),
            description: "List published progress reports for one Linear project UUID, or project name with team context; not project property changes. Returns project identity, nodes with id, verbatim Markdown body, health (onTrack/atRisk/offTrack), createdAt, updatedAt, url and project, plus pageInfo. Requests orderBy: createdAt and preserves API order. Limit defaults to 25 (1–250); cursor must not be blank; all traverses remaining pages (maximum 1000 report pages) with cursor progress checks. Missing or ambiguous projects and malformed responses fail. Requires LINEAR_API_KEY.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::ProjectUpdateListArgs>(),
            summary: "List published Linear project progress updates",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::IssueMini>(),
            name: "linear_issue_create".to_string(),
            description: "Create a Linear issue in a team with a required title. Accepts description, workflow state, assignee UUID or me, priority 0-4, estimate, dueDate (YYYY-MM-DD), cycle and project UUIDs or names, parent, and labels. Cycle and project names resolve against team. Returns id, identifier, title, URL, state, priority, project, parent, labels. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueCreateArgs>(),
            summary: "Create a Linear issue in a team",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::IssueMini>(),
            name: "linear_issue_update".to_string(),
            description: "Update a Linear issue by id or identifier. Supports title, description, workflow state (close or reopen), assignee UUID or me, parent, priority 0-4, estimate, dueDate (YYYY-MM-DD), cycle and project UUIDs or names, and labels. clearParent, clearEstimate, clearDueDate, clearCycle, and clearProject remove values and conflict with setting the same field. Names resolve from the issue identifier team or team. Labels replace the full set; clearLabels empties it and conflicts with labels. Returns the updated issue with its priority label, project, and labels. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueUpdateArgs>(),
            summary: "Update/close/reopen: assignee/parent/labels/priority/estimate/date/cycle/project",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<linear::IssueDeleteOutput>(),
            name: "linear_issue_delete".to_string(),
            description: "Move one Linear issue by id or identifier to Linear trash. This never permanently deletes the issue. Returns the deleted issue id and identifier. Requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueDeleteArgs>(),
            summary: "Move a Linear issue to trash",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::RestoredIssue>(),
            name: "linear_issue_restore".to_string(),
            description: "Restore one Linear issue from trash by id or identifier. Uses the schema-documented IssueUpdateInput trashed null restore operation. Returns the restored issue id and identifier. Requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::IssueRestoreArgs>(),
            summary: "Restore a Linear issue from trash",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Comment>(),
            name: "linear_comment_create".to_string(),
            description: "Create a comment on a Linear issue. Body is trimmed and must not be empty. Returns id, body, url, author, created_at. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::CommentCreateArgs>(),
            summary: "Add a comment to a Linear issue",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::Comment>(),
            name: "linear_comment_update".to_string(),
            description: "Replace a Linear comment body by comment id, not issue id. Body is trimmed and must not be empty. Returns id, body, URL, author, created_at. Requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::CommentUpdateArgs>(),
            summary: "Replace a Linear comment body",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::CommentDeleteOutput>(),
            name: "linear_comment_delete".to_string(),
            description: "Delete a Linear comment by comment id, not issue id. The API does not specify trash versus permanent deletion and documents no restore operation; do not assume issue trash behavior applies. Returns the deleted comment id. Requires LINEAR_API_KEY and allowWrites in direct tools/call, call_tool, and execute.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::CommentDeleteArgs>(),
            summary: "Delete a Linear comment",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::RelationAddOutput>(),
            name: "linear_relation_add".to_string(),
            description: "Add a relation between two Linear issues. Type is 'blocks' or 'related'. Returns status created or already_exists plus the relation. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::RelationAddArgs>(),
            summary: "Add a blocks or related relation between two Linear issues",
            kind: ToolKind::Write,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::linear::RelationRemoveOutput>(),
            name: "linear_relation_remove".to_string(),
            description: "Remove a relation between two Linear issues matched by source, related, type triple. Returns the deleted relation id. Requires LINEAR_API_KEY environment variable.".to_string(),
            input_schema: schema::input_schema_for::<crate::linear::args::RelationRemoveArgs>(),
            summary: "Remove a relation between two Linear issues",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: {
                let mut s = schema::output_schema_for::<find_tools::FindToolsOutput>();
                if let Some(o) = s.as_object_mut() {
                    o.insert("type".to_string(), serde_json::json!("object"));
                }
                s
            },
            name: "find_tools".to_string(),
            description: "Returns TypeScript declarations: tools ranked against `task` (3 by default) or all in a `domain` prefix; add `namesOnly: true` for just names and summaries. Call a returned tool with call_tool({ name, input }).".to_string(),
            input_schema: schema::input_schema_for::<find_tools::FindToolsArgs>(),
            summary: "Rank for task, listDomains, or domain",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::fields::FieldListOutput>(),
            name: "jira_field_list".to_string(),
            description: "List the fields Jira accepts when creating an issue of one type in one project, from create metadata. Returns each field's id, name, schema type, whether it is required, and its allowed values. Use it to learn custom field ids and options before jira_create, or to match the customFields that jira_get returns. Requires JIRA_BASE_URL, JIRA_EMAIL, and JIRA_API_TOKEN environment variables (or ATLASSIAN_* as fallback).".to_string(),
            input_schema: schema::input_schema_for::<atlassian::JiraFieldListArgs>(),
            summary: "List fields accepted when creating a Jira issue type",
            kind: ToolKind::Read,
            destructive: false,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::sandbox::ExecuteOutput>(),
            name: "execute".to_string(),
            description: execute::DESCRIPTION.to_string(),
            input_schema: schema::input_schema_for::<execute::ExecuteArgs>(),
            summary: "Run JavaScript that calls the tools find_tools returns",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<serde_json::Map<String, serde_json::Value>>(),
            name: "call_tool".to_string(),
            description: call_tool::DESCRIPTION.to_string(),
            input_schema: schema::input_schema_for::<call_tool::CallToolArgs>(),
            summary: "Call one catalog tool by name",
            kind: ToolKind::Write,
            destructive: true,
        },
        Tool {
            output_schema: schema::output_schema_for::<mcptools_core::atlassian::jira::status::StatusListOutput>(),
            name: "jira_status_list".into(),
            description: "List assigned Jira issues with normalized status, transitions, links and latest comment. PR references are not fetched. Filters: assignee defaults to me and open defaults to true (statusCategory != Done) when omitted, so a lookup by key or jql for another person's or a done issue needs assignee and open: false. The output echoes the effective filters and, when the result is empty and a default was applied, a hint on how to widen.".into(),
            input_schema: schema::input_schema_for::<crate::atlassian::jira::status::StatusArgs>(),
            summary: "Summarize assigned work with workflow transitions",
            kind: ToolKind::Read,
            destructive: false,
        },
    ]
}

const META_TOOLS: [&str; 3] = ["find_tools", "execute", "call_tool"];

pub fn is_meta_tool(name: &str) -> bool {
    META_TOOLS.contains(&name)
}

pub fn listed_tools(tools: Vec<Tool>, flags: ServeFlags) -> Vec<Tool> {
    if flags.code_mode {
        tools
            .into_iter()
            .filter(|tool| is_meta_tool(&tool.name))
            .collect()
    } else if flags.discovery {
        tools
            .into_iter()
            .filter(|tool| matches!(tool.name.as_str(), "find_tools" | "call_tool"))
            .collect()
    } else {
        tools
    }
}

pub fn handle_tools_list(flags: ServeFlags) -> Result<serde_json::Value, JsonRpcError> {
    let mut tools = listed_tools(builtin_tools(), flags);
    if !flags.discovery && !flags.code_mode {
        for tool in &mut tools {
            if !is_meta_tool(&tool.name) {
                add_direct_permission_schema(&mut tool.input_schema, tool.kind);
            }
        }
    }
    let annotations: Vec<ToolAnnotations> = tools.iter().map(annotations_for).collect();
    let mut list = serde_json::to_value(ToolsList { tools }).map_err(|e| JsonRpcError {
        code: -32603,
        message: format!("Internal error: {e}"),
        data: None,
    })?;
    if let Some(entries) = list.get_mut("tools").and_then(|tools| tools.as_array_mut()) {
        for (entry, annotations) in entries.iter_mut().zip(annotations) {
            entry["annotations"] = serde_json::to_value(annotations).map_err(|e| JsonRpcError {
                code: -32603,
                message: format!("Internal error: {e}"),
                data: None,
            })?;
        }
    }
    Ok(list)
}

fn add_direct_permission_schema(schema: &mut serde_json::Value, kind: ToolKind) {
    let (name, description) = match kind {
        ToolKind::Write => (
            "allowWrites",
            "Permits this direct write tool call. @default false",
        ),
        ToolKind::Spend => (
            "allowSpend",
            "Permits this direct spend tool call. @default false",
        ),
        ToolKind::Read => return,
    };
    if let Some(properties) = schema
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut)
    {
        properties.insert(
            name.to_string(),
            serde_json::json!({"type": "boolean", "description": description, "default": false}),
        );
    }
}

pub fn tool_catalog() -> Vec<mcptools_core::catalog::CatalogEntry> {
    mcptools_core::gateway::merge_catalog(
        mcptools_core::catalog::build_catalog(
            builtin_tools()
                .iter()
                .filter(|tool| !is_meta_tool(&tool.name))
                .map(|tool| (tool.name.as_str(), tool.summary)),
        ),
        &crate::gateway::tools(),
    )
}

pub fn declaration(tool: &Tool) -> String {
    mcptools_core::ts_decl::tool_declaration(
        &tool.name,
        &tool.description,
        &tool.input_schema,
        &tool.output_schema,
    )
}

pub fn declarations(names: &[String]) -> crate::prelude::Result<String> {
    let tools = registered_tools();
    if names.is_empty() {
        return Ok(tools.iter().map(declaration).collect::<Vec<_>>().join("\n"));
    }
    let mut blocks = Vec::with_capacity(names.len());
    for name in names {
        match tools.iter().find(|tool| &tool.name == name) {
            Some(tool) => blocks.push(declaration(tool)),
            None => return Err(crate::prelude::eyre!("unknown tool: {name}")),
        }
    }
    Ok(blocks.join("\n"))
}

pub async fn handle_tools_call(
    params: Option<serde_json::Value>,
    global: &crate::Global,
    flags: ServeFlags,
) -> Result<serde_json::Value, JsonRpcError> {
    match operator_policy() {
        Some(policy) => call_with_policy(params, global, flags, &policy).await,
        None => Ok(direct_refusal(POLICY_UNAVAILABLE_MESSAGE.to_string())),
    }
}

async fn call_with_policy(
    params: Option<serde_json::Value>,
    global: &crate::Global,
    flags: ServeFlags,
    policy: &mcptools_core::config::Mcp,
) -> Result<serde_json::Value, JsonRpcError> {
    let mut params = parse_call_tool_params(params)?;
    let tools = registered_tools();
    let name = aliases::resolve_name(&params.name, &tools)?;
    params.name = name.clone();
    let name = name.as_str();
    let meta = is_meta_tool(name);
    let grants = if meta {
        Grants::default()
    } else {
        extract_direct_permissions(&mut params.arguments)
    };
    let kind = tools
        .iter()
        .find(|tool| tool.name == name)
        .map(|tool| tool.kind)
        .ok_or_else(|| invalid_tool_name(&params.name))?;
    match authorize(name, permission(kind), grants, policy) {
        Access::DeniedByOperator => Ok(direct_refusal(operator_denial_message(name, "tools/call"))),
        Access::NeedsGrant { required } if !meta => Ok(direct_permission_denied(name, required)),
        Access::NeedsGrant { .. } | Access::Allowed { .. } => {
            dispatch_tool_call(params, global, flags).await
        }
    }
}

fn parse_call_tool_params(
    params: Option<serde_json::Value>,
) -> Result<CallToolParams, JsonRpcError> {
    serde_json::from_value(params.unwrap_or(serde_json::Value::Null)).map_err(|e| JsonRpcError {
        code: -32602,
        message: format!("Invalid params: {e}"),
        data: None,
    })
}

fn extract_direct_permissions(arguments: &mut Option<serde_json::Value>) -> Grants {
    let Some(values) = arguments
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Grants::default();
    };
    Grants {
        writes: values.remove("allowWrites") == Some(serde_json::Value::Bool(true)),
        spend: values.remove("allowSpend") == Some(serde_json::Value::Bool(true)),
    }
}

fn direct_permission_denied(name: &str, required: PermissionKind) -> serde_json::Value {
    let (kind, flag) = match required {
        PermissionKind::Spend => ("spend", "allowSpend"),
        PermissionKind::Read | PermissionKind::Write => ("write", "allowWrites"),
    };
    direct_refusal(format!(
        "{name} is a {kind} tool; pass {flag}: true in tools/call arguments"
    ))
}

fn direct_refusal(message: String) -> serde_json::Value {
    serde_json::json!({
        "content": [{"type": "text", "text": message}],
        "isError": true
    })
}

fn invalid_tool_name(name: &str) -> JsonRpcError {
    JsonRpcError {
        code: -32602,
        message: format!("Unknown tool: {name}"),
        data: None,
    }
}

pub fn dispatch_tool_call(
    params: CallToolParams,
    global: &crate::Global,
    flags: ServeFlags,
) -> futures::future::BoxFuture<'_, Result<serde_json::Value, JsonRpcError>> {
    dispatch_in_run(params, global, flags, None)
}

pub fn dispatch_in_run<'a>(
    params: CallToolParams,
    global: &'a crate::Global,
    flags: ServeFlags,
    run: Option<&'a crate::gateway::CliRunContext>,
) -> futures::future::BoxFuture<'a, Result<serde_json::Value, JsonRpcError>> {
    Box::pin(async move {
        let requested = params.name.clone();
        let input = params.arguments.clone();
        dispatch_named_call(params, global, flags, run)
            .await
            .map_err(|error| hint_missing_field(error, &requested, input.as_ref()))
    })
}

fn hint_missing_field(
    mut error: JsonRpcError,
    name: &str,
    input: Option<&serde_json::Value>,
) -> JsonRpcError {
    if error.code != -32602 {
        return error;
    }
    let tools = registered_tools();
    let Ok(name) = aliases::resolve(name, &tools) else {
        return error;
    };
    let Some(tool) = tools.iter().find(|tool| tool.name == name) else {
        return error;
    };
    let properties: Vec<&str> = tool.input_schema["properties"]
        .as_object()
        .map_or_else(Vec::new, |map| map.keys().map(String::as_str).collect());
    let hint = input.and_then(|input| {
        mcptools_core::tool_names::missing_field_hint(&error.message, input, &properties)
    });
    if let Some(hint) = hint {
        error.message = format!("{}; {hint}", error.message);
    }
    error
}

fn dispatch_named_call<'a>(
    params: CallToolParams,
    global: &'a crate::Global,
    flags: ServeFlags,
    run: Option<&'a crate::gateway::CliRunContext>,
) -> futures::future::BoxFuture<'a, Result<serde_json::Value, JsonRpcError>> {
    Box::pin(async move {
        let tools = registered_tools();
        let name = aliases::resolve(&params.name, &tools)?;
        let tools = crate::gateway::tools();
        if let Some(tool) = tools.iter().find(|tool| tool.name == name) {
            if matches!(tool.source, ToolSource::Cli(_)) {
                return crate::gateway::call_cli(tool, params.arguments, run).await;
            }
            return crate::gateway::call(name, params.arguments)
                .await
                .map_err(|error| JsonRpcError {
                    code: -32603,
                    message: error.to_string(),
                    data: None,
                });
        }
        match name {
            "plan_write" => plan::handle_plan_write(params.arguments).await,
            "plan_url" => plan::handle_plan_url(params.arguments).await,
            "plan_close" => plan::handle_plan_close(params.arguments).await,
            "plan_diff" => plan::handle_plan_diff(params.arguments).await,
            "plan_png" => plan::handle_plan_png(params.arguments).await,
            "mermaid_to_tldraw" => mermaid::handle_mermaid_to_tldraw(params.arguments).await,
            "github_pr_view" => github::view(params.arguments).await,
            "work_status" => work_status::handle_work_status(params.arguments, global).await,
            "work_status_snapshot_save" => {
                work_status::handle_work_status_snapshot_save(params.arguments, global).await
            }
            "http_request" => http_request::request(params.arguments).await,
            "file_stat" => http_request::stat(params.arguments).await,
            "gateway_status" => gateway::status(params.arguments).await,
            "gateway_login" => gateway::login(params.arguments).await,
            "jira_status_list" => {
                atlassian::handle_jira_status_list(params.arguments, global).await
            }
            "jira_search" => atlassian::handle_jira_search(params.arguments, global).await,
            "jira_create" => atlassian::handle_jira_create(params.arguments, global).await,
            "jira_get" => atlassian::handle_jira_get(params.arguments, global).await,
            "jira_field_list" => atlassian::handle_jira_field_list(params.arguments, global).await,
            "jira_update" => atlassian::handle_jira_update(params.arguments, global).await,
            "jira_transition_list" => {
                atlassian::handle_jira_transition_list(params.arguments, global).await
            }
            "jira_link_list" => atlassian::handle_jira_link_list(params.arguments, global).await,
            "jira_link_type_list" => {
                atlassian::handle_jira_link_type_list(params.arguments, global).await
            }
            "jira_link_create" => {
                atlassian::handle_jira_link_create(params.arguments, global).await
            }
            "jira_link_delete" => {
                atlassian::handle_jira_link_delete(params.arguments, global).await
            }
            "jira_comment_add" => {
                atlassian::handle_jira_comment_add(params.arguments, global).await
            }
            "jira_comment_list" => {
                atlassian::handle_jira_comment_list(params.arguments, global).await
            }
            "jira_comment_update" => {
                atlassian::handle_jira_comment_update(params.arguments, global).await
            }
            "jira_comment_delete" => {
                atlassian::handle_jira_comment_delete(params.arguments, global).await
            }
            "jira_sprint_list" => {
                atlassian::handle_jira_sprint_list(params.arguments, global).await
            }
            "jira_board_list" => atlassian::handle_jira_board_list(params.arguments, global).await,
            "jira_attachment_list" => {
                atlassian::handle_jira_attachment_list(params.arguments, global).await
            }
            "jira_attachment_download" => {
                atlassian::handle_jira_attachment_download(params.arguments, global).await
            }
            "jira_attachment_upload" => {
                atlassian::handle_jira_attachment_upload(params.arguments, global).await
            }
            "jira_query_list" => atlassian::handle_jira_query_list(params.arguments, global).await,
            "jira_query_save" => atlassian::handle_jira_query_save(params.arguments, global).await,
            "jira_query_delete" => {
                atlassian::handle_jira_query_delete(params.arguments, global).await
            }
            "jira_query_load" => atlassian::handle_jira_query_load(params.arguments, global).await,
            "confluence_search" => {
                atlassian::handle_confluence_search(params.arguments, global).await
            }
            "confluence_page_get" => {
                atlassian::handle_confluence_page_get(params.arguments, global).await
            }
            "confluence_page_create" => {
                atlassian::handle_confluence_page_create(params.arguments, global).await
            }
            "confluence_page_update" => {
                atlassian::handle_confluence_page_update(params.arguments, global).await
            }
            "bitbucket_pr_list" => {
                atlassian::handle_bitbucket_pr_list(params.arguments, global).await
            }
            "bitbucket_pr_read" => {
                atlassian::handle_bitbucket_pr_read(params.arguments, global).await
            }
            "bitbucket_pr_create" => {
                atlassian::handle_bitbucket_pr_create(params.arguments, global).await
            }
            "bitbucket_pr_update" => {
                atlassian::handle_bitbucket_pr_update(params.arguments, global).await
            }
            "bitbucket_pr_comment_add" => {
                atlassian::handle_bitbucket_pr_comment_add(params.arguments, global).await
            }
            "bitbucket_pr_comment_list" => {
                atlassian::handle_bitbucket_pr_comment_list(params.arguments, global).await
            }
            "bitbucket_pr_comment_update" => {
                atlassian::handle_bitbucket_pr_comment_update(params.arguments, global).await
            }
            "bitbucket_pr_comment_delete" => {
                atlassian::handle_bitbucket_pr_comment_delete(params.arguments, global).await
            }
            "bitbucket_pr_comment_resolve" => {
                atlassian::handle_bitbucket_pr_comment_resolve(params.arguments, global).await
            }
            "bitbucket_pr_comment_reopen" => {
                atlassian::handle_bitbucket_pr_comment_reopen(params.arguments, global).await
            }
            "bitbucket_workspace_list" => {
                atlassian::handle_bitbucket_workspace_list(params.arguments, global).await
            }
            "bitbucket_repo_list" => {
                atlassian::handle_bitbucket_repo_list(params.arguments, global).await
            }
            "bitbucket_repo_branches" => {
                atlassian::handle_bitbucket_repo_branches(params.arguments, global).await
            }
            "bitbucket_repo_branch_create" => {
                atlassian::handle_bitbucket_repo_branch_create(params.arguments, global).await
            }
            "bitbucket_repo_branch_delete" => {
                atlassian::handle_bitbucket_repo_branch_delete(params.arguments, global).await
            }
            "bitbucket_deploy_key_list" => {
                atlassian::handle_bitbucket_deploy_key_list(params.arguments, global).await
            }
            "bitbucket_deploy_key_add" => {
                atlassian::handle_bitbucket_deploy_key_add(params.arguments, global).await
            }
            "bitbucket_deploy_key_remove" => {
                atlassian::handle_bitbucket_deploy_key_remove(params.arguments, global).await
            }
            "hn_read_item" => hn::handle_hn_read_item(params.arguments, global).await,
            "hn_list_items" => hn::handle_hn_list_items(params.arguments, global).await,
            "hn_search" => hn::handle_hn_search(params.arguments, global).await,
            "trace_get" => trace::handle_trace_get(params.arguments).await,
            "trace_list" => trace::handle_trace_list(params.arguments).await,
            "md_fetch" => md::handle_md_fetch(params.arguments, global).await,
            "md_render" => md::handle_md_render(params.arguments).await,
            "md_toc" => md::handle_md_toc(params.arguments, global).await,
            "images_generate" => images::handle_images_generate(params.arguments, global).await,
            "images_edit" => images::handle_images_edit(params.arguments, global).await,
            "images_vary" => images::handle_images_vary(params.arguments, global).await,
            "ui_annotations_list" => {
                annotations::handle_ui_annotations_list(params.arguments, global).await
            }
            "ui_annotations_get" => {
                annotations::handle_ui_annotations_get(params.arguments, global).await
            }
            "ui_annotations_resolve" => {
                annotations::handle_ui_annotations_resolve(params.arguments, global).await
            }
            "ui_annotations_clear" => {
                annotations::handle_ui_annotations_clear(params.arguments, global).await
            }
            "pdf_toc" => pdf::handle_pdf_toc(params.arguments, global).await,
            "pdf_read" => pdf::handle_pdf_read(params.arguments, global).await,
            "pdf_peek" => pdf::handle_pdf_peek(params.arguments, global).await,
            "pdf_images" => pdf::handle_pdf_images(params.arguments, global).await,
            "pdf_image" => pdf::handle_pdf_image(params.arguments, global).await,
            "pdf_info" => pdf::handle_pdf_info(params.arguments, global).await,
            "linear_auth_status" => {
                linear::handle_linear_auth_status(params.arguments, global).await
            }
            "linear_issue_get" => linear::handle_linear_issue_get(params.arguments, global).await,
            "linear_issue_list" => linear::handle_linear_issue_list(params.arguments, global).await,
            "linear_status_list" => {
                linear::handle_linear_status_list(params.arguments, global).await
            }
            "linear_issue_graph" => {
                linear::handle_linear_issue_graph(params.arguments, global).await
            }
            "linear_comment_list" => {
                linear::handle_linear_comment_list(params.arguments, global).await
            }
            "linear_relation_list" => {
                linear::handle_linear_relation_list(params.arguments, global).await
            }
            "linear_team_list" => linear::handle_linear_team_list(params.arguments, global).await,
            "linear_team_get" => linear::handle_linear_team_get(params.arguments, global).await,
            "linear_project_list" => {
                linear::handle_linear_project_list(params.arguments, global).await
            }
            "linear_project_get" => {
                linear::handle_linear_project_get(params.arguments, global).await
            }
            "linear_initiative_list" => {
                linear::handle_linear_initiative_list(params.arguments, global).await
            }
            "linear_initiative_get" => {
                linear::handle_linear_initiative_get(params.arguments, global).await
            }
            "linear_document_list" => {
                linear::handle_linear_document_list(params.arguments, global).await
            }
            "linear_document_get" => {
                linear::handle_linear_document_get(params.arguments, global).await
            }
            "linear_document_create" => {
                linear::handle_linear_document_create(params.arguments, global).await
            }
            "linear_document_update" => {
                linear::handle_linear_document_update(params.arguments, global).await
            }
            "linear_initiative_project_add" => {
                linear::handle_linear_initiative_project_add(params.arguments, global).await
            }
            "linear_project_status_list" => {
                linear::handle_linear_project_status_list(params.arguments, global).await
            }
            "linear_project_milestone_list" => {
                linear::handle_linear_project_milestone_list(params.arguments, global).await
            }
            "linear_project_milestone_create" => {
                linear::handle_linear_project_milestone_create(params.arguments, global).await
            }
            "linear_project_milestone_update" => {
                linear::handle_linear_project_milestone_update(params.arguments, global).await
            }
            "linear_project_create" => {
                linear::handle_linear_project_create(params.arguments, global).await
            }
            "linear_project_update" => {
                linear::handle_linear_project_update(params.arguments, global).await
            }
            "linear_project_update_create" => {
                linear::handle_linear_project_update_create(params.arguments, global).await
            }
            "linear_project_update_list" => {
                linear::handle_linear_project_update_list(params.arguments, global).await
            }
            "linear_user_list" => linear::handle_linear_user_list(params.arguments, global).await,
            "linear_state_list" => linear::handle_linear_state_list(params.arguments, global).await,
            "linear_label_list" => linear::handle_linear_label_list(params.arguments, global).await,
            "linear_cycle_list" => linear::handle_linear_cycle_list(params.arguments, global).await,
            "linear_issue_create" => {
                linear::handle_linear_issue_create(params.arguments, global).await
            }
            "linear_issue_update" => {
                linear::handle_linear_issue_update(params.arguments, global).await
            }
            "linear_issue_delete" => {
                linear::handle_linear_issue_delete(params.arguments, global).await
            }
            "linear_issue_restore" => {
                linear::handle_linear_issue_restore(params.arguments, global).await
            }
            "linear_comment_create" => {
                linear::handle_linear_comment_create(params.arguments, global).await
            }
            "linear_comment_update" => {
                linear::handle_linear_comment_update(params.arguments, global).await
            }
            "linear_comment_delete" => {
                linear::handle_linear_comment_delete(params.arguments, global).await
            }
            "linear_relation_add" => {
                linear::handle_linear_relation_add(params.arguments, global).await
            }
            "linear_relation_remove" => {
                linear::handle_linear_relation_remove(params.arguments, global).await
            }
            "find_tools" => find_tools::handle_find_tools(params.arguments, global, flags).await,
            "execute" => execute::handle_execute(params.arguments, global, flags).await,
            "call_tool" => call_tool::handle_call_tool(params.arguments, global, flags).await,
            _ => Err(JsonRpcError {
                code: -32602,
                message: format!("Unknown tool: {}", params.name),
                data: None,
            }),
        }
    })
}

#[cfg(test)]
mod builtin_cache_tests {
    use super::*;

    #[test]
    fn builtin_schemas_are_built_once() {
        for _ in 0..3 {
            builtin_tools();
            registered_tools();
        }
        assert_eq!(BUILTIN_BUILDS.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod dual_tests {
    use super::*;

    #[test]
    fn dual_result_carries_text_and_structured() {
        let value = to_dual_result(serde_json::json!({"identifier": "GUZ-85"})).unwrap();
        assert_eq!(
            value
                .get("structuredContent")
                .and_then(|v| v.get("identifier")),
            Some(&serde_json::json!("GUZ-85"))
        );
        let text = value
            .get("content")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("text"))
            .and_then(|v| v.as_str())
            .unwrap();
        assert!(text.contains("GUZ-85"));
        assert!(value.get("isError").is_none());
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::ServeFlags;
    use std::collections::BTreeSet;

    fn serve_flags(discovery: bool) -> ServeFlags {
        ServeFlags {
            discovery,
            code_mode: false,
        }
    }

    #[test]
    fn catalog_names_equal_registered_names_minus_meta_tools() {
        let catalog = super::tool_catalog();
        let registered = super::registered_tools();
        assert_eq!(catalog.len() + 3, registered.len());
        assert_eq!(catalog.len(), 119);
        let catalog_names: BTreeSet<String> = catalog.into_iter().map(|entry| entry.name).collect();
        let registry_names: BTreeSet<String> = registered
            .into_iter()
            .map(|tool| tool.name)
            .filter(|n| !super::is_meta_tool(n))
            .collect();
        assert_eq!(catalog_names, registry_names);
    }

    #[test]
    fn summaries_fit_the_cap() {
        for entry in super::tool_catalog() {
            assert!(!entry.summary.is_empty(), "{}", entry.name);
            assert!(
                entry.summary.chars().count() <= mcptools_core::catalog::SUMMARY_MAX_CHARS,
                "{}",
                entry.name
            );
        }
    }

    #[test]
    fn domains_equal_the_known_prefixes() {
        let catalog = super::tool_catalog();
        let domains: BTreeSet<&str> = catalog.iter().map(|entry| entry.domain.as_str()).collect();
        assert_eq!(
            domains,
            BTreeSet::from([
                "bitbucket",
                "confluence",
                "file",
                "gateway",
                "github",
                "hn",
                "http",
                "images",
                "jira",
                "linear",
                "md",
                "mermaid",
                "pdf",
                "plan",
                "trace",
                "ui",
                "work"
            ])
        );
    }

    #[test]
    fn tools_list_json_omits_summary() {
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        for tool in list["tools"].as_array().unwrap() {
            assert!(tool.get("summary").is_none());
            assert!(tool.get("name").is_some());
            assert!(tool.get("description").is_some());
            assert!(tool.get("inputSchema").is_some());
            assert!(tool.get("outputSchema").is_some());
        }
    }

    #[test]
    fn mcp_tools_list_includes_find_tools() {
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        assert!(tools
            .iter()
            .any(|t| t.get("name") == Some(&serde_json::json!("find_tools"))));
    }
    #[test]
    fn registry_tool_count_matches_expected() {
        assert_eq!(super::registered_tools().len(), 122);
    }

    #[test]
    fn plan_png_description_mentions_rendering() {
        let tool = super::registered_tools()
            .into_iter()
            .find(|tool| tool.name == "plan_png")
            .unwrap();
        assert!(tool.description.contains("renders"), "{}", tool.description);
        assert!(!tool.description.contains("does not render"));
    }

    const FIND_TOOLS_BUDGET_CHARS: usize = 2400;
    const JOINT_BUDGET_TOKENS: usize = 1203;

    #[test]
    fn joint_definition_fits_budget() {
        let list = super::handle_tools_list(ServeFlags {
            discovery: false,
            code_mode: true,
        })
        .unwrap();
        let tools = list["tools"].as_array().unwrap();
        let mut total = 0;
        for name in ["find_tools", "execute", "call_tool"] {
            let entry = tools
                .iter()
                .find(|tool| tool.get("name") == Some(&serde_json::json!(name)))
                .unwrap_or_else(|| panic!("{name} missing from code mode tools/list"));
            total += serde_json::to_string(entry).unwrap().len().div_ceil(4);
        }
        println!("joint tokens = {total} (budget {JOINT_BUDGET_TOKENS})");
        assert!(
            total <= JOINT_BUDGET_TOKENS,
            "joint tokens = {total} (budget {JOINT_BUDGET_TOKENS})"
        );
    }

    #[test]
    fn find_tools_definition_fits_budget() {
        let list = super::handle_tools_list(serve_flags(true)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        let entry = tools
            .iter()
            .find(|tool| tool.get("name") == Some(&serde_json::json!("find_tools")))
            .expect("find_tools missing from discovery tools/list");
        let length = serde_json::to_string(entry).unwrap().len();
        assert!(
            length <= FIND_TOOLS_BUDGET_CHARS,
            "find_tools tools/list entry is {length} chars, budget is {FIND_TOOLS_BUDGET_CHARS}"
        );
    }

    #[test]
    fn listed_tools_discovery_keeps_find_tools_and_call_tool() {
        let tools = super::listed_tools(super::registered_tools(), serve_flags(true));
        assert_eq!(
            tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["find_tools", "call_tool"]
        );
    }

    #[test]
    fn listed_tools_full_mode_is_unchanged() {
        let full = super::listed_tools(super::registered_tools(), serve_flags(false));
        let registered = super::registered_tools();
        assert_eq!(full.len(), registered.len());
        assert_eq!(
            full.iter().map(|t| &t.name).collect::<Vec<_>>(),
            registered.iter().map(|t| &t.name).collect::<Vec<_>>()
        );
    }

    #[test]
    fn gate_truth_table_for_flag_combinations() {
        let names = |flags: ServeFlags| -> Vec<String> {
            let list = super::handle_tools_list(flags).unwrap();
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(names(serve_flags(false)).len(), 122);
        assert_eq!(names(serve_flags(true)), ["find_tools", "call_tool"]);
        assert_eq!(
            names(ServeFlags {
                discovery: false,
                code_mode: true
            }),
            ["find_tools", "execute", "call_tool"]
        );
        assert_eq!(
            names(ServeFlags {
                discovery: true,
                code_mode: true
            }),
            ["find_tools", "execute", "call_tool"]
        );
    }

    #[test]
    fn annotations_follow_tool_metadata() {
        let tools = super::registered_tools();
        let annotations = |name: &str| {
            super::annotations_for(tools.iter().find(|tool| tool.name == name).unwrap())
        };
        assert_eq!(
            annotations("jira_search"),
            super::ToolAnnotations {
                read_only: true,
                destructive: false,
            }
        );
        assert_eq!(
            annotations("confluence_page_get"),
            super::ToolAnnotations {
                read_only: true,
                destructive: false,
            }
        );
        assert_eq!(
            annotations("jira_create"),
            super::ToolAnnotations {
                read_only: false,
                destructive: false,
            }
        );
        assert_eq!(
            annotations("jira_update"),
            super::ToolAnnotations {
                read_only: false,
                destructive: true,
            }
        );
        assert_eq!(
            annotations("jira_link_create"),
            super::ToolAnnotations {
                read_only: false,
                destructive: false,
            }
        );
        assert_eq!(
            annotations("jira_link_delete"),
            super::ToolAnnotations {
                read_only: false,
                destructive: true,
            }
        );
        assert_eq!(
            annotations("images_generate"),
            super::ToolAnnotations {
                read_only: false,
                destructive: false,
            }
        );
    }

    #[test]
    fn execute_entry_is_destructive() {
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        let entry = tools
            .iter()
            .find(|tool| tool.get("name") == Some(&serde_json::json!("execute")))
            .expect("execute missing from tools/list");
        assert_eq!(
            entry["annotations"]["destructiveHint"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn full_table_matches_oracle_annotations() {
        let destructive: std::collections::BTreeSet<&str> = [
            "plan_close",
            "plan_diff",
            "plan_write",
            "jira_update",
            "jira_comment_update",
            "jira_comment_delete",
            "jira_link_delete",
            "jira_query_save",
            "jira_query_delete",
            "bitbucket_pr_update",
            "bitbucket_pr_comment_update",
            "bitbucket_pr_comment_delete",
            "bitbucket_pr_comment_resolve",
            "bitbucket_pr_comment_reopen",
            "bitbucket_repo_branch_delete",
            "bitbucket_deploy_key_remove",
            "linear_document_update",
            "confluence_page_update",
            "linear_project_milestone_update",
            "linear_project_update",
            "linear_issue_update",
            "linear_issue_delete",
            "linear_comment_update",
            "linear_comment_delete",
            "linear_relation_remove",
            "ui_annotations_resolve",
            "ui_annotations_clear",
            "execute",
            "call_tool",
        ]
        .into_iter()
        .collect();
        let registry = super::registered_tools();
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 122);
        for tool in registry {
            let entry = tools
                .iter()
                .find(|entry| entry["name"] == tool.name)
                .unwrap_or_else(|| panic!("missing tool {}", tool.name));
            assert_eq!(
                entry["annotations"],
                serde_json::json!({
                    "readOnlyHint": tool.kind == super::ToolKind::Read,
                    "destructiveHint": destructive.contains(tool.name.as_str())
                }),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn delete_tools_are_destructive() {
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        let delete_tools: Vec<_> = tools
            .iter()
            .filter(|tool| tool["name"].as_str().unwrap().ends_with("_delete"))
            .collect();
        assert_eq!(delete_tools.len(), 7);
        for tool in delete_tools {
            assert_eq!(tool["annotations"]["destructiveHint"], true, "{tool}");
        }
    }

    #[test]
    fn registered_names_match_oracle_sets() {
        let write: std::collections::BTreeSet<&str> = [
            "http_request",
            "md_render",
            "mermaid_to_tldraw",
            "plan_close",
            "plan_diff",
            "plan_write",
            "gateway_login",
            "confluence_page_create",
            "confluence_page_update",
            "jira_create",
            "jira_update",
            "jira_comment_add",
            "jira_comment_update",
            "jira_comment_delete",
            "jira_link_create",
            "jira_link_delete",
            "jira_attachment_upload",
            "jira_query_save",
            "jira_query_delete",
            "bitbucket_pr_create",
            "bitbucket_deploy_key_add",
            "bitbucket_deploy_key_remove",
            "bitbucket_pr_comment_add",
            "bitbucket_pr_comment_update",
            "bitbucket_pr_comment_delete",
            "bitbucket_pr_comment_resolve",
            "bitbucket_pr_comment_reopen",
            "bitbucket_repo_branch_create",
            "bitbucket_repo_branch_delete",
            "bitbucket_pr_update",
            "linear_project_create",
            "linear_document_create",
            "linear_document_update",
            "linear_project_milestone_create",
            "linear_project_milestone_update",
            "linear_project_update",
            "linear_project_update_create",
            "linear_initiative_project_add",
            "linear_issue_create",
            "linear_issue_update",
            "linear_issue_delete",
            "linear_issue_restore",
            "linear_comment_create",
            "linear_comment_update",
            "linear_comment_delete",
            "linear_relation_add",
            "linear_relation_remove",
            "ui_annotations_resolve",
            "ui_annotations_clear",
            "work_status_snapshot_save",
            "execute",
            "call_tool",
        ]
        .into_iter()
        .collect();
        let spend: std::collections::BTreeSet<&str> =
            ["images_generate", "images_edit", "images_vary"]
                .into_iter()
                .collect();
        let read: std::collections::BTreeSet<&str> = [
            "file_stat",
            "plan_png",
            "plan_url",
            "jira_status_list",
            "jira_search",
            "confluence_page_get",
            "confluence_search",
            "hn_read_item",
            "hn_list_items",
            "hn_search",
            "trace_get",
            "trace_list",
            "md_fetch",
            "md_toc",
            "jira_field_list",
            "jira_get",
            "jira_transition_list",
            "jira_link_list",
            "jira_link_type_list",
            "jira_comment_list",
            "jira_board_list",
            "jira_sprint_list",
            "jira_attachment_list",
            "jira_attachment_download",
            "jira_query_list",
            "jira_query_load",
            "github_pr_view",
            "work_status",
            "bitbucket_pr_list",
            "bitbucket_pr_read",
            "bitbucket_pr_comment_list",
            "bitbucket_workspace_list",
            "bitbucket_repo_list",
            "bitbucket_repo_branches",
            "bitbucket_deploy_key_list",
            "ui_annotations_list",
            "ui_annotations_get",
            "gateway_status",
            "pdf_toc",
            "pdf_read",
            "pdf_peek",
            "pdf_images",
            "pdf_image",
            "pdf_info",
            "linear_auth_status",
            "linear_issue_get",
            "linear_issue_list",
            "linear_status_list",
            "linear_issue_graph",
            "linear_comment_list",
            "linear_relation_list",
            "linear_team_list",
            "linear_team_get",
            "linear_project_list",
            "linear_project_get",
            "linear_project_status_list",
            "linear_initiative_list",
            "linear_initiative_get",
            "linear_document_get",
            "linear_document_list",
            "linear_project_milestone_list",
            "linear_project_update_list",
            "linear_user_list",
            "linear_state_list",
            "linear_label_list",
            "linear_cycle_list",
            "find_tools",
        ]
        .into_iter()
        .collect();
        let union: std::collections::BTreeSet<&str> =
            write.union(&spend).chain(read.iter()).copied().collect();
        assert_eq!(union.len(), 122);
        let mut actual_write = BTreeSet::new();
        let mut actual_spend = BTreeSet::new();
        let mut actual_read = BTreeSet::new();
        for tool in super::registered_tools() {
            match tool.kind {
                super::ToolKind::Write => actual_write.insert(tool.name),
                super::ToolKind::Spend => actual_spend.insert(tool.name),
                super::ToolKind::Read => actual_read.insert(tool.name),
            };
        }
        let names = |set: std::collections::BTreeSet<&str>| {
            set.into_iter().map(str::to_string).collect::<BTreeSet<_>>()
        };
        assert_eq!(actual_write, names(write));
        assert_eq!(actual_spend, names(spend));
        assert_eq!(actual_read, names(read));
    }

    #[test]
    fn pilot_entries_carry_reviewed_annotations() {
        let list = super::handle_tools_list(serve_flags(false)).unwrap();
        let tools = list["tools"].as_array().unwrap();
        let entry = |name: &str| {
            tools
                .iter()
                .find(|t| t.get("name") == Some(&serde_json::json!(name)))
                .unwrap_or_else(|| panic!("missing tool {name}"))
        };
        assert_eq!(
            entry("jira_search")["annotations"],
            serde_json::json!({"readOnlyHint": true, "destructiveHint": false})
        );
        assert_eq!(
            entry("jira_create")["annotations"],
            serde_json::json!({"readOnlyHint": false, "destructiveHint": false})
        );
        assert_eq!(
            entry("images_generate")["annotations"],
            serde_json::json!({"readOnlyHint": false, "destructiveHint": false})
        );
        for tool in tools {
            let annotations = tool.get("annotations").unwrap();
            assert!(annotations.get("idempotentHint").is_none());
            assert!(annotations.get("openWorldHint").is_none());
        }
    }

    #[test]
    fn catalog_never_contains_a_tool_named_none() {
        let catalog = super::tool_catalog();
        assert!(!catalog.iter().any(|e| e.name == "none"));
    }
}

#[cfg(test)]
mod declaration_tests {
    use super::*;

    fn named(name: &str) -> Tool {
        super::registered_tools()
            .into_iter()
            .find(|tool| tool.name == name)
            .unwrap()
    }

    #[test]
    fn jira_search_declaration() {
        let tool = named("jira_search");
        let head = "interface JiraSearchInput {\n  fields?: string[];\n  limit?: number;\n  nextPageToken?: string;\n  query?: string;\n  queryName?: string;\n}\n\ninterface JiraSearchIssueOutput {\n  assignee?: string | null;\n  description?: string | null;\n  key?: string;\n  status?: string;\n  summary?: string;\n}\n\ninterface JiraSearchOutput {\n  issues?: JiraSearchIssueOutput[];\n  next_page_token?: string | null;\n  total?: number;\n}\n\n";
        let want =
            format!("{head}/** {} */\ndeclare function jira_search(input: JiraSearchInput): Promise<JiraSearchOutput>;\n", tool.description);
        assert_eq!(super::declaration(&tool), want);
    }

    #[test]
    fn jira_mutation_declarations_include_metadata() {
        for name in ["jira_create", "jira_update"] {
            let declaration = super::declaration(&named(name));
            for field in [
                "labels?: string[];",
                "components?: string[];",
                "dueDate?: string;",
                "parent?: string;",
            ] {
                assert!(declaration.contains(field), "missing {name}.{field}");
            }
            if name == "jira_update" {
                for field in [
                    "summary?: string;",
                    "clearLabels?: boolean;",
                    "clearComponents?: boolean;",
                    "clearDueDate?: boolean;",
                    "clearParent?: boolean;",
                ] {
                    assert!(declaration.contains(field), "missing {name}.{field}");
                }
            }
        }
    }

    #[tokio::test]
    async fn jira_mutations_keep_write_gating() {
        let global = crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        };
        for name in ["jira_create", "jira_update"] {
            assert_eq!(named(name).kind, super::ToolKind::Write);
            for flags in [
                super::ServeFlags {
                    discovery: false,
                    code_mode: false,
                },
                super::ServeFlags {
                    discovery: true,
                    code_mode: false,
                },
                super::ServeFlags {
                    discovery: false,
                    code_mode: true,
                },
            ] {
                let denied = super::handle_tools_call(
                    Some(serde_json::json!({"name": name, "arguments": {}})),
                    &global,
                    flags,
                )
                .await
                .unwrap();
                assert_eq!(denied["isError"], true);
                assert!(denied["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("allowWrites"));
                let allowed = super::handle_tools_call(
                    Some(serde_json::json!({"name": name, "arguments": {"allowWrites": true}})),
                    &global,
                    flags,
                )
                .await
                .unwrap_err();
                assert_eq!(allowed.code, -32602);
            }
        }
    }

    #[test]
    fn pdf_read_declaration() {
        let tool = named("pdf_read");
        let head = "interface PdfReadInput {\n  fields?: string[];\n  path: string;\n  sectionId?: string;\n}\n\ntype PdfReadImageFormat = \"Jpeg\" | \"Png\" | \"Jpeg2000\" | \"Gif\" | \"Tiff\" | \"Bmp\" | \"WebP\" | \"Unknown\";\n\ntype PdfReadImageId = string;\n\ninterface PdfReadImageRef {\n  format?: PdfReadImageFormat;\n  id?: PdfReadImageId;\n}\n\ntype PdfReadSectionId = string;\n\ninterface PdfReadOutput {\n  id?: PdfReadSectionId;\n  images?: PdfReadImageRef[];\n  text?: string;\n  title?: string;\n}\n\n";
        let want =
            format!("{head}/** {} */\ndeclare function pdf_read(input: PdfReadInput): Promise<PdfReadOutput>;\n", tool.description);
        assert_eq!(super::declaration(&tool), want);
    }

    #[test]
    fn linear_issue_list_declaration() {
        let tool = named("linear_issue_list");
        let head = "interface LinearIssueListInput {\n  /** Fetch all remaining pages; can produce large output */\n  all?: boolean;\n  /** Assignee user UUID or 'me' */\n  assignee?: string;\n  /** Continue after pageInfo.endCursor with the same filters and sort */\n  cursor?: string;\n  /** Cycle number or id */\n  cycle?: string;\n  fields?: string[];\n  /** Label name */\n  label?: string;\n  /** Items per page (default: 25, range 1–250); use cursor or all for more */\n  limit?: number;\n  /** Project id or name (names need team) */\n  project?: string;\n  /** Case-sensitive substring in title or description (not comments) */\n  query?: string;\n  /** Issue order: priority or updatedAt; omitted means updatedAt, newest first */\n  sort?: \"priority\" | \"updatedAt\";\n  /** Workflow state name (e.g. Todo) */\n  state?: string;\n  /** Team id, key, or name */\n  team?: string;\n  /** Only issues updated at or after RFC3339 time (e.g. 2026-01-01T00:00:00Z) */\n  updatedAfter?: string;\n}\n\ninterface LinearIssueListBlocker {\n  identifier?: string;\n  state?: string;\n}\n\ninterface LinearIssueListIssueMini {\n  blocked_by?: LinearIssueListBlocker[];\n  description?: string | null;\n  id?: string;\n  identifier?: string;\n  labels?: string[];\n  parent?: string | null;\n  priority?: string | null;\n  project?: LinearIssueListProject | null;\n  state?: string;\n  title?: string;\n  url?: string;\n}\n\ninterface LinearIssueListPageInfo {\n  endCursor?: string | null;\n  hasNextPage?: boolean;\n}\n\ninterface LinearIssueListProject {\n  id?: string;\n  name?: string;\n}\n\ninterface LinearIssueListOutput {\n  nodes?: LinearIssueListIssueMini[];\n  pageInfo?: LinearIssueListPageInfo;\n}\n\n";
        let want =
            format!("{head}/** {} */\ndeclare function linear_issue_list(input: LinearIssueListInput): Promise<LinearIssueListOutput>;\n", tool.description);
        assert_eq!(super::declaration(&tool), want);
    }

    #[test]
    fn linear_issue_mutation_declarations_include_planning_fields() {
        for name in ["linear_issue_create", "linear_issue_update"] {
            let declaration = super::declaration(&named(name));
            for field in [
                "priority?: number;",
                "estimate?: number;",
                "dueDate?: string;",
                "cycle?: string;",
                "project?: string;",
            ] {
                assert!(declaration.contains(field), "missing {name}.{field}");
            }
            if name == "linear_issue_update" {
                for field in [
                    "clearEstimate?: boolean;",
                    "clearDueDate?: boolean;",
                    "clearCycle?: boolean;",
                    "clearProject?: boolean;",
                ] {
                    assert!(declaration.contains(field), "missing {name}.{field}");
                }
            }
        }
    }

    #[test]
    fn md_fetch_declaration() {
        let tool = named("md_fetch");
        let head = "interface MdFetchInput {\n  /** @default null */\n  fields?: string[];\n  /** @default null */\n  index?: number;\n  /** @default null */\n  limit?: number;\n  /** @default false */\n  main_content?: boolean;\n  /** @default null */\n  offset?: number;\n  /** @default null */\n  page?: number;\n  /** @default null */\n  raw_html?: boolean;\n  /** @default null */\n  selector?: string;\n  /** @default null */\n  strategy?: string;\n  /** @default null */\n  timeout?: number;\n  url: string;\n}\n\ntype MdFetchFullPageReason = \"no_unique_landmark\" | \"too_little_text\";\n\ntype MdFetchLandmarkRule = \"article_body\" | \"article\" | \"main\";\n\ntype MdFetchMainContentChoice = {\n  element?: string;\n  outcome?: \"landmark\";\n  rule?: MdFetchLandmarkRule;\n} | {\n  outcome?: \"full_page\";\n  reason?: MdFetchFullPageReason;\n};\n\ninterface MdFetchMdPaginationInfo {\n  current_page?: number;\n  has_more?: boolean;\n  limit?: number;\n  total_characters?: number;\n  total_pages?: number;\n}\n\ninterface MdFetchOutput {\n  content?: string;\n  elements_found?: number | null;\n  fetch_time_ms?: number;\n  html_length?: number;\n  main_content?: MdFetchMainContentChoice | null;\n  pagination?: MdFetchMdPaginationInfo;\n  selector_used?: string | null;\n  strategy_applied?: string | null;\n  title?: string | null;\n  url?: string;\n}\n\n";
        let want =
            format!("{head}/** {} */\ndeclare function md_fetch(input: MdFetchInput): Promise<MdFetchOutput>;\n", tool.description);
        assert_eq!(super::declaration(&tool), want);
    }

    #[test]
    fn bitbucket_pr_read_declaration() {
        let tool = named("bitbucket_pr_read");
        let head = "interface BitbucketPrReadInput {\n  diffLimit?: number;\n  fields?: string[];\n  limit?: number;\n  lineLimit?: number;\n  noDiff?: boolean;\n  prNumber: number;\n  repo: string;\n}\n\ninterface BitbucketPrReadCommentOutput {\n  author?: string;\n  content?: string;\n  created_on?: string;\n  id?: number;\n  inline_line?: number | null;\n  inline_path?: string | null;\n  is_inline?: boolean;\n}\n\ninterface BitbucketPrReadDiffstatOutput {\n  files?: BitbucketPrReadFileStatOutput[];\n  total_deletions?: number;\n  total_files?: number;\n  total_insertions?: number;\n}\n\ninterface BitbucketPrReadFileStatOutput {\n  lines_added?: number;\n  lines_removed?: number;\n  old_path?: string | null;\n  path?: string;\n  status?: string;\n}\n\ninterface BitbucketPrReadOutput {\n  approvals?: string[];\n  author?: string;\n  comments?: BitbucketPrReadCommentOutput[];\n  created_on?: string;\n  description?: string | null;\n  destination_branch?: string;\n  destination_commit?: string | null;\n  destination_repo?: string;\n  diff_content?: string | null;\n  diffstat?: BitbucketPrReadDiffstatOutput;\n  html_link?: string;\n  id?: number;\n  reviewers?: string[];\n  source_branch?: string;\n  source_commit?: string | null;\n  source_repo?: string;\n  state?: string;\n  title?: string;\n  updated_on?: string;\n}\n\n";
        let want =
            format!("{head}/** {} */\ndeclare function bitbucket_pr_read(input: BitbucketPrReadInput): Promise<BitbucketPrReadOutput>;\n", tool.description);
        assert_eq!(super::declaration(&tool), want);
    }

    #[test]
    fn declarations_keep_given_order_and_reject_unknown() {
        let names = vec!["pdf_read".to_string(), "jira_search".to_string()];
        let text = super::declarations(&names).unwrap();
        assert!(
            text.find("declare function pdf_read").unwrap()
                < text.find("declare function jira_search").unwrap()
        );
        assert!(text.ends_with(";\n") && !text.ends_with("\n\n"));

        let all = super::declarations(&[]).unwrap();
        assert_eq!(
            all.matches("declare function ").count(),
            super::registered_tools().len()
        );

        let err = super::declarations(&["nope_tool".to_string()]).unwrap_err();
        assert!(err.to_string().contains("nope_tool"));
    }

    fn pascal_case(name: &str) -> String {
        name.split('_')
            .map(|piece| {
                let mut chars = piece.chars();
                match chars.next() {
                    None => String::new(),
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                }
            })
            .collect()
    }

    fn ref_targets(schema: &serde_json::Value, out: &mut Vec<String>) {
        match schema {
            serde_json::Value::Object(map) => {
                if let Some(name) = map
                    .get("$ref")
                    .and_then(|link| link.as_str())
                    .and_then(|link| link.strip_prefix("#/$defs/"))
                {
                    out.push(name.to_string());
                }
                for value in map.values() {
                    ref_targets(value, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    ref_targets(item, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn sweep_covers_every_registered_tool() {
        let tools = super::registered_tools();
        let mut unknown_tools = std::collections::BTreeSet::new();
        for tool in &tools {
            let text = super::declaration(tool);
            let mut targets = vec![];
            ref_targets(&tool.input_schema, &mut targets);
            ref_targets(&tool.output_schema, &mut targets);
            let prefix = pascal_case(&tool.name);
            for target in targets {
                let named = format!("{prefix}{target}");
                assert!(
                    text.contains(&format!("interface {named} "))
                        || text.contains(&format!("type {named} =")),
                    "{}: missing definition for {target}",
                    tool.name
                );
            }
            assert!(!text.contains("$ref"), "{}: raw $ref leaked", tool.name);
            assert!(
                !text.contains("#/$defs"),
                "{}: raw #/$defs leaked",
                tool.name
            );
            if [": unknown", "= unknown", " | unknown"]
                .iter()
                .any(|pattern| text.contains(pattern))
                && tool.name != "execute"
                && tool.name != "call_tool"
                && tool.name != "trace_get"
            {
                unknown_tools.insert(tool.name.clone());
            }
        }
        assert_eq!(unknown_tools, std::collections::BTreeSet::new());
    }
}

#[cfg(test)]
mod policy_tests {
    use super::{call_tool, call_with_policy, execute, find_tools, handle_tools_call, ServeFlags};
    use mcptools_core::config::Mcp;
    use serde_json::{json, Value};

    const UNAVAILABLE: &str = "Operator policy could not be loaded from the config file, so the call is refused; run `mcptools config check`";

    fn global() -> crate::Global {
        crate::Global {
            verbose: false,
            execute_timeout_secs: 30,
            execute_max_timeout_secs: 1800,
            execute_memory_mb: 64,
            execute_output_kb: 256,
        }
    }

    fn flags() -> ServeFlags {
        ServeFlags {
            discovery: false,
            code_mode: false,
        }
    }

    fn policy(text: &str) -> Mcp {
        mcptools_core::config::parse(text).unwrap().mcp
    }

    async fn direct(
        policy: &Mcp,
        name: &str,
        arguments: Value,
    ) -> Result<Value, super::JsonRpcError> {
        find_tools::isolate_jev_env();
        call_with_policy(
            Some(json!({"name": name, "arguments": arguments})),
            &global(),
            flags(),
            policy,
        )
        .await
    }

    fn refusal(result: Result<Value, super::JsonRpcError>) -> String {
        let result = result.expect("an isError result");
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    fn operator(tool: &str) -> String {
        format!("{tool} is denied by operator configuration; it cannot be used from tools/call")
    }

    #[tokio::test]
    async fn denied_tool_is_refused_with_both_grants() {
        let policy = policy("[mcp]\ndeny_tools = ['jira_create']\n");
        let arguments = json!({"allowWrites": true, "allowSpend": true});
        let text = refusal(direct(&policy, "jira_create", arguments).await);
        assert_eq!(text, operator("jira_create"));
    }

    #[tokio::test]
    async fn denied_tool_is_refused_by_alias() {
        let policy = policy("[mcp]\ndeny_tools = ['linear_issue_get']\n");
        let text = refusal(direct(&policy, "linear_issue_view", json!({})).await);
        assert_eq!(text, operator("linear_issue_get"));
    }

    #[tokio::test]
    async fn read_tool_reclassified_to_write_needs_allow_writes() {
        let policy = policy("[mcp.tool_classes]\npdf_info = 'write'\n");
        let text = refusal(direct(&policy, "pdf_info", json!({"allowSpend": true})).await);
        assert_eq!(
            text,
            "pdf_info is a write tool; pass allowWrites: true in tools/call arguments"
        );
        let error = direct(&policy, "pdf_info", json!({"allowWrites": true}))
            .await
            .unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[tokio::test]
    async fn read_tool_reclassified_to_spend_needs_allow_spend() {
        let policy = policy("[mcp.tool_classes]\npdf_info = 'spend'\n");
        let text = refusal(direct(&policy, "pdf_info", json!({"allowWrites": true})).await);
        assert_eq!(
            text,
            "pdf_info is a spend tool; pass allowSpend: true in tools/call arguments"
        );
        let error = direct(&policy, "pdf_info", json!({"allowSpend": true}))
            .await
            .unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[tokio::test]
    async fn denied_meta_tools_are_refused_directly() {
        let policy = policy("[mcp]\ndeny_tools = ['find_tools', 'execute', 'call_tool']\n");
        for (name, arguments) in [
            ("find_tools", json!({"domain": "pdf"})),
            ("execute", json!({"code": "return 1"})),
            ("call_tool", json!({"name": "pdf_info", "input": {}})),
        ] {
            let text = refusal(direct(&policy, name, arguments).await);
            assert_eq!(text, operator(name));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn meta_tools_keep_their_own_grants_and_ignore_tool_classes() {
        let policy = policy(
            "[mcp.tool_classes]\nexecute = 'spend'\ncall_tool = 'spend'\nfind_tools = 'spend'\n",
        );
        let found = direct(&policy, "find_tools", json!({"domain": "pdf"}))
            .await
            .unwrap();
        assert_ne!(found["isError"], true, "{found}");
        let executed = direct(
            &policy,
            "execute",
            json!({"code": "try { await jira_create({}) } catch (e) { return e.kind }", "allowWrites": true}),
        )
        .await
        .unwrap();
        assert_eq!(executed["structuredContent"]["result"], "invalid_input");
        let error = direct(
            &policy,
            "call_tool",
            json!({"name": "jira_create", "input": {}, "allowWrites": true}),
        )
        .await
        .unwrap_err();
        assert!(
            error.message.starts_with("Invalid arguments"),
            "{}",
            error.message
        );
    }

    fn config_file(dir: &tempfile::TempDir, text: &str) {
        find_tools::isolate_jev_env();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        std::env::set_var("MCPTOOLS_CONFIG", path);
    }

    const BROKEN: &str = "[mcp]\ndeny_tools = ['x']\nsk-SECRET-KEY = 'sk-SECRET-VALUE'\n";

    #[tokio::test]
    async fn broken_config_refuses_direct_calls() {
        let dir = tempfile::tempdir().unwrap();
        config_file(&dir, BROKEN);
        for name in ["pdf_info", "execute"] {
            let result = handle_tools_call(
                Some(json!({"name": name, "arguments": {"code": "return 1"}})),
                &global(),
                flags(),
            )
            .await;
            assert_eq!(refusal(result), UNAVAILABLE);
        }
    }

    #[tokio::test]
    async fn broken_config_refuses_call_tool() {
        let dir = tempfile::tempdir().unwrap();
        config_file(&dir, BROKEN);
        let result = call_tool::handle_call_tool(
            Some(json!({"name": "pdf_info", "input": {}})),
            &global(),
            flags(),
        )
        .await;
        assert_eq!(refusal(result), UNAVAILABLE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn broken_config_refuses_execute_tool_calls_and_fetch() {
        let dir = tempfile::tempdir().unwrap();
        config_file(&dir, BROKEN);
        let code = "const out = []; for (const call of [() => pdf_info({path: 'x'}), () => fetch('http://127.0.0.1:1/')]) { try { await call(); out.push('ran') } catch (e) { out.push(e.message) } } return out";
        let executed = execute::handle_execute(Some(json!({"code": code})), &global(), flags())
            .await
            .unwrap();
        let output = executed["structuredContent"].to_string();
        assert_eq!(output.matches(UNAVAILABLE).count(), 2, "{output}");
        assert!(!output.contains("SECRET"), "{output}");
    }

    #[tokio::test]
    async fn missing_config_restricts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        find_tools::isolate_jev_env();
        std::env::set_var("MCPTOOLS_CONFIG", dir.path().join("absent.toml"));
        let error = handle_tools_call(
            Some(json!({"name": "pdf_info", "arguments": {}})),
            &global(),
            flags(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, -32602);
    }
}
