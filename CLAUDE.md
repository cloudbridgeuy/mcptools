# CLAUDE.md

## Functional Core - Imperative Shell

This codebase follows the Functional Core / Imperative Shell pattern:

1. **Functional Core**: Pure, testable business logic free of side effects (no I/O, no external state mutations). Located in `crates/core/`.
2. **Imperative Shell**: Handles side effects like HTTP requests and file I/O. Uses the functional core for business logic. Located in `crates/mcptools/`.

Based on Gary Bernhardt's original talk on the concept.

## Code Quality

Agents must use `cargo xtask lint` for all code quality checks. Never call `cargo fmt`, `cargo check`, `cargo clippy`, `cargo test`, `cargo nextest`, `cargo machete`, or `typos` directly. Tests run through cargo-nextest (`cargo install cargo-nextest --locked`); the default run skips Chrome tests (`real_chrome_` prefix), and `--require-chrome` or `CI=true` runs all.

On failure, actionable errors are printed to stdout. Full verbose output is stored in `target/xtask-lint.log`. See **[Lint](.claude/context/lint.md)** for flags and hook management.

## Quick Reference

### Installation

```bash
cargo xtask install              # Install to ~/.local/bin
cargo xtask install --path /usr/local/bin  # Custom path
```

### Upgrade

```bash
mcptools upgrade                 # Upgrade to latest version
mcptools upgrade --force         # Force upgrade
```

### Environment Variables

**Atlassian (Shared)**
```bash
export ATLASSIAN_BASE_URL="https://your-domain.atlassian.net"
export ATLASSIAN_EMAIL="your-email@company.com"
export ATLASSIAN_API_TOKEN="your-api-token"
```

**Environment and Config**

| Service | Variables | Fallback |
|---------|-----------|----------|
| Jira | `JIRA_BASE_URL`, `JIRA_EMAIL`, `JIRA_API_TOKEN`, `JIRA_BOARD_ID`, `JIRA_QUERY`, `JIRA_ISSUE_KEY` | `ATLASSIAN_*` |
| Confluence | `CONFLUENCE_BASE_URL`, `CONFLUENCE_EMAIL`, `CONFLUENCE_API_TOKEN`, `CONFLUENCE_QUERY` | `ATLASSIAN_*` |
| Bitbucket | `BITBUCKET_BASE_URL`, `BITBUCKET_USERNAME`, `BITBUCKET_APP_PASSWORD` | None (required) |
| Linear | `LINEAR_API_KEY` | `[linear].api_key` in config |
| Images | `OPENAI_API_KEY`, `OPENAI_IMAGES_MODEL`, `OPENAI_BASE_URL`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `GEMINI_BASE_URL`, `MCPTOOLS_IMAGES_API`, `MCPTOOLS_IMAGES_MAINLINE` | `[images]` in config |
| HTTP | `MCPTOOLS_HTTP_ALLOWED_HOSTS` | `[http].allowed_hosts` in config; empty denies all |
| General | `MCPTOOLS_VERBOSE` | `[general].verbose` |
| MCP | `MCPTOOLS_DISCOVERY`, `MCPTOOLS_CODE_MODE`, `MCPTOOLS_EXECUTE_TIMEOUT_SECS`, `MCPTOOLS_EXECUTE_MAX_TIMEOUT_SECS`, `MCPTOOLS_TOOL_TIMEOUT_SECS`, `MCPTOOLS_EXECUTE_MEMORY_MB`, `MCPTOOLS_EXECUTE_OUTPUT_KB`, `MCPTOOLS_TRACE_RETENTION_DAYS`, `MCPTOOLS_TRACE_MAX_FILES`, `MCPTOOLS_TRACE_PAYLOADS`, `MCPTOOLS_OTLP_ENDPOINT`, `MCPTOOLS_JEV_PER_TOOL`, `MCPTOOLS_MERMAID_OP_LIMIT` | `[mcp]`: `discovery`, `code_mode`, `execute_timeout_secs`, `execute_max_timeout_secs`, `tool_timeout_secs`, `execute_memory_mb`, `execute_output_kb`, `trace_retention_days`, `trace_max_files`, `trace_payloads`, `otlp_endpoint`, `jev_per_tool`, `mermaid_op_limit` |
| Diagram | `MCPTOOLS_DIAGRAM_HOST`, `MCPTOOLS_DIAGRAM_PORT`, `MCPTOOLS_DIAGRAM_SHARE_SECONDS`, `MCPTOOLS_DIAGRAM_TTL_SECONDS`, `MCPTOOLS_DIAGRAM_IDLE_CHECK_SECONDS`, `MCPTOOLS_DIAGRAM_IDLE_GRACE_SECONDS` | `[diagram]`: `host`, `port`, `share_seconds`, `ttl_seconds`, `idle_check_seconds`, `idle_grace_seconds` |
| Markdown | `MD_TIMEOUT` | `[md].timeout` |

