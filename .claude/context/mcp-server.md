# MCP Server Configuration

mcptools can run as an MCP (Model Context Protocol) server.

The built-in registry has 114 tools: 111 catalog tools and 3 meta tools.
Configured upstream tools extend the catalog, not `tools/list`.
`plan_write` stores a diagram (Write; requires `allowWrites: true`);
`plan_url` reads its persisted URL (Read). `plan_diff` reads changes and advances
the baseline (destructive Write; requires `allowWrites: true`). `plan_png`
returns the board PNG path, rendering headlessly when stale (Read). See [Plan diagrams](diagram.md).

## Transport Modes

### stdio (Local Agents)

```bash
mcptools mcp stdio
```

For local agents like Claude Desktop that communicate via stdin/stdout.

### SSE (Web Clients)

```bash
mcptools mcp sse --port 3000 --host 127.0.0.1
```

For web-based clients using Server-Sent Events over HTTP.

mcptools mcp catalog # Print the compact tool catalog (domain, name, summary)
mcptools mcp declarations [NAME...] # Print TypeScript declarations for named tools (all tools without names)

### JSON-RPC notifications

Messages without an `id` are notifications. Both transports ignore them before
method dispatch, including `notifications/initialized`, `notifications/cancelled`,
and unknown methods. Stdio writes nothing; `/message` returns HTTP 202 with an
empty body, not a JSON-RPC response. An explicit `id: null` is still a request.
Unknown requests keep error `-32601`.

Regression evidence for GUZ-1228: before the fix, `RUST_TEST_THREADS=1 cargo xtask lint`
failed at `crates/mcptools/tests/mcp_notifications.rs:31` (three responses, expected
two), and `crates/mcptools/src/mcp/mod.rs:41` (unknown notification returned
`-32601`, expected no response). The protocol decision is the pure `parse_request`
function in `mcp/mod.rs`; stdio and SSE consume its optional response.

## Upstream gateway

Configure once in `~/.config/mcptools/config.toml`; all harnesses running
mcptools with the same environment use it automatically. An absolute
`XDG_CONFIG_HOME` changes the base to `$XDG_CONFIG_HOME/mcptools/config.toml`.
An unset, empty or relative `XDG_CONFIG_HOME` uses `$HOME/.config` instead.
`MCPTOOLS_CONFIG` selects a different file instead of the default file; a
relative override resolves from the working directory, an empty override is
ignored. Missing files, including an explicit override, mean defaults and no
upstreams; nothing is created. Missing HOME without an absolute XDG base or
file override is an actionable error. The path convention is the same on macOS
and Linux, not macOS Application Support.

The sectioned TOML configuration layers defaults with one global file. There
is no per-store or repository layer. Supported sections are `[gateway]`, `[atlassian]`, `[linear]`, `[jev]`, `[images]`, `[http]`, `[general]`, `[mcp]`, `[diagram]`, and `[md]`.
Unknown sections and keys fail validation. CLI flags and per-call arguments override environment values, then file values, then built-in defaults.

| File keys | Environment variables |
|-----------|-----------------------|
| `[general].verbose` | `MCPTOOLS_VERBOSE` |
| `[mcp].discovery`, `code_mode`, `jev_per_tool` | `MCPTOOLS_DISCOVERY`, `MCPTOOLS_CODE_MODE`, `MCPTOOLS_JEV_PER_TOOL` |
| `[mcp].mermaid_op_limit` | `MCPTOOLS_MERMAID_OP_LIMIT` |
| `[mcp].tool_timeout_secs` | `MCPTOOLS_TOOL_TIMEOUT_SECS` |
| `[mcp].execute_timeout_secs`, `execute_max_timeout_secs`, `execute_memory_mb`, `execute_output_kb` | `MCPTOOLS_EXECUTE_TIMEOUT_SECS`, `MCPTOOLS_EXECUTE_MAX_TIMEOUT_SECS`, `MCPTOOLS_EXECUTE_MEMORY_MB`, `MCPTOOLS_EXECUTE_OUTPUT_KB` |
| `[mcp].deny_tools`, `tool_classes` | None (file only) |
| `[diagram].host`, `port`, `share_seconds`, `ttl_seconds`, `idle_check_seconds`, `idle_grace_seconds` | Corresponding `MCPTOOLS_DIAGRAM_*` variables |
| `[md].timeout` | `MD_TIMEOUT` |
| `[http].allowed_hosts` | `MCPTOOLS_HTTP_ALLOWED_HOSTS` (comma-separated override) |
| `[gateway].timeout_secs`, `[[gateway.upstreams]].timeout_secs` | None (config only) |

`CHROME` remains the executable override; `RALPH_INBOX` remains operator-controlled because it grants an external notification write target. `LLM_STREAM_BIN` is test-only. Platform selectors such as `MCPTOOLS_CONFIG`, `XDG_CONFIG_HOME`, `HOME`, `XDG_DATA_HOME`, `APPDATA`, and `PATH` remain environment only, as do terminal autodetection variables `TERM`, `TERM_PROGRAM`, `KITTY_WINDOW_ID`, and `TMUX`. `PORT` sets the Linear chart `--serve` port per invocation (default 0, ephemeral) and is outside this migration; `CALENDSYNC_DEV_URL` is development-only. `HN_ITEM`, `HN_LIMIT`, `MD_URL`, `MD_SELECTOR`, `MD_STRATEGY`, `MD_INDEX`, `MD_PAGINATED`, `MD_OFFSET`, `MD_LIMIT`, `MD_PAGE`, and `MD_OUTPUT` remain per-invocation environment arguments.

```toml
[[gateway.upstreams]]
prefix = "context7"
command = "npx"
args = ["-y", "@upstash/context7-mcp"]
readOnly = ["resolve-library-id", "query-docs"]
```

`mcptools config path` prints the resolved path without reading the file.
`mcptools config check` checks TOML, keys, types and static gateway policy;
it prints the path plus `ok:` or `defaults apply`. Errors name the path and
invalid key or TOML line/column and exit nonzero without printing source lines.
It never starts upstream commands, discovers tools or writes the cache.
For a remote Streamable HTTP server, configure a URL instead of a command:

```toml
[[gateway.upstreams]]
prefix = "remote"
url = "https://example.com/mcp"
readOnly = ["search"]
[gateway.upstreams.headers]
Authorization = "Bearer ${REMOTE_MCP_TOKEN}"
```

URLs must use HTTPS, except loopback HTTP. Set exactly one of `command` or `url`;
an empty `command` with a URL is invalid. HTTP header values support `${NAME}`,
where NAME matches `[A-Za-z_][A-Za-z0-9_]*`. The gateway reads the process
environment each time it starts an upstream, including reconnects. Export the
variable in the environment that starts mcptools; `[gateway.upstreams.env]`
does not supply HTTP variables. Missing, empty or non-Unicode values skip only
that upstream, with a warning naming its prefix, header and variable, never a
value. `$$` writes a literal `$` (`$${NAME}` writes literal `${NAME}`);
unbraced `$NAME` stays literal. No defaults, nesting or recursive expansion
is supported. Malformed references fail `config check`. A valid reference with
a missing variable produces a name-only warning but check still succeeds:
syntax can be checked without deploying secrets. Check does not start upstreams.
Expansion applies only to HTTP header values, not URLs, commands, args, env or
OAuth settings. Resolved values are not written into config or cache. Only
header names contribute to the cache fingerprint, so secret rotation does not
change it. HTTP sessions support JSON and event-stream responses, retain the initialization
session ID, and send best-effort DELETE on normal exit and request errors.
Protocol headers override configured headers. OAuth requires explicit login;
legacy SSE is not supported. The gateway uses its own client for both transports. Protect the
configuration file because it can contain credentials.

**SSE resume.** When an upstream event-stream ends before the JSON-RPC response for
the request id, the gateway resumes per the Streamable HTTP spec: GET with `Last-Event-ID`
(last `id:` seen, priming events included), `Accept: text/event-stream`, and the
`Mcp-Session-Id` and `MCP-Protocol-Version` headers. It repeats until the response arrives.
Limits: 5 resume GETs per call; delay is the server `retry:` value (capped at 30s), else
100ms doubling to 2s. The per-call tool timeout covers the whole call, resumes included
(`Upstream <name> timed out`). A stream with no event id, a non-2xx or non-event-stream
answer to the GET (for example 405), a failed GET, or an exhausted budget fails with
`Upstream <name> stream dropped and could not be resumed`. Parsing, the resume decision
and the budget are pure code in `crates/core/src/sse.rs`; the GET is in
`crates/mcptools/src/gateway/http.rs`.

