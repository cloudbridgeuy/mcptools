# HackerNews Integration

## CLI Commands

For `hn list`, `hn read` and `hn search`, `page` and `limit` must be greater than zero. Invalid values return an error before any API request.

### Read Posts and Comments

```bash
# Read a post by ID
mcptools hn read 8863

# Read using full URL
mcptools hn read "https://news.ycombinator.com/item?id=8863"

# Limit comments and paginate
mcptools hn read 8863 --limit 5 --page 2

# Read a specific comment thread
mcptools hn read 8863 --thread 9224

# Output as JSON
mcptools hn read 8863 --json
```

### List Stories

```bash
# List top stories (default)
mcptools hn list

# List different story types
mcptools hn list new
mcptools hn list best
mcptools hn list ask
mcptools hn list show
mcptools hn list job

# Pagination
mcptools hn list --limit 10 --page 2

# Output as JSON
mcptools hn list --json
```

**Story Types:** `top`, `new`, `best`, `ask`, `show`, `job`

### Search Stories and Comments

```bash
mcptools hn search "rust async"
mcptools hn search "sqlite" --kind story --sort date --min-points 100
mcptools hn search --since 2024-01-01 --until 2024-01-31 --author pg
mcptools hn search --site github.com/minimaxir
mcptools hn search "license" --kind comment --site github.com/minimaxir
mcptools hn search --story-id 8863 --sort date
mcptools hn search --json -- "-excluded phrase"
```

All filters are optional and combine. The search uses the public [Algolia HN Search API](https://hn.algolia.com/api); no key is needed.

## MCP Tools

All three tools reject `page: 0` and `limit: 0` with invalid params (`-32602`) before any API request.

### hn_read_item

```json
{
  "method": "tools/call",
  "params": {
    "name": "hn_read_item",
    "arguments": {
      "item": "8863",
      "limit": 5,
      "page": 1
    }
  }
}
```

**Arguments:**
- `item` (required): HackerNews item ID or full URL
- `limit` (optional): Number of comments per page (default: 10)
- `page` (optional): Page number, 1-indexed (default: 1)
- `thread` (optional): Not supported in MCP data mode; use CLI `--thread` instead

### hn_list_items

```json
{
  "method": "tools/call",
  "params": {
    "name": "hn_list_items",
    "arguments": {
      "story_type": "top",
      "limit": 10,
      "page": 1
    }
  }
}
```

**Arguments:**
- `story_type` (optional): Type of stories (default: "top")
- `limit` (optional): Number of stories per page (default: 30)
- `page` (optional): Page number, 1-indexed (default: 1)

### hn_search

```json
{
  "method": "tools/call",
  "params": {
    "name": "hn_search",
    "arguments": {
      "query": "sqlite",
      "kind": "story",
      "sort": "date",
      "min_points": 100,
      "since": "2024-01-01"
    }
  }
}
```

**Arguments:**
- `query` (optional): Free text; every word must match, small typos are tolerated. `"quoted phrase"` and `-excluded` work
- `kind` (optional): `story`, `comment`, `ask` or `show`; `story` includes ask and show
- `sort` (optional): `relevance` (default) or `date` (newest first)
- `min_points` (optional): Minimum points. Posts only: Hacker News does not publish comment points
- `since`, `until` (optional): UTC days, inclusive, as `YYYY-MM-DD`
- `site` (optional): Host with an optional path prefix, such as `github.com/minimaxir`, without scheme, port or query
- `author` (optional): Exact, case-sensitive username; letters, digits, `-` and `_` only
- `story_id` (optional): Story ID or `https://news.ycombinator.com/item?id=N`; returns the comments in that thread
- `limit` (optional): Results per page, 1 to 1000 (default: 20)
- `page` (optional): Page number, 1-indexed (default: 1)

Invalid values return invalid params (`-32602`) naming the field, before any API request.

**Results:** `items`, `pagination` and `truncated`. Comments also carry `parent_id`, `story_id`, `story_title` and `story_url`. No matches is a success with empty `items`.

**Reading a result:** what to pass depends on the item `kind`.

| Kind | `hn_read_item` `item` | CLI |
|------|-----------------------|-----|
| `story`, `ask`, `show` | `id` | `mcptools hn read <id>` |
| `comment` | `story_id`, not `id` | `mcptools hn read <story_id> --thread <id>` |
| `job`, `poll`, `pollopt` | cannot be read | cannot be read |

`hn_read_item` also fails for the `story_id` of a comment on a poll, and the result does not mark such comments. The CLI `--thread` command works for them.

**Behavior:**
- Only the first 1000 results are reachable. A `page` and `limit` past that point is rejected. `truncated: true` means more matches may exist; narrow with `since` and `until`.
- `site` ignores `www.`, treats other subdomains as different hosts, and matches whole, case-sensitive path segments. Algolia matches URLs loosely, so mcptools fetches up to 1000 candidates and filters them locally.
- `site` without `kind` returns posts. With `kind: comment` it returns comments on posts from that site. That takes two requests and covers the 150 most relevant posts; `truncated` is true when there are more.
- `story_id` must be the story, not a comment. It rejects other kinds than `comment`.
- `min_points` above 0 is rejected for comment searches.

## Environment Variables

No environment variables required. HackerNews API is public. CLI defaults can use `HN_ITEM` (item ID or URL) and `HN_LIMIT` (items per page).