**Jev**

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

## Detailed Documentation

For detailed usage of each feature, see the context files:

### Integrations
- **[Jira](.claude/context/jira.md)** - Search, create, update, inspect transitions, and manage issue links; saved queries; MCP tools
- **[Linear](.claude/context/linear.md)** - Issues (including delete to trash) and discovery; MCP project creation, partial property updates, published progress report creation/listing, workspace project statuses
- **[Confluence](.claude/context/confluence.md)** - Search, read, create, and update pages; CQL queries
- **[GitHub](.claude/context/github.md)** - Deterministic pull request review, CI, and stack status
- **[Work Status](.claude/context/work-status.md)** - `work_status` joins Linear/Jira tickets to GitHub PRs with stage, flags, Markdown, and snapshot diff
- **[Bitbucket](.claude/context/bitbucket.md)** - Pull requests; list workspaces, repos, branches, and deploy keys
- **[HackerNews](.claude/context/hackernews.md)** - Read posts/comments; list stories; search stories and comments (Algolia API)
- **[Web Scraping](.claude/context/web-scraping.md)** - Fetch pages as Markdown; extract TOC; render offline HTML with Mermaid
- **[Images](.claude/context/images.md)** - Image generation, editing, variations, terminal preview; GIF and SVG generation via API key; subscription or API key; GPT Image 2.6 on both; default gpt-image-2.6-flare
- **[PDF Navigation](.claude/context/pdf.md)** - PDF document tree, section reading, image extraction
- **[UI Annotations](.claude/context/annotations.md)** - Dev overlay annotation management for calendsync
- **[Agent Setup](.claude/context/agent-setup.md)** - User-level agent integration; setup, status, uninstall for codex, claude, opencode

