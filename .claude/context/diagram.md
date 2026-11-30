# Plan canvas tools and storage

Canonical tool and storage reference. For daemon flags, security, licensing,
retention, and troubleshooting, see [Diagram serve](diagram-serve.md).

## plan_write and plan_url

`plan_write {id, nodes: [{id, text}], edges: [{from, to}], share_seconds?}` is a destructive
Write tool; direct calls, `call_tool`, and `execute` require `allowWrites: true`.
It returns `{url, rev}`, with an optional startup `warning`. Duplicate node IDs, unknown edge endpoints, and blank
text fail before any storage writes. Plan IDs are single ASCII names using
letters, digits, `-`, `_`, and `.`; `.` and `..` are rejected.

`plan_url {id, share_seconds?}` stays a Read tool and returns
`{url}`, with an optional startup `warning`. Missing plans fail without writes. `plan_write` also accepts optional
`share_seconds`. Both open or extend `share.json` to now plus the TTL: default
1800 seconds, `MCPTOOLS_DIAGRAM_SHARE_SECONDS` environment override, per-call
override takes precedence, clamped to 60–86400 seconds.
Read classification does not mean no side effects: `plan_url` writes the share
window and refreshes last-access, without changing plan content.
`plan_close {id}` is a destructive Write tool requiring `allowWrites: true`;
it returns `{closed: true}` and writes an immediately closed window. Call it at
turn end. Ralph turn-end integration is separate work (GUZ-1140).
`plan_write` and `plan_url` use the same persisted token. `plan_write` updates
retain existing node x/y and the token, and increment `rev` from its initial value of 1. Revision
overflow or invalid stored metadata fails without replacing the plan.
Box size comes from node text (`text_size` in `crates/core/src/diagram.rs`): width follows the longest line (wide chars count double) up to a max, then lines wrap and the box grows taller; minimum 260x80. Kept nodes resize in place and are pushed down on overlap. Column x follows the widest box of earlier layers. The size constants are estimates and need tuning by eye.

Storage is `<data_dir>/diagrams/<id>/`. Files are:

| File | Purpose |
|------|---------|
| `plan.tldr` | Current tldraw document snapshot. |
| `meta.json` | Plan ID, persisted token, revision, and `png_rev`, the revision `latest.png` was rendered or saved from. |
| `share.json` | Share-window expiry; missing or invalid means closed. |
| `baseline.tldr` | Optional diff baseline, created by `plan_diff` or a successful save. |
| `latest.png` | Board image from the latest browser save or headless render; `plan_write` does not refresh it. |
| `notify.json` | Optional absolute Ralph inbox captured by `plan_write`. |
| `last-access` | Best-effort retention activity marker; not a share expiry. |

`diagrams/.daemon-address!` and `diagrams/daemon.log` are daemon-wide files,
not plan files. `data_dir` is
`$XDG_DATA_HOME/mcptools` when set and nonempty; otherwise it is
`~/Library/Application Support/mcptools` on macOS, `$APPDATA/mcptools` on
Windows, or `~/.local/share/mcptools` on other platforms. The shared helper is
`data_dir` in `crates/mcptools/src/plan_store.rs`.

Metadata is `{"id":"<id>","token":"<32 lowercase hex characters>","rev":1}`;
`rev` is a u64. The shell obtains 16 bytes from the OS RNG; pure core functions
format the token, build metadata, increment revisions, extract prior positions,
and build URLs. Existing `rand` and `tempfile` dependencies suffice.

