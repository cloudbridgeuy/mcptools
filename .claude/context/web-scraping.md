# Web Scraping (md commands)

Uses headless Chrome to fetch web pages and convert to Markdown.

Requires current stable Chrome/Chromium (major version 156 or newer). This minimum is pinned to the stable milestone when the policy was introduced; it is not a live update check. The binary version is checked before launch. Older or unrecognized versions fail with upgrade instructions. Set `CHROME=/path/to/chrome` to select a binary. Only `--headless=new` is used; there is no old-headless fallback.

One browser is reused per process, including across MCP fetch and TOC calls. Each request uses a separate tab, closed on success or failure. Requests run through one bounded browser queue; queue wait, version detection, startup, navigation, and conversion share the same request deadline. Idle keepalive tabs prevent the browser dependency from disconnecting between calls. A dead browser is replaced on the next request, not on page errors. CLI/MCP runtime shutdown releases the browser owner.

MCP stdio handles EOF, SIGTERM and SIGINT by closing the browser and waiting for its worker; unwinding also runs the shutdown guard. Shutdown during browser startup or a blocking browser operation can wait for the dependency's own timeouts. The browser dependency launches Chrome with a debugging port and WebSocket, not a parent-death pipe.

On macOS and Linux, a hidden `chrome-reaper` helper starts before Chrome and polls process identity every 500 ms. It has null stdin/stdout/stderr, so it cannot keep MCP pipes open. Parent death (including SIGKILL or abort) is detected with `ps`, comparing pid, start time and full command line; a zombie owner counts as dead. Chrome and its verified descendants receive SIGTERM, then SIGKILL if still present. Each signal rechecks the target identity. The helper exits when Chrome exits normally. A failed `ps` or filesystem step in a tick is logged and retried on the next tick; the helper gives up after 20 consecutive failed ticks, and any success resets the count. An unreadable or corrupt record file is fatal at once. Retry, give-up, fatal and startup-sweep errors are appended to `chrome-reaper.log` in the record directory (`<data dir>/chrome/`), one line each: `<UTC timestamp> reaper=<pid> chrome=<pid or -> <message>`. Past 1 MiB the file moves to `chrome-reaper.log.1` (one generation, overwritten). A log write failure is ignored and never affects reaping.

Chrome records and unique `profile-*` directories live under `<mcptools data dir>/chrome/`. An atomic pending record is written before launch; successful launch records Chrome's pid, start time and full command line. Pending launches are identified by their exact unique `--user-data-dir` argument plus browser launch flags, excluding renderer/helper processes. The pure `mcptools_core::chrome` decision requires a dead/replaced owner and matching Chrome identity before cleanup. MCP startup and each browser launch sweep these records as a backstop if the helper itself was killed. Missing processes lose their stale records; mismatched/reused Chrome pids retain their records for diagnosis and are never signaled. Malformed records and process-inspection errors fail closed. Completed cleanup removes only the associated generated profile directory. Killing both owner and helper needs a later sweep; this is not an OS-level parent-death guarantee.

CLI and MCP fetch/TOC paths verify TLS certificates. Invalid or untrusted certificates are not bypassed. No insecure mode is available.

Fetch and TOC wait for the main document's network-idle event. The timeout covers browser startup, navigation, and conversion; a timeout returns an error. HTTP 4xx and 5xx main-document responses fail before waiting for network idle. Browser-computed visibility is the source of truth: `display: none` removes entire subtrees; `visibility: hidden` or `collapse` removes hidden content but preserves visible descendants. Scripts and styles are removed before selection and conversion, including raw HTML output. Core HTML cleanup consumes browser visibility markers and does not interpret CSS. The caller waits only until its shared deadline. The browser dependency retains its default transport timeout and fixed startup waits; background work can outlive the caller's timeout and delay queued requests, whose own deadlines still apply.

## CLI Commands

### Render Markdown as Offline HTML

```bash
mcptools md render report.md -o report.html --title "Report" --open
cat report.md | mcptools md render - --json
```

Rendering does not need Chrome. The pure core uses pinned `pulldown-cmark` 0.13.5 for CommonMark, GFM tables, task lists, strikethrough, footnotes, fenced code language classes, and unique heading anchors. Raw HTML is escaped and unsafe link schemes are disabled. CSS and Mermaid are inline. A restrictive CSP blocks network resources, including remote Markdown images; local renders make no network requests.

Fenced code is highlighted at render time with `syntect` 5.3, using its pure-Rust `fancy-regex` backend to avoid Oniguruma and C dependencies. Only embedded syntax/theme data and HTML features are enabled; file-based syntax and theme loading is not needed. Recognized info-string language tokens produce escaped, class-based HTML. Unknown or missing languages, indented code, and parsing failures remain plain escaped text. Mermaid blocks keep their separate renderer. Inline CSS uses `InspiredGitHub` in light mode and `base16-ocean.dark` under `@media (prefers-color-scheme: dark)`; code colors change without JavaScript or a reload.