### Infrastructure
- **[Plan Canvas](.claude/context/diagram.md)** - `plan_write`, `plan_url`, `plan_close`, `plan_diff` (write tools require `allowWrites`), `plan_png`; canvas content is untrusted agent input (prompt injection)
- **[Mermaid to tldraw](.claude/context/diagram.md#mermaid_to_tldraw-guz-1931)** - `mermaid_to_tldraw` draws Mermaid flowchart and sequence source on a tldraw board in batches (requires `allowWrites`; no auto-screenshot)
- **[Diagram Daemon](.claude/context/diagram-serve.md)** - Flags, token access, saves, retention, on-demand lifecycle (no boot service), security, licensing, and troubleshooting
- **[MCP Server](.claude/context/mcp-server.md)** - Server configuration; available tools; `execute` sandbox globals incl. `present` text helpers (table, ascii charts, tree, diff, timeline)
- **[Gateway Recipes](.claude/context/gateway-recipes.md)** - Context7, Browse, Slack, Gmail, Sentry, and Honeycomb OAuth setup
- **[CLI Programs](.claude/context/cli.md)** - `cli check`, `cli schema` and `cli argv` for the TOML file that describes a command-line program; enabled commands become MCP tools at server startup
- **[Upgrade](.claude/context/upgrade.md)** - Self-update mechanism; platform support
- **[Releases](.claude/context/release.md)** - `scripts/release.sh`, semver rules, dry run, CI gate, recording a missed breaking change
- **[Testing & Env Vars](.claude/context/testing.md)** - All environment variables; scripting
- **[Lint](.claude/context/lint.md)** - Unified lint pipeline; nextest profiles and Chrome tests; skip flags; git hook management
- **[Deps](.claude/context/deps.md)** - `cargo xtask deps`: dated worktree dependency update, major bumps in a separate commit, nightly launchd schedules (deps and full tests)

## Common Commands

### Dependency Updates

```bash
cargo xtask deps
cargo xtask deps install-schedule --hour 3 --minute 0
cargo xtask deps uninstall-schedule
```

### Plan Canvas

```sh
mcptools diagram serve --tailscale
mcptools diagram serve --host 127.0.0.1 --port 5199
mcptools mcp declarations plan_write plan_url plan_close plan_diff plan_png
```

### Jira

```bash
mcptools atlassian jira status list --assignee me --project PROJ --json
mcptools atlassian jira search "assignee = currentUser() AND status NOT IN (Done, Closed)"
mcptools atlassian jira get PROJ-123                # alias: `jira read`; includes sprint and customFields
mcptools atlassian jira field list --project PROJ --issue-type Task --json
mcptools atlassian jira create "Fix bug" --issue-type Bug
mcptools atlassian jira create "Fix bug" --label bug --component Backend --due-date 2026-10-31 --parent PROJ-100
mcptools atlassian jira create "Fix bug" --custom-field "Story point estimate=5" --custom-field "Flavor=Sweet"
mcptools atlassian jira update PROJ-123 --custom-field "Toppings=Nuts,Fruit"
mcptools atlassian jira update PROJ-123 --summary "New title"
mcptools atlassian jira update PROJ-123 --status "In Progress"
mcptools atlassian jira update PROJ-123 --label backend --label api --component Backend
mcptools atlassian jira update PROJ-123 --clear-labels --clear-components --clear-due-date --clear-parent
mcptools atlassian jira transitions list PROJ-123
mcptools atlassian jira link types
mcptools atlassian jira link list PROJ-123
mcptools atlassian jira link add PROJ-123 --type Blocks PROJ-456
mcptools atlassian jira link delete 10001
mcptools atlassian jira update PROJ-123 -d "## Summary\nFixed the **login** issue"
mcptools atlassian jira attachment list PROJ-123
mcptools atlassian jira attachment download PROJ-123 12345
mcptools atlassian jira attachment upload PROJ-123 report.pdf screenshot.png
mcptools atlassian jira board list --project PROJ --type scrum --json
mcptools atlassian jira sprint list --board 1
mcptools atlassian jira sprint list --board 1 --state active,future,closed
mcptools atlassian jira update PROJ-123 --sprint "Sprint 30" --board 1
mcptools atlassian jira create "New task" --sprint "Sprint 30" --board 1
mcptools atlassian jira comment add PROJ-123 "This is my comment"
mcptools atlassian jira comment list PROJ-123
mcptools atlassian jira comment update PROJ-123 12345 "Updated comment"
mcptools atlassian jira comment delete PROJ-123 12345
```

### Confluence

```bash
mcptools atlassian confluence search "text ~ 'deployment'"
mcptools atlassian confluence get 123456
mcptools atlassian confluence read 'https://example.atlassian.net/wiki/spaces/ENG/pages/123456/Runbook' --json
mcptools atlassian confluence create --space-id 9988 --title 'Runbook' --body '<p>Deploy</p>' --parent 123456 --json
mcptools atlassian confluence update 123456 --title 'Deployment Runbook' --body '<p>Deploy and verify</p>' --json
```

### Linear

```bash
mcptools linear auth status
mcptools linear issue get GUZ-79
mcptools linear issue get GUZ-79 --history-limit 0
mcptools linear issue get GUZ-79 --history-limit 50
mcptools linear issue create --team GUZ --title "Plan release" --priority 2 --estimate 5 --due-date 2026-10-31 --cycle "Sprint 1" --project MCPTools
mcptools linear issue update GUZ-22 --state Done
mcptools linear issue update GUZ-22 --priority 1 --estimate 3 --due-date 2026-11-07 --cycle "Sprint 2" --project MCPTools
mcptools linear issue update GUZ-22 --clear-estimate --clear-due-date --clear-cycle --clear-project
mcptools linear issue delete GUZ-22                 # moves to Linear trash; add --json
mcptools linear issue restore GUZ-22                # restores from Linear trash; add --json
mcptools linear comment update COMMENT_ID "Updated note" --json
mcptools linear comment delete COMMENT_ID --json
mcptools linear issue list --team GUZ --state "In Progress"
mcptools linear issue list --assignee me --json
mcptools linear status list --team GUZ --json
mcptools linear issue list --query "auth" --limit 100 --json
mcptools linear issue list --query "auth" --limit 100 --cursor <endCursor> --json
mcptools linear issue list --query "auth" --all --json
mcptools linear document list --project MCPTools --team GUZ --query "plan" --all --json
mcptools linear document list --issue GUZ-551 --json
mcptools linear document get https://linear.app/example/document/delivery-plan --json
mcptools linear document create --project MCPTools --team GUZ --title "Delivery plan" --content "# Plan"
mcptools linear document create --issue GUZ-551 --title "Delivery plan" --content "# Plan"
mcptools linear teams list
mcptools linear projects list --team GUZ
mcptools linear users list --query "Ada"
mcptools linear chart GUZ-185 GUZ-186 GUZ-188
```

### Bitbucket

```bash
mcptools atlassian bitbucket pr list --repo "workspace/repo"
mcptools atlassian bitbucket pr read --repo "workspace/repo" 123
mcptools atlassian bitbucket pr create --repo "workspace/repo" "Fix login bug" --source feature-branch
mcptools atlassian bitbucket pr update --repo "workspace/repo" 123 --title "New title" --approve
mcptools atlassian bitbucket pr comment list --repo "workspace/repo" 123 --json
mcptools atlassian bitbucket pr comment update --repo "workspace/repo" 123 456 "Updated review" --json
mcptools atlassian bitbucket workspace list
mcptools atlassian bitbucket repo list -w "my-workspace" --all
mcptools atlassian bitbucket repo branches "my-workspace/my-repo" --all
mcptools atlassian bitbucket repo branch create --repo "my-workspace/my-repo" feature/login --target main --json
mcptools atlassian bitbucket repo branch delete --repo "my-workspace/my-repo" feature/login --json
mcptools atlassian bitbucket repo deploy-key list -w "my-workspace" -r "my-repo"
mcptools atlassian bitbucket repo deploy-key add -w "my-workspace" -r "my-repo" -l "ci-key" --key-file ~/.ssh/id_ed25519.pub
mcptools atlassian bitbucket repo deploy-key remove -w "my-workspace" -r "my-repo" --key-id 123
```

### HackerNews

```bash
mcptools hn read 8863
mcptools hn list top
mcptools hn search "sqlite" --kind story --sort date --min-points 100
mcptools hn search --site github.com/minimaxir
mcptools hn search --story-id 8863 --sort date
```

### PDF

```bash
mcptools pdf toc document.pdf
mcptools pdf read document.pdf s-1-0
mcptools pdf read document.pdf                              # whole document
mcptools pdf peek document.pdf s-1-0
mcptools pdf peek document.pdf --position middle --limit 300
mcptools pdf images document.pdf
mcptools pdf images document.pdf s-1-0
mcptools pdf image document.pdf Im1 --output photo.jpg
mcptools pdf image document.pdf --random
mcptools pdf image document.pdf --random --section s-1-0
mcptools pdf info document.pdf
```

### Web Scraping

```bash
mcptools md toc https://docs.example.com
mcptools md fetch https://docs.example.com --selector "main"
mcptools md fetch https://docs.example.com --main-content   # opt-in: drops everything outside the main landmark
mcptools md render report.md -o report.html --title "Report" --open
cat report.md | mcptools md render - --json
```

### CLI Programs

```bash
mcptools cli check rg.toml
mcptools cli schema
mcptools cli argv rg --input '{"regexp":"-foo"}'
```

### MCP Server

```bash
mcptools config path # Default ~/.config/mcptools/config.toml; XDG_CONFIG_HOME or MCPTOOLS_CONFIG override
mcptools config check # Validate the global TOML config without starting upstreams
mcptools gateway login NAME # Authorize an OAuth HTTP upstream
mcptools gateway login --all # Log in to every OAuth upstream that is not ok, one at a time; skips healthy ones, continues past failures, exits non-zero if any login failed
mcptools gateway status [--json] [--offline] # One row per upstream: transport, auth, state; live initialize by default, config and credential files only with --offline; exits non-zero if any upstream is not ok
mcptools mcp declarations gateway_status gateway_login # MCP: gateway_status (read-only, offline option) and gateway_login {name} (allowWrites): returns pending + url at once; background callback; in-process reconnect on success
mcptools gateway logout NAME # Remove its OAuth credentials
mcptools mcp stdio   # For local agents (Claude Desktop)
mcptools mcp stdio --discovery  # tools/list returns find_tools,call_tool (env: MCPTOOLS_DISCOVERY=true)
mcptools mcp stdio --code-mode  # tools/list returns find_tools,execute,call_tool (env: MCPTOOLS_CODE_MODE=true)
mcptools mcp sse     # For web clients
mcptools mcp catalog # Print the compact tool catalog (domain, name, summary)
mcptools mcp declarations [NAME...] # Print TypeScript declarations for named tools (all tools without names)
```

Call find_tools (task, --domain, or --list-domains). A domain list is how you prove a tool is absent. Read the declaration, call by name; same-domain follow-ups need no second find_tools. See [.claude/context/mcp-server.md#agent-loop](.claude/context/mcp-server.md#agent-loop) for the full loop. Upstream auth expired (call fails with "OAuth authentication failed", or `find_tools` returns `notices`): call `gateway_status`, then `gateway_login {name}` with `allowWrites`; the user approves in the browser; no restart.

## Setup Guides

- [Atlassian Setup](docs/ATLASSIAN_SETUP.md) - Detailed setup instructions
- [Atlassian Quick Start](docs/ATLASSIAN_QUICK_START.md) - Quick reference


Persistent settings can also be stored in `~/.config/mcptools/config.toml`; see the [config key mapping](.claude/context/mcp-server.md#upstream-gateway).
Set `MCPTOOLS_CONFIG` to use another file. Protect credentials with `chmod 600`.
CLI flags and per-call arguments override environment values, then file values, then built-in defaults; service settings override shared settings within each source.

```toml
[linear]
api_key = "lin_api_..."

[atlassian]
base_url = "https://example.atlassian.net"
email = "user@example.com"
api_token = "token"

[atlassian.jira]
base_url = "https://example.atlassian.net"
email = "user@example.com"
api_token = "token"
board_id = 42
query = "project = EXAMPLE"
issue_key = "EXAMPLE-1"

[atlassian.jira.status_map.EXAMPLE]
Review = "in_progress"
Shipped = "done"

[atlassian.confluence]
base_url = "https://example.atlassian.net"
email = "user@example.com"
api_token = "token"
query = "space = EXAMPLE"

[atlassian.bitbucket]
base_url = "https://api.bitbucket.org/2.0"
username = "user"
app_password = "password"
```