URLs are `http://<host>:<port>/d/<token>`. Host and port resolve independently:
`MCPTOOLS_DIAGRAM_HOST` and `MCPTOOLS_DIAGRAM_PORT` override the recorded socket
address in `<data_dir>/diagrams/.daemon-address!`; without a valid record, the
fallback is `127.0.0.1:5199`. IPv6 hosts are bracketed in URLs. The record can be
stale and is not a health check. `plan_write` and `plan_url` check the endpoint
and start the daemon on demand using Tailscale and the same data directory.
Startup failure adds `warning: "diagram server unavailable"` to the result;
it does not undo the stored plan or share window. See [lifecycle](diagram-serve.md#on-demand-diagram-server).

Tokens contain 128 random bits and stay unchanged. `share.json` stores
`{"expires_at_unix_secs":<u64>}` separately from strict `PlanMeta`. Missing,
malformed, closed, or expired windows deny all three plan routes with 404;
existing plans require `plan_url` or `plan_write` to reopen. Reopening also makes
the same old URL work again: this is window revocation, not token rotation.
Any holder with network access during a window can read and save; these are not read-only links.
Canvas content is untrusted input that flows back to agents through diffs and
saved images: prompt injection is possible. Treat it as data, not instructions.
Keep the canvas tailnet-only, without Cloudflare. Recommended operator step:
allow port 5199 only from the user's devices in Tailscale ACLs.
See the [current security model](../../README.md#security-model)
and [daemon retention and save rules](diagram-serve.md).

Snapshot, metadata, and share JSON are staged and synced before replacement
with temp-file rename. Replacement is atomic per file, not a multi-file transaction. External writers
are not serialized; callers must use one writer per plan. Canvas saves are
documented in `diagram-serve.md`.

`plan_write` captures the writer's absolute `RALPH_INBOX` in `notify.json` as
`{"inbox":"<directory>"}`. A write without that variable removes any old notify
target. Metadata stays unchanged. Each successful canvas save publishes one
Ralph Report to the persisted inbox through a hidden temp file and rename.
The core builds the message from the saved revision, baseline diff, and absolute
PNG path. The baseline then advances and the share closes. Reopen with
`plan_url` before another save; page, snapshot, and save routes return 404 until
then. Unchanged saves still notify. With no target, saves succeed and log
`no notify target`; they still advance the baseline and close the share.
Rejected saves deliver nothing. `plan_diff` immediately after a successful save
returns an empty diff, because the save already advanced the baseline.

## GUZ-1131 verification

Before implementation, the four GUZ-1131 acceptance tests were un-ignored and
run through `RUST_TEST_THREADS=1 cargo xtask lint --no-fmt --no-check
--no-clippy --no-machete --no-typos`. All four failed because `plan_write`
was unknown (the success case lacked structured content).

After implementation, `RUST_TEST_THREADS=1 cargo xtask lint` passed: all four
GUZ-1131 acceptance tests and four pure plan-store unit tests passed, and Clippy
passed with `-D warnings`.

## plan_diff and plan_png (GUZ-1139)

`plan_diff {id}` returns `{diff}` through text and structured content. It is a
destructive Write tool: direct calls, `call_tool`, and `execute` require
`allowWrites: true`. The approved design calls it Read, but replacing its
baseline is a write. Each successful call stages, syncs, and atomically renames
the current snapshot onto `baseline.tldr`. The next unchanged read returns an
empty string, including after server restart. A missing baseline starts at the
current snapshot and returns an empty diff. Unknown plans, malformed snapshots,
or invalid IDs fail without replacing the baseline. No metadata or current
snapshot is changed. Diff formatting uses the existing pure core diff engine;
baseline defaults and PNG path rules also live in pure core.

`plan_png {id}` is Read and returns `{path}`, the absolute path of `latest.png`.
When the PNG is missing or `png_rev` is older than `rev` (pure core
`should_render`), it renders the stored
`plan.tldr` in headless Chrome (156+, `CHROME=<path>` selects a binary). The
embedded page, its assets, and the plan are served to Chrome by request
interception from a placeholder loopback origin, so the render needs no daemon
and no open share, and does not open or close one. The page hook `window.exportPlanPng()`
runs `editor.toImage`; the shell checks the PNG header, writes `latest.png`
atomically, then records `png_rev`. Rendering does not bump `rev`, write an inbox
report, or touch `share.json`. Unsaved edits in open tabs are ignored. A browser
save also sets `png_rev`. `plan_png` fails if Chrome is unavailable. It refreshes `last-access` on success. A directory at the PNG path fails. Relative data-directory configuration is made
absolute by the shell before the core builds the path.

All six diff goldens, the baseline-advance/restart test, and the read-only PNG
path test were un-ignored and observed failing with unknown-tool errors before
implementation through `RUST_TEST_THREADS=1 cargo xtask lint`. The acceptance
helper now supplies write permission only for `plan_diff`; outputs and golden
assertions are unchanged. The four GUZ-1138 save tests are now enabled. Tool
contracts cover the registered tools.

After implementation, `RUST_TEST_THREADS=1 cargo xtask lint` passed, including
all eight enabled acceptance tests, pure baseline/path tests, and a storage
contract test for denied writes and failed reads.

Concurrent external writes or diff calls for the same plan are not serialized.
Daemon saves serialize revision checks and replacements with each other, not
with external writers. Use one writer per plan; atomic rename prevents partial
JSON, not lost updates across processes or mixed files after an I/O failure.

## mermaid_to_tldraw (GUZ-1931, GUZ-1942, GUZ-1945, GUZ-1947, GUZ-1953, GUZ-1958, GUZ-1960)

`mermaid_to_tldraw {boardId, source, origin?, scale?, routes?, prefix?}` renders Mermaid `flowchart`/`graph`, `sequenceDiagram`, `stateDiagram`/`stateDiagram-v2`, `classDiagram` or `erDiagram` source in headless Chrome (bundled Mermaid 11.12.0), reads node, edge, lifeline and frame geometry, maps it to tldraw `apply_ops` and applies it through the gateway `tldraw_apply_ops`. It needs `allowWrites` and a visible tldraw board tab. Other diagram types return an `unsupported diagram type` error. It never takes a screenshot; above about 200 shapes `tldraw_get_cluster_screenshot` fails, so screenshot smaller clusters.

Returns `{batchIds, ops, shapeIds, bounds, warnings}`. `ops` includes label updates. `shapeIds` contains created shapes.

| Argument | Meaning |
|----------|---------|
| `origin` | `{x,y}` top-left of the drawing, default 0,0 |
| `scale` | Multiplier on Mermaid geometry, default 1, max 10 |
| `routes` | `bound` (default): arrows bound to shapes. `path`: Mermaid's own routes drawn as paths |
| `prefix` | Shape id prefix, default a hash of the source; drawing the same prefix twice on one board collides ids |

Op limit: `[mcp].mermaid_op_limit` in config.toml, overridden by `MCPTOOLS_MERMAID_OP_LIMIT`, default 200. Non-positive or non-numeric env values are ignored. Creation and label updates use separate batches under one `runId`. Each batch has its own `batchKey` and respects the limit. The gateway sends label updates after all creation batches succeed. A batch error stops the run with `rejected batch N after M applied`. Earlier batches stay applied.

`apply_ops` fields used by the renderer. Schema errors reject the batch. A valid batch can report errors for individual operations.

- `add`: `kind` (`shape`|`label`), `id`, `geo`, `at {x,y}`, `w`, `h`, `size`, `text`, `color`, `dash`.
- `path`: `id`, `points [{x,y}]`, `dash`, `color`.
- `connect`: `id`, `from`/`to` (shape id or `{point:{x,y}}`), `text`, `dash`.
- `place`: `subject` (existing arrow shape ID) and `text`.
- Accepted geos: `rectangle`, `ellipse`, `diamond`, `hexagon`, `cloud`. Mermaid shapes with no match (stadium, parallelogram, trapezoid, cylinder and others) draw as `rectangle` or `ellipse`, with one entry per shape kind in `warnings`.
- `connect` rejects `bend`, `curve` and `labelPosition`. Straight arrows stay bound. Bent routes for parallel edges, self-loops and `path` mode use a `path` and a point-to-point `connect` for the arrowhead.

Flowchart arrows start with empty text. A follow-up `place` sets native arrow text at the default midpoint. tldraw cuts a gap in the shaft beneath the label, which moves with the arrow. `place` rejects `labelPosition`. The core tests clearance from the endpoints, boxes and existing labels, and checks that the estimated label fits in the smallest frame containing the edge. Routed paths, parallel edges and labels that fail the midpoint checks use the GUZ-1958 standalone placement. That placement checks nearby parallel shafts and fits the label in the frame when space allows. The live path example uses standalone labels for `Validate payload` and `Retry` because each edge has a separate path and arrowhead.

**Labels that cannot follow a box drag (GUZ-1972)**. Live check on a test board (tldraw MCP, bound `connect` plus `place` text):
- Bound arrows carry native text and follow box drags.
- Parallel and antiparallel bound arrows between the same two boxes draw on top of each other (`bend`, `curve` and anchors are rejected by `connect`, and `bend` by `place` and `restyle`), so their labels collide.
- A bound self-loop (`connect` from a shape to itself) has zero length: no loop, and the label lands on the box.
- A bound arrow between boxes only 30 px apart takes native text, but tldraw wraps it into a tall column over both boxes.

So parallel edges, self-loops, `routes=path` edges and crowded edges keep the standalone `et` label, and `warnings` carries one entry per such edge ("edge ID ... label is standalone and will not follow box drags (reason)"). A labelled self-loop gets one merged entry in place of the plain "drawn as path" entry.

**State and ER diagrams (GUZ-1973)**. State edges and ER relationships get the same per-edge warning when a label is drawn standalone: parallel edges, self-loops and `routes=path` routes. State uses "edge ID ...", ER uses "relationship ID ...". Edges without a label keep the plain "drawn as path" self-loop entry. State and ER have no crowded case: a straight bound edge always keeps its native label. Class diagrams share the gap (standalone labels, no warning) and are not covered yet.

Sequence output: lifeline segments with gaps at activation bars, activations, participant heads, notes, loop/alt frames with titles moved clear of lifelines and bars, self-messages as a path plus arrowhead, and every message label placed above its arrow after all shapes.

**HTML entity decoding (GUZ-1945, GUZ-1953)** runs once in `crates/core` for all five diagram kinds. It handles named entities (`&lt;`, `&gt;`, `&amp;`, `&quot;`, `&apos;`, `&nbsp;`, `&laquo;`, `&raquo;`) and decimal and hexadecimal numeric entities.

- Flowcharts decode node and edge labels and subgraph titles.
- Sequence diagrams decode participant and actor names, messages, notes, and loop, alt, else, and opt labels. Use Mermaid `#NN;` entity syntax in sequence source.
- Class, state, and ER diagrams decode generic class names from `n.text`, annotations, attributes, methods, notes, group and namespace titles, relation and transition labels, and cardinalities. For example, Mermaid `Option~String~` renders as `Option<String>`.

**Minimum box width (GUZ-1945)** uses the longest whitespace-delimited word in the decoded text. Boxes widen around their original centers to at least 11 px per character plus 40 px of horizontal padding. Widening runs before the multiline height check and warns if it creates a new overlap.

State, class and ER output (GUZ-1942):
- **State (`stateDiagram`/`stateDiagram-v2`):** states (including multi-line descriptions), start markers (ellipse) and end markers (concentric ellipses), composite states as dashed grey frames, choice (diamond), fork/join (grey bars), yellow notes with dashed grey tethers, and bound/routed transition arrows. Concurrency dividers and unknown state kinds skip with a warning.
- **Class (`classDiagram`):** class boxes with stereotypes, name, attributes and methods as stacked text (`---` dividers), namespaces as dashed grey frames, yellow notes, UML relations with standalone labels marking `«extends»`, `«implements»` (dashed), `«composition»`, `«aggregation»`, and endpoint cardinality labels; plain links draw as paths without arrowheads.
- **ER (`erDiagram`):** entity boxes with alias/name and attribute rows (`type name KEYS "comment"`), identifying (solid) and non-identifying (dashed) relationship lines with endpoint cardinality labels (`1`, `0..1`, `1..*`, `0..*`).
- **Box height (GUZ-1947)**. Class and ER boxes grow after width adjustment. The estimate uses 11 px per character to wrap words, 24 px per visual line, and 32 px vertical padding. Divider lines count as text. Class namespace frames grow to leave at least 16 px around their enclosed class boxes. Multi-line boxes still emit a warning when the estimated height exceeds the planned size.
- **Edge labels (GUZ-1947)**. Standalone class and ER labels and routed state labels sit beside the rendered segment. Bound class labels and bound ER cardinalities use the fitted endpoint boxes to locate that segment. Cardinalities sit near the ends, clear of the arrowhead and other labels on the same relation. Bound ER and state relation text uses tldraw's arrow labels.
- Unknown sub-features emit warnings and are skipped.

## Share-window verification (GUZ-1187)

Failing-first runs used `RUST_TEST_THREADS=1 cargo xtask lint` with only the
test stage enabled. The expired-route assertion observed 200 instead of 404;
the core tests initially failed to compile because the share rule and TTL
clamping did not exist. The compiled acceptance binary, run with installed
Chrome for Testing 156.0.8078.47, also failed on missing `plan_close`, expired
and malformed windows returning 200, and the absent expired-save message.
No Chrome download is required; missing or unsupported Chrome prints a skip.