`--json` returns `{path, url}` with an absolute output path and `file://` URL. Without `-o`, the output is `<mcptools data dir>/renders/<title-slug>-<12-hex-content-hash>.html`; default title is `Markdown`. The data directory follows `XDG_DATA_HOME` or the platform default. Writes replace the target atomically. `--open` uses the platform file opener.

MCP `md_render` is a Write tool. Input: `{markdown, path?, title?, allowWrites: true}`. Output: `{path, url}` in structured and text content. Existing output files can be replaced; choose an explicit path only when replacement is intended.

Mermaid **11.12.0** is vendored at `crates/mcptools/assets/mermaid-11.12.0/mermaid.min.js` and embedded with `include_str!`. It adds **2,748,992 bytes** of JavaScript to the binary (before linker/package compression). SHA-256: `07e37dfa97b337ccc85365d57eddf99b9706f09db3b59b260d0333b23b343c4b`. Source: `https://cdn.jsdelivr.net/npm/mermaid@11.12.0/dist/mermaid.min.js`; MIT license is stored beside it. Mermaid runs with `securityLevel: 'strict'` and `startOnLoad: true`; its initial theme is `dark` when `prefers-color-scheme: dark` matches, otherwise `default`. Invalid diagrams show an error without stopping later diagrams or the page. The vendored bundle is excluded from spelling checks and must be updated deliberately.

The golden fixture injects small page CSS and Mermaid assets but includes both generated syntax themes. It covers Rust, JavaScript, shell, unknown-language and missing-language code. The offline browser acceptance tests use the existing Chrome version gate (156+), emulate both dark and light color schemes, block HTTP/HTTPS, and check the selected Mermaid theme, readable edge/label/error colors, valid SVGs, an in-place Mermaid error, escaped scripts, and intact document content. They also switch the media scheme on the loaded page and verify distinct computed token colors in each code language, with no external requests. They report a skip when suitable Chrome is not installed; use `CHROME` with a supported binary for acceptance runs.

### Fetch Web Pages

```bash
# Basic fetch
mcptools md fetch https://example.com

# With CSS selector
mcptools md fetch https://docs.example.com --selector "main"

# With pagination
mcptools md fetch https://example.com --limit 500 --page 2

# Extract specific section using offset (from md toc)
mcptools md fetch https://docs.example.com --offset 1234 --limit 580

# Selection strategies for multiple matches
mcptools md fetch https://example.com --selector "article" --strategy all
mcptools md fetch https://example.com --selector "article" --strategy last
mcptools md fetch https://example.com --selector "p" --strategy n --index 2

# Convert only the page's main content (opt-in)
mcptools md fetch https://docs.example.com --main-content

# Get raw HTML instead of Markdown
mcptools md fetch https://example.com --raw-html

# Include metadata (title, URL, HTML size, fetch time)
mcptools md fetch https://example.com --include-metadata

# Custom timeout
mcptools md fetch https://example.com --timeout 60

# Output as JSON
mcptools md fetch https://example.com --json
```

### Complete CLI Flags Reference

| Flag | Env Var | Default | Description |
|------|---------|---------|-------------|
| `<URL>` | `MD_URL` | required | URL to fetch |
| `--timeout`, `-t` | `MD_TIMEOUT` | 30 | Timeout in seconds; file key `[md].timeout` |
| `--json` | - | false | Output as JSON |
| `--raw-html` | - | false | Output raw HTML instead of Markdown |
| `--include-metadata` | - | false | Include title, URL, HTML size, fetch time |
| `--selector` | `MD_SELECTOR` | - | CSS selector to filter content |
| `--strategy` | `MD_STRATEGY` | first | Selection strategy: first, last, all, n |
| `--index` | `MD_INDEX` | - | Index for 'n' strategy (0-indexed) |
| `--main-content` | - | false | Convert only the main content; cannot be combined with `--selector`, `--strategy` or `--index` |
| `--paginated` | `MD_PAGINATED` | false | Enable pagination explicitly |
| `--offset` | `MD_OFFSET` | 0 | Character offset to start from |
| `--limit` | `MD_LIMIT` | 1000 | Characters per page |
| `--page` | `MD_PAGE` | 1 | Page number (1-indexed) |

**Note:** Pagination is auto-enabled when `--offset`, `--limit`, or `--page` are set.

`limit` and `page` must be greater than 0. CLI and MCP reject zero values before launching Chrome, including `page: 0` with an offset. A positive offset takes precedence over the page number. Pages beyond the last page clamp to the last page; offsets beyond the content return empty content.

**Tables:** Data tables become Markdown tables. A table that contains another table is treated as page layout: its cells become paragraphs in reading order, and so do single-row tables inside it. Inner tables with two or more rows and no nested table stay Markdown tables. A data table with a table inside one cell therefore loses its outer grid but keeps all its text. Use `--raw-html` when that grid matters.