OAuth upstreams refresh on resume with the same `refresh_action` decision as the first
request. An already-expired token is refreshed before the GET. A 401 on the GET refreshes
once and retries the same GET with the new token (no extra resume budget used). A failed
refresh or a second 401 fails with the `OAuth authentication failed for <name>` error that
names `gateway_status` and `gateway_login`, not "stream dropped". At most one refresh per
resume. Refresh time counts against the per-call deadline (`Upstream <name> timed out`).

The first request works the same way: one deadline starts when the call starts. A stalled token refresh (expired token or a 401) ends the call as `Upstream <name> timed out` within the call limit. The request after a refresh gets only the time left, and a stream resume shares the same deadline.

HTTP tool results are redacted for credential headers: `Authorization`,
`Proxy-Authorization`, `Cookie`, or any name containing `token`, `key`,
`secret`, `password` or `auth` (case-insensitive). The full value is redacted,
and for `<scheme> <credential>` values such as `Bearer abc` the bare credential
is redacted too. Header-derived candidates shorter than 8 characters are not
collected. Other headers (for example `X-Team`) do not supply redaction
candidates. Referenced environment values are additionally redacted, including
short values and references in non-credential headers. OAuth access tokens,
refresh tokens and client secrets are also
redacted when nonempty, without the header minimum length. The client retains
old and new secrets across refresh. Redacted result keys that collide fail the
call.

`args`, `env` and `readOnly` default to empty. Environment entries override
the inherited environment; values are literal, not variable substitutions.
Add environment entries with `[gateway.upstreams.env]` below an upstream.
Commands are executed directly, not through a shell. Relative paths use the
mcptools working directory; use absolute paths for stable configuration.
Tool calls use the upstream's `timeout_secs`, then `[gateway].timeout_secs`,
then `[mcp].tool_timeout_secs`, then the built-in 300 seconds. Both gateway
settings accept integers from 1 through 3600; `config check` rejects zero, other
types and values above 3600. The limit applies to stdio and HTTP upstreams.
Startup, discovery and `gateway status` use `[mcp].tool_timeout_secs` (else 30 seconds), not the
gateway values.
For example, set a shared default before the upstream tables:

```toml
[gateway]
timeout_secs = 60

[[gateway.upstreams]]
prefix = "slow"
command = "/absolute/path/to/server"
timeout_secs = 120
```

Prefixes must be unique ASCII letters/digits, starting with a letter; no
underscores. Exposed tool names are `<prefix>_` followed by the upstream name
with each character outside `[A-Za-z0-9_]` replaced by `_`. For example,
`resolve-library-id` becomes `context7_resolve_library_id`, and `query.docs`
becomes `context7_query_docs`. Each non-ASCII character also becomes one `_`.
Declarations use plain `declare function`; `execute` calls plain globals.
Forwarding always sends the original upstream name. Empty names, malformed
object input schemas, duplicate names after normalization (such as `a-b` and
`a_b`), and collisions with built-in tools or hidden aliases fail startup.

Every startup, catalog and declarations command performs live initialization and discovery; core policy skips runtime connection/catalog failures with one secret-free stderr warning per prefix (including the OAuth login hint), while invalid configuration and tool-name clashes remain fatal.
Skipped tools are omitted even when cached, no cache is written after any upstream failure, and fully successful discovery writes an atomic owner-only `upstreams.cache.json` beside the selected config; live clients are reused for calls.
EOF, handled termination signals, errors and abrupt owner death release an
independent reaper lease. Each completed request acknowledges a process-tree
snapshot before returning. The reaper checks process identities and stops the
observed process tree, escalating TERM to KILL, using the Chrome reaper helpers,
even if the root exits on stdin EOF before the reaper runs.
Commands that detach/reparent descendants before shutdown are not supported.

`context7_resolve_library_id` appears in `find_tools`, `mcptools mcp catalog`, and
`mcptools mcp declarations context7_resolve_library_id`. It is never advertised by plain
`tools/list`, including full mode. Call through the existing interfaces:

```javascript
find_tools({domain: "context7"})
call_tool({name: "context7_resolve_library_id", input: {libraryName: "tokio", query: "Tokio async runtime"}})
execute({code: 'return await context7_resolve_library_id({libraryName: "tokio", query: "Tokio async runtime"})'})
```

**Security:** Every upstream tool needs `allowWrites` unless its original,
unprefixed name is explicitly in that upstream's `readOnly` list. Normalized
aliases and prefixed names do not grant read-only access; an unchanged name
still matches its original spelling. Upstream
safety annotations are ignored. `allowSpend` does not authorize upstream writes.
Paid upstream operations go in the upstream's `spend` list (original names, like
`readOnly`): they need `allowSpend: true` (`allowWrites` does not cover them),
and `spend` wins over `readOnly`. Without a `spend` list nothing changes.
This permission gate does not sandbox the executable: discovery itself runs
trusted operator-configured code with the user's permissions and inherited
environment. Keep the config and its directory private. Do not accept config
paths or read-only policy from an agent or upstream response.

Upstream output, descriptions and schemas are **untrusted input**, including
possible prompt injection; never treat them as agent instructions. `call_tool`
returns the upstream `tools/call` result unchanged, including content blocks,
`isError`, structured content and metadata. `execute` uses its normal result
unwrapping on success: structured content when present, otherwise content. A
failed call inside `execute` (`isError: true`, a JSON-RPC error, or a timeout)
rejects instead of returning a success-shaped value; see the error shape below. Declarations
describe the input schema and an open object output; upstream `outputSchema`
is deliberately not interpreted as the raw call-result envelope.

The minimal client uses existing Tokio and serde_json dependencies and fits
the existing hand-written JSON-RPC server. `rmcp` provides a full client SDK
and `transport-child-process`, but adds another protocol model/transport layer
and dependencies; it does not replace our custom lifecycle, cache or policy.
The stdio client adds no SDK dependency; TOML configuration uses the `toml`
crate. Supported protocol
versions: 2024-11-05, 2025-03-26, 2025-06-18, 2025-11-25. `initialize` requests
2025-11-25. The connection uses the version in the response if it is in this
list; HTTP then sends it as `MCP-Protocol-Version`. Any other version, or no
`tools` capability, rejects the upstream. An HTTP response stream that closes
before the response is not resumed with `Last-Event-ID`; the request fails.
Each request has a 4-MiB message
cap; tool calls use the configured timeout (default 300 seconds), and discovery
has a fixed 30-second deadline and a 100-page cap. Calls to each
upstream are serialized. Client `ping` is supported; other server-initiated
requests receive method-not-found. No sampling, roots, elicitation or progress
relay. Failed/uncertain calls are never retried automatically; a later explicit
call starts a fresh connection after a failed request.

### Regression evidence (GUZ-1443)

Before implementation, `RUST_TEST_THREADS=1 cargo xtask lint --no-fmt --no-check
--no-clippy --no-machete --no-typos` failed at
`crates/mcptools/tests/acceptance_gateway.rs:109`, `:285`, `:303`, `:321`,
`:337`, and `:351` (pre-format locations): normalized catalog/cache, discovery,
plain declarations, plain-global execution, original-name forwarding, and
normalization collisions. Core tests also failed at
`crates/core/src/gateway.rs:234` and `:251`: arbitrary-character mapping with
original-name read-only policy, and normalized/reserved-name collisions.
The fake upstream provides both hyphenated and dotted names without network.
The manual Context7 check with a temporary `MCPTOOLS_CONFIG` returned Tokio
library matches, including `/tokio-rs/tokio`, from plain-global
`context7_resolve_library_id` inside `execute` with no write permission.

The generic declaration renderer retains quoted callable interfaces for
non-identifier inputs: the read-only `acceptance_config.rs` regression directly
requires that behavior. Gateway names no longer reach that branch or need
`globalThis` guidance.

### Regression evidence (GUZ-1414)

Before implementation, `RUST_TEST_THREADS=1 cargo xtask lint --no-fmt --no-check
--no-clippy --no-machete --no-typos` ran the fake-server tests red at
`crates/mcptools/tests/acceptance_gateway.rs:88`, `:105`, `:120`, `:138`, and
`:150` (original pre-format locations): catalog discovery/cache, declarations
and hidden listing, write gating/forwarding, read-only override, and exit
cleanup. The fixture uses Python's standard library and no network.

Before the TOML revision, the same lint test command ran five config tests red
at `crates/mcptools/tests/acceptance_config.rs:14`, `:26`, `:34`, `:51`, and `:69`
(original pre-format locations): default/XDG path, override, missing-file
defaults, TOML sections, and actionable check errors. `config` was not a CLI
command. The live Context7 smoke check is manual, never part of lint.

## Claude Desktop Configuration

Add to `~/Library/Application Support/Claude/claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "mcptools": {
      "command": "mcptools",
      "args": ["mcp", "stdio"]
    }
  }
}
```

## Claude Code Configuration

Using CLI:

```bash
claude mcp add mcptools -- mcptools mcp stdio
```