### Main Content Mode

Off by default; without it the full page is converted and the output has no `main_content` field. With `--main-content` (MCP `main_content: true`) these landmarks are tried in order, and the first that passes the guard is converted:

1. the only `[itemprop=articleBody]`
2. the only `article`
3. the only `main` or `[role=main]`

Nested matches of one rule count once, as the outermost element. Side-by-side matches are not unique, so the rule is skipped.

**Guard:** the landmark must hold at least 50% of the page's visible, non-whitespace text outside links.

**Fallback:** if no rule wins, the full page is returned with the reason `too_little_text` (a landmark was rejected by the guard) or `no_unique_landmark`.

**Everything outside the chosen landmark is dropped**, including any text, tables or links there. Nothing inside it is removed. Drop the flag if something is missing.

The choice is reported as `main_content` in JSON and MCP output, and as `Main Content` / `Main Content Rule` lines in the terminal output.

### Extract Table of Contents

```bash
# Get TOC (default indented format)
mcptools md toc https://docs.example.com

# Get TOC as markdown list
mcptools md toc https://example.com --output markdown

# Get TOC as JSON with offsets
mcptools md toc https://example.com --json

# Filter by selector
mcptools md toc https://docs.example.com --selector "main"
```

**Output Formats:** `indented`, `markdown`, `json`

CLI `md toc` and MCP `md_toc` recognize ATX headings (H1–H6) and Setext headings (`=` for H1, `-` for H2). Headings inside backtick or tilde fenced code blocks are skipped. Offsets and section limits count Unicode characters, not bytes; each section ends at the next same-or-higher-level heading or document end.

Setext titles use only the nonblank text line immediately before the underline, with surrounding whitespace removed. The offset points to the first title character. This is a line-based extractor, not a full CommonMark parser.

## Best Practice Workflow

1. **Get page structure first:**
   ```bash
   mcptools md toc https://docs.example.com --json
   ```

2. **Fetch specific section using offset:**
   ```bash
   mcptools md fetch https://docs.example.com --offset 1234 --limit 580
   ```

3. **Or use CSS selectors:**
   ```bash
   mcptools md fetch https://docs.example.com --selector "main" --limit 1000
   ```

## MCP Tools

### md_fetch

```json
{
  "method": "tools/call",
  "params": {
    "name": "md_fetch",
    "arguments": {
      "url": "https://docs.example.com",
      "selector": "main",
      "limit": 1000,
      "page": 1
    }
  }
}
```

**Arguments:**
- `url` (required): URL to fetch
- `timeout` (optional): Timeout in seconds (default: 30)
- `raw_html` (optional): Return raw HTML instead of Markdown
- `selector` (optional): CSS selector to filter content
- `strategy` (optional): Selection strategy (first, last, all, n)
- `index` (optional): Index for 'n' strategy (0-indexed)
- `main_content` (optional): Convert only the main content (default: false); rejected together with `selector`, `strategy` or `index`. See [Main Content Mode](#main-content-mode)
- `offset` (optional): Character offset to start from
- `limit` (optional): Characters per page (default: 1000)
- `page` (optional): Page number, 1-indexed

### md_toc

```json
{
  "method": "tools/call",
  "params": {
    "name": "md_toc",
    "arguments": {
      "url": "https://docs.example.com",
      "output": "json"
    }
  }
}
```

**Arguments:**
- `url` (required): URL to fetch
- `timeout` (optional): Timeout in seconds (default: 30)
- `selector` (optional): CSS selector to filter content
- `strategy` (optional): Selection strategy
- `index` (optional): Index for 'n' strategy
- `output` (optional): Text content format (indented, markdown, json). Omitted or `json` returns JSON text. Explicit `indented` or `markdown` returns formatted headings with offsets and limits. `structuredContent` always retains the full TOC object. CLI defaults to indented text.

## Site-Specific Tips

- **LocalStack Documentation** (`https://docs.localstack.cloud/*`): Use `selector: "main"`
- Most documentation sites: Try `selector: "main"` or `selector: "article"`

## Environment Variables

Environment variables can supply CLI arguments. `MD_TIMEOUT` also has file key `[md].timeout`; CLI or per-call timeout overrides environment, then file, then the default:

| Variable | Description |
|----------|-------------|
| `MD_URL` | URL to fetch |
| `MD_TIMEOUT` | Timeout in seconds |
| `MD_SELECTOR` | CSS selector |
| `MD_STRATEGY` | Selection strategy |
| `MD_INDEX` | Index for 'n' strategy |
| `MD_PAGINATED` | Enable pagination |
| `MD_OFFSET` | Character offset |
| `MD_LIMIT` | Characters per page |
| `MD_PAGE` | Page number |
| `MD_OUTPUT` | TOC output format |

Requires current stable Chrome/Chromium (156+). `CHROME` selects the executable.