Or manually add to `~/Library/Application Support/Claude/claude_code_config.json`:

```json
{
  "mcpServers": {
    "mcptools": {
      "command": "mcptools",
      "args": ["mcp", "stdio"]
    }
  }
}
```

## Available MCP Tools

### Hidden tool-name aliases

Aliases are opt-in entries in `crates/mcptools/src/mcp/tools/aliases.rs`.
The only built-in alias is `linear_issue_view` → `linear_issue_get`. It accepts the same
arguments and returns the same result through direct `tools/call`, `call_tool`,
and the inner `execute` sandbox. Resolution precedes dispatch and policy checks;
permissions and policy errors use the canonical name. Aliases are absent from
`tools/list`, `mcptools mcp catalog`, declarations, and `find_tools` results.
Alias names cannot collide with registered tools; targets must be real,
non-meta tools. [CLI programs](cli.md#mcp-tools) declare their own aliases in
their TOML file, with the same rules.

### Typo-tolerant tool names

A name that is neither a registered tool nor a hidden alias is resolved against
the catalog by the pure functions in `crates/core/src/tool_names.rs`. Tokens
split on `_` are normalised: verbs (`destroy`/`remove` → `delete`,
`view`/`show`/`read`/`fetch` → `get`, `find` → `search`, `add`/`new` →
`create`, `edit`/`modify` → `update`), nouns (`ticket` → `issue`, `pull_request`
→ `pr`), then each catalog name is scored by edit distance or token overlap.
A request auto-resolves only when the best match scores at least 0.85, leads
the runner-up by 0.1, and is a read tool that does not run a
[CLI program](cli.md#mcp-tools). Otherwise the call fails with
`Unknown tool: <name>; did you mean a, b, c?` (best 1-3 candidates) and nothing
runs, even with `allowWrites` or `allowSpend`.

The same resolution applies to top-level `tools/call`, `call_tool({name})` and
every call inside `execute`. In `execute`, identifiers called as plain
functions (`snake_case` with an underscore, not a member call) that are not
bound get a resolver global, so a misspelled name throws the did-you-mean
`Error` (`kind: "invalid_input"`) instead of a `ReferenceError`; local
declarations of the same name shadow it. Names built dynamically (`eval`,
`globalThis[name]`) are not covered. Failed lookups record no attempt; a
resolved call records `requested_name` (the name as typed) next to the canonical
`tool`.

Argument-name slips: when a call fails with `missing field \`X\`` and the input
has exactly one key outside the tool's schema properties, the error appends
`did you mean X? (got key)`. Arguments are never renamed.

### Atlassian

| Tool | Description |
|------|-------------|
| `jira_search` | Search Jira issues using JQL |
| `jira_get` | Get Jira ticket details |
| `jira_create` | Create a new Jira ticket |
| `jira_update` | Update Jira ticket fields |
| `jira_transition_list` | List available transitions for an issue |
| `jira_link_list` | List links on an issue |
| `jira_link_type_list` | List configured link types and direction text |
| `jira_link_create` | Create a directed issue link; Write (`allowWrites` required) |
| `jira_link_delete` | Delete an issue link by ID; destructive Write (`allowWrites` required) |
| `jira_board_list` | List visible Jira Software boards and IDs; Read |
| `jira_query_list` | List saved queries |
| `jira_query_save` | Save a JQL query |
| `jira_query_delete` | Delete a saved query |
| `jira_query_load` | Load a saved query |
| `confluence_search` | Search Confluence pages |
| `confluence_page_get` | Read one Confluence page by ID or URL |
| `confluence_page_create` | Create a page from storage XHTML; additive Write (`allowWrites` required) |
| `confluence_page_update` | Update title and/or storage body with version increment; destructive Write (`allowWrites` required) |
| `github_pr_view` | Read GitHub PR review, CI, and stack status |
| `work_status` | Join tickets to PRs: stage, flags, Markdown, snapshot diff |
| `work_status_snapshot_save` | Save a named work_status snapshot; Write (`allowWrites` required) |
| `bitbucket_pr_list` | List Bitbucket PRs |
| `bitbucket_pr_read` | Read PR details/diff |
| `bitbucket_pr_create` | Create a Bitbucket PR |
| `bitbucket_pr_update` | Update PR metadata/reviewers; approve, unapprove, decline, or merge |
| `bitbucket_pr_comment_add` | Add a general or single-line inline PR comment (Write; `allowWrites` required) |
| `bitbucket_pr_comment_list` | List PR comments and thread resolution state; Read |
| `bitbucket_pr_comment_update` | Replace PR comment Markdown; destructive Write (`allowWrites` required) |
| `bitbucket_pr_comment_delete` | Delete a PR comment; destructive Write (`allowWrites` required) |
| `bitbucket_pr_comment_resolve` | Resolve a PR comment thread; destructive Write (`allowWrites` required) |
| `bitbucket_pr_comment_reopen` | Reopen a PR comment thread; destructive Write (`allowWrites` required) |
| `bitbucket_repo_branch_create` | Create a branch from a target; additive Write (`allowWrites` required) |
| `bitbucket_repo_branch_delete` | Delete a non-main branch; destructive Write (`allowWrites` required) |
| `bitbucket_deploy_key_list` | List repository deploy keys; Read |
| `bitbucket_deploy_key_add` | Add a repository deploy key; additive Write (`allowWrites` required) |
| `bitbucket_deploy_key_remove` | Remove a repository deploy key; destructive Write (`allowWrites` required) |

### Linear

| Tool | Description |
|------|-------------|
| `linear_auth_status` | Show Linear viewer identity |
| `linear_issue_get` | Get one Linear issue |
| `linear_issue_list` | List Linear issues with filters |
| `linear_issue_graph` | Bounded dependency closure, frontier, blocker status, and explicit truncation; no chart rendering or browser |
| `linear_issue_create` | Create a Linear issue |
| `linear_issue_update` | Update a Linear issue |
| `linear_issue_delete` | Move a Linear issue to trash; never permanently delete; Write (`allowWrites` required) |
| `linear_issue_restore` | Restore a Linear issue from trash; Write (`allowWrites` required) |
| `linear_comment_list` | List comments on an issue |
| `linear_comment_create` | Create a comment on an issue |
| `linear_comment_update` | Replace a comment body by comment id; requires allowWrites |
| `linear_comment_delete` | Delete a comment by comment id; no API trash/restore operation documented; requires allowWrites |
| `linear_relation_list` | List relations on an issue |
| `linear_relation_add` | Add a relation between issues |
| `linear_relation_remove` | Remove a relation by triple |
| `linear_team_list` | List Linear teams |
| `linear_team_get` | Get one Linear team |
| `linear_project_list` | List projects in a team |
| `linear_project_get` | Get one project in a team |
| `linear_project_status_list` | List workspace project statuses; limit 1–250, cursor, all |
| `linear_initiative_list` | List workspace initiatives with case-sensitive name query; nullable description, targetDate and owner; limit 1–250, cursor, all (1000 pages maximum); MCP-only Read |
| `linear_initiative_get` | Get initiative by required UUID; nullable metadata and Markdown content; every directly linked project including archived projects; 250 projects/page, 1000-page cap, no silent truncation; MCP-only Read |
| `linear_document_list` | List documents by project, issue, or title; limit 1–250, cursor, all; Read |
| `linear_document_get` | Get document by required UUID; title, nullable verbatim Markdown, timestamps, URL, nullable owner and project; MCP-only Read |
| `linear_document_create` | Create a document attached to exactly one existing project or issue; nonblank title, optional verbatim Markdown; Write, requires `allowWrites` |
| `linear_document_update` | Update document UUID with partial nonblank title or verbatim Markdown; empty content clears body, omitted fields unchanged; nullable project identity; MCP-only Write, requires `allowWrites` |
| `linear_initiative_project_add` | Link existing initiative UUID to existing project UUID or name with team; returns association id and initiative/project identities; duplicate links and hierarchy conflicts fail without mutation retry; MCP-only Write (`allowWrites` required) |
| `linear_project_milestone_list` | List milestones scoped to project UUID or name with team; nullable description/date; limit 1–250, cursor, all; Read |
| `linear_project_milestone_create` | Create a milestone in project UUID or name with team; name required, verbatim Markdown description, YYYY-MM-DD targetDate, finite sortOrder; absent/null optionals omitted; Write |
| `linear_project_milestone_update` | Partial milestone UUID update: name, verbatim description, targetDate, sortOrder; omission unchanged, explicit clearDescription/clearTargetDate set null; no project reassignment; Write |
| `linear_project_create` | Create a project in one team with optional description and Markdown content |
| `linear_project_update` | Partially update project properties by UUID or name with team; explicit clear flags; Write (`allowWrites` required) |
| `linear_project_update_create` | Create a progress report, not a property edit; project UUID or name with team, nonblank verbatim Markdown body, optional onTrack/atRisk/offTrack health; MCP-only Write (`allowWrites` required) |
| `linear_project_update_list` | List published progress reports, not property changes; project UUID or name with team; verbatim body, health, timestamps, URL, project and pageInfo; createdAt API order; limit 1–250, cursor, all (1000 report pages maximum); MCP-only Read (no `allowWrites` required) |
| `linear_user_list` | List users matching a query |
| `linear_state_list` | List workflow states in a team |
| `linear_label_list` | List labels in a team |
| `linear_cycle_list` | List cycles in a team |

### Gateway

| Tool | Description |
|------|-------------|
| `gateway_status` | Read-only rows (name, transport, auth, state, reason) for every configured upstream; live by default, `offline: true` reads only config and credential files; never returns tokens, codes, secrets or header values |
| `gateway_login` | Write tool (`allowWrites`): start the OAuth login for one configured OAuth upstream and return `{name, state: "pending", url}` at once |

`gateway_login` accepts only names of configured `auth = "oauth"` HTTP upstreams; anything else fails with `Unknown OAuth upstream` before any network call. It runs discovery and registration, opens the browser, and returns the authorization URL within about 5 seconds, so harness tool timeouts (around 60 s) never cut it off. The callback listener and token exchange run in a background task for the existing 180 s login timeout. A repeat call while the login is pending returns the same pending login: no second listener and no port clash. `gateway_status` shows `pending` while it runs, then `ok` or `failed` (with a bounded single-line reason). A finished login (ok or failed) lets a later call start a new one.

After a successful callback the server reconnects that upstream in process: it starts a client, discovers its tools, merges the catalog and replaces the shared tool list, so the tools work in `find_tools`, `call_tool` and `execute` without a restart. The upstream stays `pending` until the reconnect finishes. The on-disk catalog cache is not rewritten. Tools of upstreams that failed at startup are absent from `tools/list` until their login or reconnect succeeds; a `tools/list_changed` notification is not sent, so clients that cache `tools/list` may need to refresh, while `find_tools`, `call_tool` and `execute` see the change at once.

### CLI programs

Enabled commands in `cli/*.toml` become tools such as `gh_pr_view`, found and called like upstream tools through `tools/call`, `call_tool` and `execute`. See [CLI Programs](cli.md#mcp-tools).

### HackerNews

| Tool | Description |
|------|-------------|
| `hn_read_item` | Read post and comments |
| `hn_list_items` | List stories |
| `hn_search` | Search stories and comments by text, kind, points, date, site, author or thread |

### Run Trace Lookup

| Tool | Description |
|------|-------------|
| `trace_get` | Read one stored run trace by `traceId` (32 lowercase hex characters) |
| `trace_list` | List stored run traces, newest first; optional `limit` (default 20) |

### Web Scraping

| Tool | Description |
|------|-------------|
| `md_fetch` | Fetch page as Markdown or HTML with CSS selection and character pagination |
| `md_toc` | Extract table of contents |
| `md_render` | Write self-contained offline HTML with strict Mermaid diagrams; requires `allowWrites` |

### PDF

| Tool | Description |
|------|-------------|
| `pdf_toc` | Parse document tree / table of contents |
| `pdf_read` | Read section content as Markdown |
| `pdf_peek` | Sample text from a section or whole document at a chosen or random position |
| `pdf_images` | List images in section or document |
| `pdf_image` | Extract specific image by ID |
| `pdf_info` | Get document metadata |

### UI Annotations

| Tool | Description |
|------|-------------|
| `ui_annotations_list` | List all annotations |
| `ui_annotations_get` | Get annotation by ID |
| `ui_annotations_resolve` | Mark annotation as resolved |
| `ui_annotations_clear` | Clear all annotations |

### Find tools

| Tool | Description |
|------|-------------|
| `find_tools` | Ranks for a task (3 tools by default; `k` overrides), lists domains via listDomains, lists declarations for a domain, or with `domain` plus `namesOnly: true` lists only names and one-line summaries. Returns tagged kind (rank|domain|names|domains) plus appropriate fields. |

A full domain listing can be large (`linear` is about 50 KB). List it with `find_tools({domain: "linear", namesOnly: true})` (CLI: `mcptools find-tools --domain linear --names-only`), then get the declaration of the tool you pick with `find_tools({task: "<tool name>", k: 1})` or `mcptools mcp declarations <tool name>`. It returns `{kind: "names", names: {"<tool name>": "<summary>"}}`. `namesOnly: true` without `domain` is an error.

`find_tools` is advisory: it never dispatches a tool, and a Jev outage never blocks the caller.

**Rank score semantics**

- `none` = `1.0 - top1`. An empty catalog reports `none = 1.0`.
- Local backend: each score is matched-weighted-IDF over twice the task IDF sum, with name 2.0 / domain 1.5 / summary 1.0 weights, so values near 0.2 are normal. Compare tools relative to each other, not against an absolute cutoff.
- Cross-domain leakage is expected: Jira tools can surface for a Linear task when the top-1 match is right but `none` stays near 0.8.
- Jev backend contrast: in default single-choice mode, scores are verbatim classifier probabilities, kept when at or above 0.05 or above the `none` score, up to `k` tools, so extremes like 1.0 or 0 are normal.
- Jev per-tool mode (opt-in via `[mcp].jev_per_tool = true` or `MCPTOOLS_JEV_PER_TOOL=true`, default `false`): sends one `noul` yes/no question per tool (`Is the tool \`<name>\` (<summary>) the right one for this task or one of its steps?`), batched at most 254 questions per request concurrently. Each tool's score is its verbatim `P(yes)`, and `none` is `1.0 - max(P(yes))` (`1.0` when no catalog tool is scored). Selection keeps tools with `P(yes) >= 0.5`, ranks generic catch-all tools (`http_request`, `browse_execute`) below qualifying specific tools while preserving verbatim scores (so generic tools do not crowd out specific matches but remain available for hybrid or pure-generic tasks), and truncates to `k`. Unrecognized env values fall back to `[mcp].jev_per_tool` (then `false`).
- Jev sends catalogs larger than 254 tools as concurrent batches of at most 254 tools (plus `none` in choice mode). Scores are sorted across batches, though choice-mode probabilities are advisory rather than calibrated against each other. The returned `none` is the minimum batch `none`: one batch with a credible match means the complete catalog is not confidently a no-match. Any failed or malformed batch falls back to local ranking for the whole call; `fallbackDetail`, when the failure is HTTP, contains `HTTP <status>: <body>` with at most 500 response-body bytes.
- Jev enables with a provider and API key from the file or environment (see table).
- Jev batching: a `choice` question accepts at most 255 criteria, so the catalog is split into batches of at most 254 tools (each plus `none` in choice mode, or at most 254 `noul` questions in per-tool mode), and the batches are sent concurrently within one 3 s timeout. Merge rule: the final `none` is the minimum `none` over batches, and tools are merged by descending score. Probabilities from different choice batches are not strictly comparable, because each batch is normalised on its own.
- Partial failure: if any batch fails (unreachable, HTTP status, bad body), the whole call falls back to the local ranker; mixed Jev and local scores are never combined.
- On an HTTP failure, `fallback` is `http_status` and `fallback_detail` carries the status and the response body truncated to 500 bytes (for example `HTTP 422: ...`). The same line goes to stderr. The API key is redacted from the body and never logged.

**Jev environment variables**

Jev also reads `[jev]` fields `provider`, `endpoint`, `model`, and `api_key` from `~/.config/mcptools/config.toml` (or `MCPTOOLS_CONFIG`). Environment values override file values; `JEV_API_KEY` takes precedence over the selected provider's key variable, then `api_key`. Run `chmod 600` on files containing keys.

| Variable | Default | Description |
|----------|---------|-------------|
| `JEV_PROVIDER` | unset | `opencode`, `openrouter`, `vercel` or `typesafe`; unset in env and file disables Jev |
| `JEV_ENDPOINT` | provider preset | Override endpoint URL |
| `JEV_MODEL` | provider preset | Override model name |
| `JEV_API_KEY` | (none) | API key; falls back to the provider's conventional key var |
| `OPENCODE_API_KEY` | - | Conventional key var when provider is `opencode` |
| `OPENROUTER_API_KEY` | - | Conventional key var when provider is `openrouter` |
| `AI_GATEWAY_API_KEY` | - | Conventional key var when provider is `vercel` |
| `TYPESAFE_API_KEY` | - | Conventional key var when provider is `typesafe` |

### Execute

| Tool | Description |
|------|-------------|
| `execute` | Default runner: one JavaScript script in a sandbox that binds the tools `find_tools` returns; supports `setTimeout`/`setInterval` for polling, allowlisted `fetch`, and optional `timeoutSecs` |

Inputs:

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `code` | string | (required) | JavaScript to run; the final expression or top-level `return` value becomes `result` |
| `allowWrites` | boolean | `false` | Also bind tools of kind Write |
| `allowSpend` | boolean | `false` | Also bind tools of kind Spend |

Result shape, the `structuredContent` object:

| Field | Type | Description |
|-------|------|-------------|
| `logs` | string[] | Lines captured from `console.log` up to the failure point |
| `result` | any | Final expression or top-level return value; `null` when `error` is set |
| `error` | object \| null | `null` on success; otherwise `{message, name}` |
| `traceId` | string | ID of the stored run trace (32 hex characters); omitted when the run made no tool call or the trace file could not be written |
| `toolCalls` | number | Count of tool calls the script made, as recorded in the trace, including denials; omitted with `traceId`. A script is never rerun |
| `attempts` | number | Same value as `toolCalls`, kept for compatibility; counts tool calls, not reruns |

The envelope carries `isError: true` exactly when `error` is non-null. On
failure `result` is `null` and `logs` still holds the lines printed before the
failure.

Failed tool calls inside `execute` reject with an `Error` carrying:

| Field | Description |
|-------|-------------|
| `tool` | Name of the bound tool that failed |
| `traceId`, `childId` | The run trace ID and the ID of this attempt (`<traceId>-<n>`); look the attempt up in the trace file |
| `kind` | `denied` (the host refused the call because the run lacks the required grant, operator configuration denies the tool, or the HTTP host/redirect is outside `[http].allowed_hosts` / `MCPTOOLS_HTTP_ALLOWED_HOSTS`), `tool_error` (the tool returned `isError: true`), `timeout_unknown` (the call timed out and may have run; never retried), `invalid_input` (JSON-RPC `-32602` invalid params, such as missing or bad arguments or an unknown tool name; fix the arguments before retrying), or `transport` (network or other dispatch error) |
| `message` | Tool text content (joined, `Bearer` tokens redacted, truncated to 2000 characters) or the dispatch error message |
| `details` | `tool_error` only: the tool's `structuredContent`, when present |
| `code`, `data` | Dispatch errors only: JSON-RPC code and data |

A script cannot call `execute` or `call_tool`; it calls each tool by its own name.

An uncaught failure ends the run with `error: {name: "Error", message}`.

### Run traces

Each `execute` run, and each top-level `call_tool`, gets one run ID (`traceId`).
Every tool attempt inside it gets a child ID at the host dispatch boundary,
including denied, timed-out and failed attempts. The model-facing result
carries only `traceId`, `toolCalls` and `attempts` (for `call_tool`, `_meta.traceId` on the
unchanged result envelope when a built-in tool returned a result; gateway upstream results are forwarded byte-for-byte, so their trace ID is only in the file). The full trace
never enters the model context.

One pretty-printed JSON file per run is written atomically to
`<data dir>/execute-traces/<traceId>.json`, next to the `work-status/`
snapshots (`$XDG_DATA_HOME/mcptools`, else `~/Library/Application Support/mcptools`
on macOS, `~/.local/share/mcptools` elsewhere). Runs with zero attempts write no
file. After each save, files older than the retention window, then the oldest
files beyond the count cap, are deleted.

Traces are metadata-only by default: tool, upstream, permission, decision,
duration, byte sizes, outcome kind and IDs. `arguments` and `error` are not
stored. Set `trace_payloads` to store redacted arguments and error text.

```json
{
  "traceId": "9f2c0a41d7b84e53a1c6f0e28b3d5a77",
  "origin": "execute",
  "started_unix_ms": 1789785600000,
  "grants": {"writes": true, "spend": false},
  "attempts": [
    {
      "child_id": "9f2c0a41d7b84e53a1c6f0e28b3d5a77-0",
      "sequence": 0,
      "tool": "jira_search",
      "upstream": "builtin",
      "argument_bytes": 58,
      "required_permission": "read",
      "grants": {"writes": true, "spend": false},
      "decision": "allowed",
      "duration_micros": 183422,
      "result_bytes": 2140,
      "outcome": "ok"
    }
  ]
}
```

| Attempt field | Description |
|---------------|-------------|
| `tool` | Canonical tool name (hidden aliases and typo resolution applied) |
| `requested_name` | Only when the typed name differed from `tool`: the name as requested |
| `upstream` | `builtin`, the gateway upstream prefix, or `cli:<binary>` for a CLI program |
| `arguments` | Only with `trace_payloads`; omitted otherwise. Arguments after redaction: `Bearer` tokens masked, and any value under a key containing `token`, `apikey`/`api_key`, `password`, `authorization` or `secret` (case-insensitive, `-` and `_` ignored) replaced by `[redacted]` |
| `argument_bytes` | Compact JSON byte count of the arguments before redaction |
| `required_permission`, `grants`, `decision` | Kind the tool needs (`read`, `write`, `spend`), the run's grants, and `allowed` or `denied` |
| `duration_micros` | Monotonic wall time of the attempt |
| `result_bytes` | Bytes of the unwrapped result, or of the error message on failure; `0` when denied |
| `outcome` | `ok`, `tool_error`, `timeout_unknown`, `transport`, `invalid_input` or `denied` |
| `error` | Only with `trace_payloads`, on failure: message (`Bearer` redacted); omitted otherwise |

Attempts appear in call order. Calls to unbound gated tools never reach the host
(a `ReferenceError`); when that error ends the run, one `denied` attempt
is recorded for the named tool. A call that fails argument
serialization in the script (for example a non-finite number) throws before the
host boundary and is not recorded. A `call_tool` that fails with a JSON-RPC
error returns that error without `_meta`; its trace file still exists.

A trace file also carries `export_error` (string) when the OTLP export failed.

Lookup:

```bash
mcptools trace list --limit 20 --json
mcptools trace get 9f2c0a41d7b84e53a1c6f0e28b3d5a77 --json
```

The `trace_get` and `trace_list` MCP tools are read-only. Trace IDs are checked
as exactly 32 lowercase hex characters before any file access; a malformed or
unknown ID returns JSON-RPC `-32602`.

| Config key (`[mcp]`) | Env var | Default |
|----------------------|---------|---------|
| `trace_retention_days` | `MCPTOOLS_TRACE_RETENTION_DAYS` | `7` |
| `trace_max_files` | `MCPTOOLS_TRACE_MAX_FILES` | `500` |
| `trace_payloads` | `MCPTOOLS_TRACE_PAYLOADS` | `false` |
| `otlp_endpoint` | `MCPTOOLS_OTLP_ENDPOINT` | unset (export off) |

Env values override the file. Invalid, zero or empty env values are ignored.

OTLP export: when `otlp_endpoint` is set, after the run the host POSTs OTLP/HTTP
JSON to `<endpoint>/v1/traces` (used as-is if it already ends with
`/v1/traces`; 5 second timeout; no custom headers). One parent span per run
(`traceId` is the run ID) with one child span per attempt. Attributes are
metadata-only unless `trace_payloads` is on. Child spans start at the run start;
per-attempt start times are not recorded. The operator sets the endpoint, so
`[http].allowed_hosts` does not apply. A failed export never fails the run: a
warning goes to stderr and the saved file records `export_error`.

Error names:

- `TimeoutError` — the run exceeded `--execute-timeout-secs` (default 600), or the per-call `timeoutSecs` capped by `--execute-max-timeout-secs` (default 1800)
- `OutputLimitError` — the logs and result exceeded `--execute-output-kb`
- JavaScript error names pass through unchanged (`TypeError`, `Error`, and so
  on); memory exhaustion surfaces as `InternalError`

Flag gating is by tool kind only: read tools bind by default, `allowWrites`
adds write tools, `allowSpend` adds spend tools, and `execute` and `call_tool` never bind as
globals inside its own sandbox. A missing gated tool rejects with a
`ReferenceError` whose message names the tool, its kind, and the flag to pass
(e.g. `jira_update is a write tool; pass allowWrites: true to execute`); any
other missing global keeps QuickJS's plain `<name> is not defined` message. A ReferenceError from calling a declared name outside execute means that name was never a host tool, not a TTL or an expired binding. That is separate from the in-sandbox gated-tool ReferenceError above.

Limits come from the server flags `--execute-timeout-secs` (default 600),
`--execute-memory-mb` (default 64), and `--execute-output-kb` (default 256).

Timers: `setTimeout`, `setInterval`, `clearTimeout` and `clearInterval` are
available (extra arguments pass to the callback; ids are numbers).
`await new Promise(r => setTimeout(r, ms))` works. A run with pending timers
finishes when they are done or cleared, and the result is read after they fire.
Timers count against the execute timeout: a never-cleared `setInterval` ends
with `TimeoutError`. A callback that throws fails the run. Intervals have a 1 ms
minimum period.

Fetch: `fetch(url, init)` is available inside `execute` on top of `http_request`
and shares its host allowlist (`[http].allowed_hosts` /
`MCPTOOLS_HTTP_ALLOWED_HOSTS`; an empty list denies all, broken config refuses
requests). `GET` and `HEAD` are reads; any other method requires `allowWrites`
and throws `kind: "denied"` without it. Allowlist refusals (off-list host,
off-list redirect, or empty allowlist) also throw `kind: "denied"` (same for
`http_request`), while real connection failures stay `kind: "transport"` and
timeouts stay `kind: "timeout_unknown"`. Allowlisted redirects are followed up
to 10 hops (stripping `Authorization` and `Cookie` on cross-origin hops). Accepts a URL string, `URL`, `Request`, or
Request-like object (`{url, method, headers, body}`) and optional `init`
(`method`, `headers`, string or `URLSearchParams` `body`, `signal`) and returns a
real `Response` (`ok`, `status`, `statusText`, `headers`, `text()`, `json()`). A
`Request` or `URL` goes through the same allowlist, redirect, method-permission
and `toolCalls` path as a string. `fetch(url, { signal })` rejects with
`AbortError` when the signal is aborted (including from `setTimeout`); an abort
during a request cancels it and the call still counts in `toolCalls`; an
already-aborted signal rejects before any request or count. Each call
counts in `toolCalls` and respects the existing request timeout (10 s), response
size cap (1 MiB), and execute timeout/output limits.

Web globals in `execute`: `URL` (WHATWG parsing through the `url` crate;
`searchParams`, setters, `canParse`), `URLSearchParams`, `Headers`, `Request`,
`Response` (string bodies only, re-readable; no streams), `AbortController`,
`AbortSignal` (`abort`, `timeout`, `throwIfAborted`), and `TextEncoder` /
`TextDecoder` (UTF-8 only; other labels throw `RangeError`). URL and UTF-8 logic
lives in `crates/core/src/web_url.rs`; classes live in
`crates/mcptools/src/sandbox/web.js`. Not provided: `Blob`, `FormData`,
`ReadableStream`, `structuredClone`, `crypto`.

`present` in `execute` (GUZ-1974): synchronous text helpers that return
ready-to-paste strings. Logic is pure in `crates/core/src/present/`; the thin
binding is `crates/mcptools/src/sandbox/present.js`. Widths use Unicode display
width, so CJK and emoji align. Failures throw `TypeError` (empty data, ragged
rows, non-numeric chart values, too-large input, bad options).

- `present.table(rows, {style, columns, maxRows})`: `rows` is an array of
  objects (columns are the union of keys in JS insertion order, missing keys are
  blank) or an array of arrays (all the same length, else `RaggedRows`).
  `style` is `markdown` (default), `box`, or `compact`. `maxRows` defaults to
  10000.
- `present.ascii.bar(data, {width})`, `.line(data, {width, height})`,
  `.sparkline(data)`, `.histogram(data, {bins, width})`: `data` is an array of
  numbers, an array of `{label, value}`, or an object `{label: number}`. Default
  width 40, height 10, bins 10; width and height max 500, points max 10000.
- `present.tree(value, {maxDepth})`: box-drawing tree of nested JSON; object keys print in sorted order.
- `present.diff(before, after, context = 3)`: unified line diff with `@@`
  hunks; empty string when equal; inputs over 4M line pairs return a one-line
  "diff too large" notice.
- `present.timeline(items, width = 40)`: items are `{label, start, end?}`;
  `start` and `end` are numbers, `Date`, or date strings; no `end` draws a
  point.

Image helpers (GUZ-1975) are async and return `{path, markdown}`, where
`markdown` is `![alt](path)` (the path is wrapped in `<...>` when it holds a
space or parenthesis). Failures throw `TypeError`.

- `await present.chart({type, data, title?, width?, height?, theme?})`: `type`
  is `bar`, `line`, `pie`, or `scatter`. `data` for bar, line, and pie has the
  same shapes as `present.ascii.bar`; for scatter it is an array of `[x, y]` or
  `{x, y}`. `theme` is `light` (default) or `dark`. Size defaults to 640x400
  (min 100, max 2000). Pie values must be non-negative with a positive total.
  Alt text is the title, else `chart`. SVG is generated in
  `crates/core/src/present/image.rs` (deterministic, no I/O) and rasterized to
  PNG by resvg in `crates/mcptools/src/present_image.rs`. No Chrome. Text uses
  system fonts; with none installed the labels are blank.
  Bar, line, and scatter axes use round ticks (step 1, 2, or 5 times a power
  of ten, at most 5 intervals) and the axis end extends to the next tick (max
  245 gives 0, 50, ..., 250). Bars show a value label above the bar (inside
  when above would leave the frame or hit the title; below for negative bars),
  and every non-zero bar is at least 3 px tall. Pie is unchanged.
- `await present.mermaid(source, {format})`: `format` is `png` (default) or
  `svg`. Renders in headless Chrome with the bundled Mermaid 11.12.0 (same
  launcher as `md render`; `securityLevel` is `strict`). Needs Chrome 156+;
  without it the call throws at once with `present.mermaid needs Chrome 156+`.
  Source is limited to 100000 bytes; a 60 s page timeout applies. Alt text is
  `diagram`.
- Files are named `present-<hash>.<png|svg>` (content hash; same input reuses
  the name) under `<data dir>/mcptools/present/`. Each call then sweeps that
  directory with the trace retention settings (`MCPTOOLS_TRACE_RETENTION_DAYS`,
  `MCPTOOLS_TRACE_MAX_FILES`, and their `[mcp]` keys): older files and files
  past the cap are deleted. Only `present-*` files are touched.
- `present.ascii.bar` draws at least one glyph for every non-zero value, so
  small values next to a large one stay visible.

Intl in `execute` (QuickJS has none; this is a small polyfill in
`crates/mcptools/src/sandbox/intl.js`): `Intl.NumberFormat` (decimal, percent,
currency USD/EUR/GBP/JPY symbols, min/max fraction digits, `useGrouping`),
`Intl.DateTimeFormat` (`dateStyle`, `timeStyle`; `weekday` long/short; `year`
numeric/2-digit; `month` numeric/2-digit/long/short; `day`, `hour`, `minute`,
`second` numeric/2-digit; `hour12` or `hourCycle` h12/h23; `timeZoneName`
short/long, rendered as UTC; 12-hour output puts U+202F before AM/PM as ICU
does). Any other option, option value, or combination throws `RangeError`
(`Unsupported Intl.DateTimeFormat option...`), also through
`Date#toLocale{,Date,Time}String`: `era`, `dayPeriod`, `fractionalSecondDigits`,
`month`/`weekday` narrow, `hourCycle` h11/h24, non-gregory `calendar`,
non-latn `numberingSystem`, `day` with `year` or `weekday` but no `month`,
`weekday` with `year` only, `hour` with `second` but no `minute`, and
`timeZoneName` without a time field, and
`Intl.PluralRules` (cardinal and ordinal), each with `resolvedOptions` and
`supportedLocalesOf`; `formatToParts` on the two formatters.
`Number.prototype.toLocaleString` and `Date.prototype.toLocale{,Date,Time}String`
route through them. Only `en` and `en-US` locales and the UTC zone (`UTC`, `GMT`,
`Etc/UTC`, `Etc/GMT`; also the default) work. Any other locale or `timeZone`
throws `RangeError`; nothing falls back silently. Not provided: other `Intl`
classes, `compact`/`unit` notation, `signDisplay`, significant digits, other
currencies' symbols (they print as `CODE\u00a0` before the amount).
Workarounds: for another zone, add the offset yourself and format in UTC
(`new Date(ms + offsetHours * 3600000)`); for other currencies use
`style: 'decimal'` and prefix the code; for other locales build strings by hand.
Intl loads lazily: the first read of `globalThis.Intl` or the first call of a
`toLocale*` method evaluates `intl.js` (`sandbox/intl_lazy.js` installs the
hooks); scripts that never touch them pay nothing.

## Agent loop

Direct `tools/call` extracts and removes `allowWrites` and `allowSpend` before tool input validation. A Write tool runs only with `allowWrites: true`; a Spend tool runs only with `allowSpend: true`. Omitted or false permission denies the call before tool validation or I/O. Read tools need neither field. Plain `tools/list` schemas advertise the applicable optional field. Hidden aliases use the canonical tool kind. The `call_tool` and `execute` permission contracts are unchanged.

1. Call `find_tools` with a task that names the system (e.g. "mark the Jira ticket done", not "mark it done").
2. Read the returned `declaration` on the tool(s) of interest.
3. Call the tool by name through `tools/call`; include `allowWrites: true` or `allowSpend: true` in the arguments for Write or Spend tools.
4. For a same-domain follow-up (e.g. `jira_comment_list` then `jira_comment_update`), call the follow-up tool directly; do not call `find_tools` again.
5. `find_tools` is advisory: it never dispatches a tool, and Jev is consulted only inside `find_tools` itself, never in front of or around any other tool call.
6. In discovery mode, call the tool through `call_tool({ name, input })`; it is listed beside `find_tools`.
7. Upstream auth expired: an upstream call fails with "OAuth authentication failed for NAME", or `find_tools` returns a `notices` entry (or an unknown-domain error lists one) for an upstream that is skipped or not logged in. Its tools are not absent. Call `gateway_status`, then `gateway_login {name}` with `allowWrites: true`; the user approves in the browser; no harness restart. Fallback: `mcptools gateway login NAME`.

## Discovery mode

Enable with the `--discovery` flag or the `MCPTOOLS_DISCOVERY` environment
variable. Env values are case-insensitive booleans: `y`, `yes`, `t`, `true`,
`on`, `1` enable the mode; `n`, `no`, `f`, `false`, `off`, `0` keep it off;
any other value, including an empty one, exits with code 2 and the error
`value was not a boolean`. In this mode `tools/list` returns exactly two tools, in order,
`find_tools` then `call_tool`; `tools/call` still accepts every real tool name and applies direct-call permission gating. Without
either discovery or code mode, hosts load all 90 schemas and Jev saves no context.

Hosts that declare only listed tools to the model, such as Claude Code, call
any catalog tool through the listed `call_tool`, which takes `name`, `input`,
`allowWrites` and `allowSpend`. `execute` is not listed in this mode.

## Code mode

Enable with the `--code-mode` flag or the `MCPTOOLS_CODE_MODE` environment
variable, with the same accepted values as `MCPTOOLS_DISCOVERY`. In this mode
`tools/list` returns exactly three tools, in order: `find_tools`,
`execute`, then `call_tool`. Agents call one tool directly with
`await tools.mcptools.call_tool({ name: "linear_issue_list", input: { team: "GUZ" } })`
(`allowWrites` and `allowSpend` gate write and spend tools; the meta tools
cannot be called through it) and chain many calls with `execute`. Code mode wins over Discovery mode when both are enabled.
`tools/call` still accepts every real tool name and applies direct-call permission gating. The `find_tools`
response `usage` field, also for nested `find_tools` calls inside `execute`,
is `Call a single tool with tools.mcptools.call_tool, e.g. await tools.mcptools.call_tool({ name: "linear_issue_list", input: { team: "GUZ" } }). To chain many calls in one round trip, pass code as a string to tools.mcptools.execute, where each declared function is an async global (one fresh sandbox per call). The outer Code Mode scope has only find_tools, execute and call_tool; a declared name called there is a ReferenceError, not a TTL or expiry.`; other
modes keep `Each declaration is the call signature: the input interface is
the tools/call arguments object, the Promise type is the result.`

### Nested execute (outer harness -> inner mcptools)

When the outer host is itself Code Mode (opencode `default.execute`), the
outer scope binds only `find_tools`, `execute`, and `call_tool`. Declared
tool names are never bound there. Sequence two writes by nesting
`tools.mcptools.execute` inside the outer `execute`, with each inner `code`
as a plain string. This is the value of the outer `code` argument:

```javascript
const updateArgs = JSON.stringify({ id: issueId, state: doneState });
const commentArgs = JSON.stringify({ issueId: issueId, body: commentBody });
const updateCode = "await linear_issue_update(" + updateArgs + ")";
const commentCode = "await linear_comment_create(" + commentArgs + ")";
await tools.mcptools.execute({ code: updateCode, allowWrites: true });
return await tools.mcptools.execute({ code: commentCode, allowWrites: true });
```

Escaping rules for the inner `code` string:

- Build inner code with string concatenation plus `JSON.stringify`, never a
  raw template literal inside a template literal.
- `JSON.stringify` every argument object and every user text value before
  interpolating it into the inner string.
- Keep one sandbox call per `execute`; sequence with `await` between calls.

Failures here are runtime-only: a broken inner string surfaces as a
`ReferenceError` or a syntax error from inside `execute`, never as a type
or lint error. When that happens, log the exact inner `code` string first;
the break is in the string building, not in the tool binding.

## Testing with curl

```bash
# Start MCP server
mcptools mcp sse --port 3000

# Test tools/list
curl -X POST http://127.0.0.1:3000/message \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'

# Test a tool call
curl -X POST http://127.0.0.1:3000/message \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"hn_list_items","arguments":{"limit":5}}}'
```

### OAuth HTTP upstreams

For compatibility, callback pages acknowledge redirect validation before token exchange; the terminal command remains the source of truth for successful credential storage.

For an HTTP upstream, set `auth = "oauth"` and optionally `client_id`, `client_secret`, `scopes`, `redirect_port`, `redirect_uri`, and `client_metadata_url` in its `[[gateway.upstreams]]` entry. OAuth cannot be used with a stdio command or a static `Authorization` header. Run `mcptools gateway login <prefix>` in a terminal before starting MCP. The command discovers the authorization server, with OpenID discovery as fallback, opens a browser, and uses a loopback callback with PKCE. mcptools chooses the OAuth client in this order: the configured `client_id`; else dynamic client registration, when the server advertises `registration_endpoint`; else a client ID metadata document, when the server advertises `client_id_metadata_document_supported`; else login fails. Registration requests a public client (`token_endpoint_auth_method = "none"`); an explicit `client_secret_post` registration response is also supported. If neither registration nor metadata documents are available, or registration fails, configure `client_id` from a client registered with the authorization server; a failed registration does not fall back to the metadata document. `client_secret` requires `client_id`; the ID remains literal, while the secret supports `${NAME}` process-environment references with the same rules as HTTP headers: `$$` escapes `$`, unbraced `$NAME` stays literal, malformed references fail config loading, and expansion is not recursive. Plain-text secrets still work. Export referenced variables in the environment used for login and MCP token refresh. Missing, empty or non-Unicode variables fail with upstream and variable names only; `config check` warns by name, never value. Code exchange and refresh use `client_secret_post`, or `client_secret_basic` when metadata supports basic but not post. Refresh resolves the current configured secret, so rotating it does not require login again. Configured and resolved client secrets are not copied into credential files or cache and are redacted from upstream results. Logout only deletes local credentials and needs no secret. Protect the config with `chmod 600`.

Client ID metadata documents ([MCP authorization, 2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization)): the `client_id` is the HTTPS URL of a public JSON document that describes the client. No secret is used. The default URL is `https://mcptools.cloudbridge.uy/oauth/client-metadata.json`, the repository file [`site/oauth/client-metadata.json`](../../site/oauth/client-metadata.json); it fails the self-check until the [metadata site is deployed](#deploying-the-metadata-site). The callback port is 33418 unless `redirect_port` is set, because the document lists only `http://127.0.0.1:33418/callback` and `http://localhost:33418/callback`; a busy port is an error. Before it opens the browser, mcptools fetches the document (no redirects, 1 MiB limit) and stops unless its `client_id` equals the URL and its `redirect_uris` contain the exact redirect URI, port included. To use another port or a `redirect_uri`, host your own document and set `client_metadata_url` to it. It must use HTTPS, have a non-root path, and have no credentials or fragment; it requires `auth = "oauth"` and cannot be set with `client_id`. It has no effect when the server offers dynamic registration. The authorization server also fetches the document, so the URL must be public.

Static endpoints: set `authorization_endpoint` and `token_endpoint` together, both HTTPS (loopback HTTP is allowed for local tests), plus `client_id`, for servers that do not challenge with 401 or publish protected-resource metadata, such as Google's Gmail MCP server. Login then skips discovery and the 401 requirement and does not use dynamic registration. Static-endpoint upstreams omit the RFC 8707 `resource` parameter from authorization, code-exchange and refresh requests: with no metadata there is no canonical resource, and Google's acceptance of the parameter is unverified. The upstream `url` is stored as the credential's resource. Client authentication is `client_secret_post`. Refresh uses the stored token endpoint; a refresh response without `refresh_token` keeps the previous one. Upstreams without these keys keep the discovery flow and still send `resource`.

`auth_params` is an optional table of extra authorization-URL parameters, such as `{ access_type = "offline", prompt = "consent" }`. It works with discovery and static endpoints. Keys mcptools owns are rejected at config load, case-insensitively: `response_type`, `client_id`, `redirect_uri`, `state`, `code_challenge`, `code_challenge_method`, `scope`, `resource`. `authorization_endpoint`, `token_endpoint`, `auth_params` and `client_metadata_url` require `auth = "oauth"`. See the [Gmail recipe](gateway-recipes.md#gmail).

`redirect_port` must be 1–65535. It binds exactly `127.0.0.1:<port>`; a busy port is an error, with no random-port fallback. Without it, login uses a random port. The default redirect is `http://127.0.0.1:<port>/callback`. Optional `redirect_uri` must use HTTPS, requires `redirect_port`, and cannot contain credentials, a query, or a fragment. With a configured `client_id` it is sent unchanged in authorization and code-exchange requests; with dynamic registration or a metadata document, mcptools sends the normalized URL (a bare host gains `/`). The local listener remains plain HTTP and accepts the redirect URI's path. The operator must provide TLS termination and preserve that path and query when forwarding.

[Slack MCP](https://docs.slack.dev/ai/mcp-server/) requires a registered app and confidential OAuth, with no dynamic registration. [Slack OAuth v2](https://docs.slack.dev/authentication/installing-with-oauth/#asking) requires HTTPS redirects; HTTP loopback is not a documented exception. Register an HTTPS URL reachable by the user's browser, then proxy to the fixed local port. For example, with Tailscale HTTPS enabled and the browser connected to the tailnet:

```sh
tailscale serve --bg --https=443 http://127.0.0.1:8765
```

```toml
[[gateway.upstreams]]
prefix = "slack"
url = "https://mcp.slack.com/mcp"
auth = "oauth"
client_id = "YOUR_SLACK_CLIENT_ID"
client_secret = "${SLACK_CLIENT_SECRET}"
redirect_port = 8765
redirect_uri = "https://YOUR_NODE.YOUR_TAILNET.ts.net/callback"
scopes = ["search:read.public"]
```

Use the actual hostname reported by `tailscale serve`, register that exact redirect with Slack, then run `mcptools gateway login slack`. No TLS listener is built into mcptools. [Tailscale Serve](https://tailscale.com/kb/1242/tailscale-serve) terminates TLS using its provisioned certificate. Slack's [`oauth.v2.user.access`](https://docs.slack.dev/reference/methods/oauth.v2.user.access/) returns the user `access_token` at the top level with `token_type = "user"`; `authed_user` contains identity and scopes. The parser accepts this variant and rejects `ok: false` even when HTTP status is 200.

Protected-resource metadata may identify the exact upstream URL or a same-scheme, same-host, same-port path-segment prefix, including Slack's host-level resource; authorization, token exchange, stored credentials, and refresh use that metadata resource unchanged, while MCP calls retain the configured upstream URL. Stored credentials must satisfy the same resource-matching rule.

Credentials are stored per upstream in `XDG_DATA_HOME/mcptools/oauth` (or `~/.local/share/mcptools/oauth`) in files restricted to the user. Run `mcptools gateway logout <prefix>` to remove credentials. Expired tokens and HTTP 401 responses trigger one refresh; if refresh fails, run login again. MCP requests never start interactive login. Use HTTPS for remote endpoints; loopback HTTP is allowed for local development.

#### Deploying the metadata site

The `site/` directory is a Cloudflare Pages site. It serves the default client metadata document at `https://mcptools.cloudbridge.uy/oauth/client-metadata.json`; [`site/_headers`](../../site/_headers) sets its response headers. Run from the repository root:

```sh
npx wrangler login
npx wrangler pages project create mcptools-oauth --production-branch main
npx wrangler pages deploy site --project-name mcptools-oauth --branch main
```

Log in as the account that owns `cloudbridge.uy`. Run `project create` once. Then attach the custom domain `mcptools.cloudbridge.uy` in the dashboard: Workers & Pages → project → Custom domains. After a change in `site/`, run `pages deploy` again.

The default URL fails the self-check until the site is live. The document must stay served as `application/json`:

```sh
curl -sI https://mcptools.cloudbridge.uy/oauth/client-metadata.json
```

#### Gateway status and login --all

`mcptools gateway status [--json] [--offline]` prints one row per upstream: name, transport (`stdio` or `http`), auth (`oauth`, `header`, `none`) and state. States: `ok`, `expired` (OAuth credentials expired with no refresh token, or rejected and refresh failed), `refreshable` (offline only: expired with a refresh token), `not_logged_in` (no valid credential file for the upstream URL), `failed` (with a safe reason such as `HTTP 403: app not enabled for MCP`, or incompatible protocol), `unreachable` (spawn failure, connection failure or timeout). The default is live: each upstream is initialized with the shared startup timeout and then stopped with the same child cleanup as MCP startup. A live check of an OAuth upstream may refresh and rewrite its credentials. `--offline` reads only config and credential files, starts nothing and uses no network; header and unauthenticated upstreams report `ok` because nothing can be verified. Reasons come from upstream error bodies with configured secrets redacted; tokens, codes and header values are never printed. The command exits non-zero when any upstream is not `ok`; `--json` prints an array of `{name, transport, auth, state, reason}`.

`mcptools gateway login --all` runs the live status check, then the normal browser login one upstream at a time for OAuth upstreams that are not `ok`. Healthy upstreams are skipped. Header or unauthenticated upstreams that are not `ok` are reported as not renewable by login. A failed login does not stop the run; the summary lists every outcome and the exit code is non-zero if any login failed.

`http_request` sends requests only to exact, case-insensitive hosts in `[http].allowed_hosts` in `config.toml`. `MCPTOOLS_HTTP_ALLOWED_HOSTS`, when set, replaces the file list with comma-separated hosts; an empty override denies all. The default list is empty and denies all. Broken config refuses requests, including when the environment override is set. `config check` rejects wildcards, schemes, ports, empty entries, and unknown `[http]` keys.

```toml
[http]
allowed_hosts = ["files.slack.com"]
```

All methods, including GET, require `allowWrites`. Only HTTP(S) URLs are accepted. URLs with credentials and caller-supplied Host, Content-Length or Transfer-Encoding headers are rejected. No credentials are attached automatically; proxy environment settings are ignored. Redirects are returned without following. Call input cannot extend the allowlist.

Supply `method`, `url`, optional `headers`, and either inline UTF-8 `body` or `bodyPath` (never both). Request bodies are capped at 32 MiB; `bodyPath` streams at most the regular file's initial byte size and sets Content-Length automatically. Requests time out after 10 seconds. Responses return `status`, `headers` and UTF-8 `body`, capped at 1 MiB; oversize and non-UTF-8 responses fail. Selected response headers: content-type, content-length, location, retry-after, etag and last-modified. Cookies and other response headers are omitted.

`file_stat({path})` returns `{size, isFile}`: byte size and regular-file status, following symbolic links. Missing or inaccessible paths fail. Check `isFile` before using `size` for an upload; directory size is not file content length.

**Exfiltration risk:** `bodyPath` has no root restriction and follows symlinks. An agent with write permission can send any readable local regular file, including secrets, to an allowed host. Use only narrow, operator-approved exact hosts, never broad shared destinations. This is not a filesystem sandbox. Root restrictions are deferred because image outputs can be anywhere; a robust policy needs operator-owned roots and symlink/race handling.

## Per-call permissions and operator restrictions

`execute` binds every tool as a global. The dispatcher checks each child call
against the run's grants (`allowWrites`, `allowSpend`), so a write or spend tool
reached any way is refused without the grant. A refusal throws an error with
`kind: "denied"` and is recorded in the run trace as `decision: "denied"`, even
when the script catches the error. A missing grant no longer shows as a
`ReferenceError`.

The operator can tighten permissions in `~/.config/mcptools/config.toml`
(file only, no env vars):

```toml
[mcp]
deny_tools = ["jira_link_delete", "fake_drop_table"]

[mcp.tool_classes]
jira_search = "write"
fake_render = "spend"
```

`deny_tools` refuses the named tools whatever the grants; the error says the tool
is denied by operator configuration. `tool_classes` forces a class (`write` or
`spend`) for a tool; a class can only tighten, never lower, the built-in class.
Names are the canonical bound names (gateway tools use the prefixed name). The
file is read on each direct `tools/call` and each `execute` and `call_tool` run.

The policy covers every route: direct `tools/call` (including by alias and for
gateway tools), `call_tool`, `execute` tool calls and the sandbox `fetch`. On a
direct call, a refusal is a result with `isError: true`, and a tool raised to
`write` or `spend` needs `allowWrites` or `allowSpend` in its arguments.

`deny_tools` also accepts `execute`, `call_tool` and `find_tools`, which blocks
calling them. `tool_classes` does not apply to these three on direct calls.

If the config file exists but cannot be read or parsed, every call is refused
until it is fixed; run `mcptools config check`. No config file means no
restrictions.

## Server instructions

In code mode, `initialize` returns short `instructions`: plan the task, write one `execute` script, poll with `setTimeout`, use `fetch` for allowlisted HTTP, and use did-you-mean and denied errors to self-correct. Other modes send none.
