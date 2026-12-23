use chrono::{DateTime, Utc};
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// HackerNews item from API
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct HnItem {
    pub id: u64,
    #[serde(rename = "type")]
    pub item_type: String,
    pub by: Option<String>,
    pub time: Option<u64>,
    pub text: Option<String>,
    pub dead: Option<bool>,
    pub deleted: Option<bool>,
    pub parent: Option<u64>,
    pub kids: Option<Vec<u64>>,
    pub url: Option<String>,
    pub score: Option<u64>,
    pub title: Option<String>,
    pub descendants: Option<u64>,
}

/// Individual list item output
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct ListItem {
    pub id: u64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub score: Option<u64>,
    pub time: Option<String>,
    pub comments: Option<u64>,
}

/// Pagination metadata for list output
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct ListPaginationInfo {
    pub current_page: usize,
    pub total_pages: usize,
    pub total_items: usize,
    pub limit: usize,
    pub next_page_command: Option<String>,
    pub prev_page_command: Option<String>,
}

/// Complete list output with items and pagination
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct ListOutput {
    pub story_type: String,
    pub items: Vec<ListItem>,
    pub pagination: ListPaginationInfo,
}

/// Post output with comments and pagination
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct PostOutput {
    pub id: u64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub author: Option<String>,
    pub score: Option<u64>,
    pub time: Option<String>,
    pub text: Option<String>,
    pub total_comments: Option<u64>,
    pub comments: Vec<CommentOutput>,
    pub pagination: PaginationInfo,
}

/// Individual comment output
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct CommentOutput {
    pub id: u64,
    pub author: Option<String>,
    pub time: Option<String>,
    pub text: Option<String>,
    pub replies_count: usize,
}

/// Threaded comment output with nested replies
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct ThreadedCommentOutput {
    pub id: u64,
    pub author: Option<String>,
    pub time: Option<String>,
    pub text: Option<String>,
    pub replies: Vec<ThreadedCommentOutput>,
    pub depth: usize,
}

/// Pagination metadata for post reading
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct PaginationInfo {
    pub current_page: usize,
    pub total_pages: usize,
    pub total_comments: usize,
    pub limit: usize,
    pub next_page_command: Option<String>,
    pub prev_page_command: Option<String>,
}

/// Convert Unix timestamp to formatted string
pub fn format_timestamp(timestamp: Option<u64>) -> Option<String> {
    timestamp.and_then(|ts| {
        let dt = DateTime::<Utc>::from_timestamp(ts as i64, 0)?;
        Some(dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
    })
}

pub fn validate_pagination(limit: usize, page: usize) -> Result<(), String> {
    if limit == 0 {
        return Err("limit must be greater than 0".to_string());
    }
    if page == 0 {
        return Err("page must be greater than 0 (1-indexed)".to_string());
    }
    Ok(())
}

pub fn calculate_pagination(
    total_items: usize,
    page: usize,
    limit: usize,
) -> Result<(usize, usize), String> {
    validate_pagination(limit, page)?;

    if total_items == 0 {
        return Err("No items available for pagination".to_string());
    }

    let start = (page - 1).saturating_mul(limit);

    if start >= total_items {
        let total_pages = total_items.div_ceil(limit);
        return Err(format!(
            "Page {page} is out of range. Only {total_pages} pages available."
        ));
    }

    let end = start.saturating_add(limit).min(total_items);
    Ok((start, end))
}

/// Transform HackerNews items into list output with pagination
///
/// Takes raw HN API items and constructs a complete ListOutput with:
/// - Transformed list items with formatted timestamps
/// - Pagination metadata
/// - Navigation commands
pub fn transform_hn_items(
    items: Vec<HnItem>,
    story_type: String,
    page: usize,
    limit: usize,
    total_items: usize,
) -> ListOutput {
    let list_items: Vec<ListItem> = items
        .iter()
        .map(|item| ListItem {
            id: item.id,
            title: item.title.clone(),
            url: item.url.clone(),
            author: item.by.clone(),
            score: item.score,
            time: format_timestamp(item.time),
            comments: item.descendants,
        })
        .collect();

    let total_pages = total_items.div_ceil(limit);

    let next_page = if page < total_pages {
        Some(format!(
            "mcptools hn list {} --page {}",
            story_type,
            page + 1
        ))
    } else {
        None
    };

    let prev_page = if page > 1 {
        Some(format!(
            "mcptools hn list {} --page {}",
            story_type,
            page - 1
        ))
    } else {
        None
    };

    ListOutput {
        story_type,
        items: list_items,
        pagination: ListPaginationInfo {
            current_page: page,
            total_pages,
            total_items,
            limit,
            next_page_command: next_page,
            prev_page_command: prev_page,
        },
    }
}

pub fn strip_html(text: &str) -> String {
    let paragraph_breaks = Regex::new(r"(?i)\s*(?:</?p(?:\s[^>]*)?>\s*)+").unwrap();
    let tags = Regex::new(r"<[^>]*>").unwrap();
    let separated = paragraph_breaks.replace_all(text, "\n\n");
    tags.replace_all(&separated, "")
        .trim_start_matches('\n')
        .trim_end()
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#x2F;", "/")
}

/// Transform HN items to comment outputs
///
/// Converts raw HN API items into structured comment outputs with
/// formatted timestamps and cleaned text.
pub fn transform_comments(comments: Vec<HnItem>) -> Vec<CommentOutput> {
    comments
        .iter()
        .map(|c| CommentOutput {
            id: c.id,
            author: c.by.clone(),
            time: format_timestamp(c.time),
            text: c.text.as_ref().map(|t| strip_html(t)),
            replies_count: c.kids.as_ref().map(|k| k.len()).unwrap_or(0),
        })
        .collect()
}

/// Build post output with pagination metadata
///
/// Constructs a complete post output including the post details,
/// comments, and pagination information with navigation commands.
pub fn build_post_output(
    item: HnItem,
    comments: Vec<CommentOutput>,
    page: usize,
    limit: usize,
    total_comments: usize,
) -> PostOutput {
    let total_pages = total_comments.div_ceil(limit);

    let next_page = if page < total_pages {
        Some(format!("mcptools hn read {} --page {}", item.id, page + 1))
    } else {
        None
    };

    let prev_page = if page > 1 {
        Some(format!("mcptools hn read {} --page {}", item.id, page - 1))
    } else {
        None
    };

    PostOutput {
        id: item.id,
        title: item.title.clone(),
        url: item.url.clone(),
        author: item.by.clone(),
        score: item.score,
        time: format_timestamp(item.time),
        text: item.text.as_ref().map(|t| strip_html(t)),
        total_comments: item.descendants,
        comments,
        pagination: PaginationInfo {
            current_page: page,
            total_pages,
            total_comments,
            limit,
            next_page_command: next_page,
            prev_page_command: prev_page,
        },
    }
}

/// Build a threaded comment tree from a flat list of HnItems
///
/// Takes a flat list of comments and organizes them into a hierarchical tree
/// structure based on parent-child relationships. Comments without parents in
/// the list are treated as root-level comments.
///
/// This is a pure function that constructs the tree structure without any I/O.
pub fn build_comment_tree(items: Vec<HnItem>, depth: usize) -> Vec<ThreadedCommentOutput> {
    use std::collections::HashMap;

    // Build a map of id -> HnItem for quick lookups
    let item_map: HashMap<u64, &HnItem> = items.iter().map(|item| (item.id, item)).collect();

    // Build a map of parent_id -> Vec<child_ids>
    let mut children_map: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut root_ids: Vec<u64> = Vec::new();

    for item in &items {
        if let Some(parent_id) = item.parent {
            // Only include this child if the parent exists in our item set
            if item_map.contains_key(&parent_id) {
                children_map.entry(parent_id).or_default().push(item.id);
            } else {
                // Parent not in our set, treat as root
                root_ids.push(item.id);
            }
        } else {
            // No parent, this is a root comment
            root_ids.push(item.id);
        }
    }

    // Recursively build the tree starting from root nodes
    fn build_node(
        id: u64,
        item_map: &HashMap<u64, &HnItem>,
        children_map: &HashMap<u64, Vec<u64>>,
        current_depth: usize,
    ) -> Option<ThreadedCommentOutput> {
        let item = item_map.get(&id)?;

        let child_ids = children_map.get(&id).cloned().unwrap_or_default();
        let replies: Vec<ThreadedCommentOutput> = child_ids
            .iter()
            .filter_map(|child_id| build_node(*child_id, item_map, children_map, current_depth + 1))
            .collect();

        Some(ThreadedCommentOutput {
            id: item.id,
            author: item.by.clone(),
            time: format_timestamp(item.time),
            text: item.text.as_ref().map(|t| strip_html(t)),
            replies,
            depth: current_depth,
        })
    }

    root_ids
        .iter()
        .filter_map(|id| build_node(*id, &item_map, &children_map, depth))
        .collect()
}

/// Flatten a comment tree into a depth-first ordered list
///
/// Converts a hierarchical tree structure back into a flat list while
/// preserving the depth information. Useful for pagination and display.
///
/// This is a pure function that transforms tree structure without any I/O.
pub fn flatten_comment_tree(tree: Vec<ThreadedCommentOutput>) -> Vec<ThreadedCommentOutput> {
    fn flatten_node(node: ThreadedCommentOutput, acc: &mut Vec<ThreadedCommentOutput>) {
        let replies = node.replies.clone();
        acc.push(ThreadedCommentOutput {
            id: node.id,
            author: node.author,
            time: node.time,
            text: node.text,
            replies: vec![], // Clear replies in flattened version
            depth: node.depth,
        });

        for reply in replies {
            flatten_node(reply, acc);
        }
    }

    let mut result = Vec::new();
    for node in tree {
        flatten_node(node, &mut result);
    }
    result
}

/// Count total comments in a threaded tree
///
/// Recursively counts all comments including nested replies.
/// This is a pure function.
pub fn count_tree_comments(tree: &[ThreadedCommentOutput]) -> usize {
    tree.iter()
        .map(|node| 1 + count_tree_comments(&node.replies))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_timestamp_valid() {
        let timestamp = Some(1609459200); // 2021-01-01 00:00:00 UTC
        let formatted = format_timestamp(timestamp);
        assert_eq!(formatted, Some("2021-01-01 00:00:00 UTC".to_string()));
    }

    #[test]
    fn test_format_timestamp_none() {
        let formatted = format_timestamp(None);
        assert_eq!(formatted, None);
    }

    #[test]
    fn test_calculate_pagination_basic() {
        let (start, end) = calculate_pagination(100, 2, 10).unwrap();
        assert_eq!(start, 10);
        assert_eq!(end, 20);
    }

    #[test]
    fn test_validate_pagination() {
        assert_eq!(validate_pagination(10, 1), Ok(()));
        assert_eq!(validate_pagination(usize::MAX, usize::MAX), Ok(()));
        assert_eq!(
            validate_pagination(0, 1),
            Err("limit must be greater than 0".to_string())
        );
        assert_eq!(
            validate_pagination(10, 0),
            Err("page must be greater than 0 (1-indexed)".to_string())
        );
    }

    #[test]
    fn test_calculate_pagination_rejects_zero_before_arithmetic() {
        for total in [0, 100] {
            for (limit, page) in [(0, 1), (10, 0), (0, 0)] {
                assert_eq!(
                    calculate_pagination(total, page, limit).unwrap_err(),
                    validate_pagination(limit, page).unwrap_err()
                );
            }
        }
    }

    #[test]
    fn test_calculate_pagination_overflow() {
        let error = calculate_pagination(usize::MAX, usize::MAX, 2).unwrap_err();
        assert!(error.contains("is out of range"));
        assert_eq!(
            calculate_pagination(usize::MAX, 2, usize::MAX - 1),
            Ok((usize::MAX - 1, usize::MAX))
        );
    }

    #[test]
    fn test_calculate_pagination_first_page() {
        let (start, end) = calculate_pagination(100, 1, 10).unwrap();
        assert_eq!(start, 0);
        assert_eq!(end, 10);
    }

    #[test]
    fn test_calculate_pagination_last_page() {
        let (start, end) = calculate_pagination(95, 10, 10).unwrap();
        assert_eq!(start, 90);
        assert_eq!(end, 95);
    }

    #[test]
    fn test_calculate_pagination_out_of_bounds() {
        let result = calculate_pagination(100, 20, 10);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Page 20 is out of range"));
    }

    #[test]
    fn test_calculate_pagination_empty() {
        let result = calculate_pagination(0, 1, 10);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("No items available"));
    }

    #[test]
    fn test_calculate_pagination_single_page() {
        let (start, end) = calculate_pagination(5, 1, 10).unwrap();
        assert_eq!(start, 0);
        assert_eq!(end, 5);
    }

    #[test]
    fn test_calculate_pagination_exact_boundary() {
        let (start, end) = calculate_pagination(100, 10, 10).unwrap();
        assert_eq!(start, 90);
        assert_eq!(end, 100);
    }

    #[test]
    fn test_transform_hn_items_single_item() {
        let items = vec![HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("testuser".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: Some("https://example.com".to_string()),
            score: Some(100),
            title: Some("Test Story".to_string()),
            descendants: Some(42),
        }];

        let output = transform_hn_items(items, "top".to_string(), 1, 10, 1);

        assert_eq!(output.story_type, "top");
        assert_eq!(output.items.len(), 1);
        assert_eq!(output.items[0].id, 12345);
        assert_eq!(output.items[0].title, Some("Test Story".to_string()));
        assert_eq!(output.items[0].author, Some("testuser".to_string()));
        assert_eq!(output.items[0].score, Some(100));
        assert_eq!(output.items[0].comments, Some(42));
        assert_eq!(output.pagination.current_page, 1);
        assert_eq!(output.pagination.total_pages, 1);
        assert_eq!(output.pagination.total_items, 1);
        assert!(output.pagination.next_page_command.is_none());
        assert!(output.pagination.prev_page_command.is_none());
    }

    #[test]
    fn test_transform_hn_items_multiple_items() {
        let items = vec![
            HnItem {
                id: 1,
                item_type: "story".to_string(),
                by: Some("user1".to_string()),
                time: Some(1609459200),
                text: None,
                dead: None,
                deleted: None,
                parent: None,
                kids: None,
                url: Some("https://example1.com".to_string()),
                score: Some(50),
                title: Some("Story 1".to_string()),
                descendants: Some(10),
            },
            HnItem {
                id: 2,
                item_type: "story".to_string(),
                by: Some("user2".to_string()),
                time: Some(1609459300),
                text: None,
                dead: None,
                deleted: None,
                parent: None,
                kids: None,
                url: Some("https://example2.com".to_string()),
                score: Some(75),
                title: Some("Story 2".to_string()),
                descendants: Some(20),
            },
        ];

        let output = transform_hn_items(items, "new".to_string(), 1, 10, 2);

        assert_eq!(output.items.len(), 2);
        assert_eq!(output.items[0].id, 1);
        assert_eq!(output.items[1].id, 2);
    }

    #[test]
    fn test_transform_hn_items_empty() {
        let items: Vec<HnItem> = vec![];
        let output = transform_hn_items(items, "best".to_string(), 1, 10, 0);

        assert_eq!(output.items.len(), 0);
        assert_eq!(output.pagination.total_items, 0);
        assert_eq!(output.pagination.total_pages, 0);
    }

    #[test]
    fn test_transform_hn_items_missing_optional_fields() {
        let items = vec![HnItem {
            id: 999,
            item_type: "story".to_string(),
            by: None,
            time: None,
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: None,
            title: None,
            descendants: None,
        }];

        let output = transform_hn_items(items, "ask".to_string(), 1, 10, 1);

        assert_eq!(output.items[0].id, 999);
        assert_eq!(output.items[0].title, None);
        assert_eq!(output.items[0].author, None);
        assert_eq!(output.items[0].score, None);
        assert_eq!(output.items[0].url, None);
        assert_eq!(output.items[0].time, None);
        assert_eq!(output.items[0].comments, None);
    }

    #[test]
    fn test_transform_hn_items_first_page_no_prev() {
        let items = vec![HnItem {
            id: 1,
            item_type: "story".to_string(),
            by: Some("user".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(10),
            title: Some("Story".to_string()),
            descendants: None,
        }];

        let output = transform_hn_items(items, "top".to_string(), 1, 10, 50);

        assert_eq!(output.pagination.current_page, 1);
        assert!(output.pagination.prev_page_command.is_none());
        assert!(output.pagination.next_page_command.is_some());
        assert_eq!(
            output.pagination.next_page_command.unwrap(),
            "mcptools hn list top --page 2"
        );
    }

    #[test]
    fn test_transform_hn_items_last_page_no_next() {
        let items = vec![HnItem {
            id: 1,
            item_type: "story".to_string(),
            by: Some("user".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(10),
            title: Some("Story".to_string()),
            descendants: None,
        }];

        let output = transform_hn_items(items, "show".to_string(), 5, 10, 50);

        assert_eq!(output.pagination.current_page, 5);
        assert!(output.pagination.next_page_command.is_none());
        assert!(output.pagination.prev_page_command.is_some());
        assert_eq!(
            output.pagination.prev_page_command.unwrap(),
            "mcptools hn list show --page 4"
        );
    }

    #[test]
    fn test_transform_hn_items_middle_page_both_commands() {
        let items = vec![HnItem {
            id: 1,
            item_type: "story".to_string(),
            by: Some("user".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(10),
            title: Some("Story".to_string()),
            descendants: None,
        }];

        let output = transform_hn_items(items, "job".to_string(), 3, 10, 100);

        assert_eq!(output.pagination.current_page, 3);
        assert_eq!(output.pagination.total_pages, 10);
        assert!(output.pagination.next_page_command.is_some());
        assert!(output.pagination.prev_page_command.is_some());
        assert_eq!(
            output.pagination.next_page_command.unwrap(),
            "mcptools hn list job --page 4"
        );
        assert_eq!(
            output.pagination.prev_page_command.unwrap(),
            "mcptools hn list job --page 2"
        );
    }

    #[test]
    fn test_transform_hn_items_different_story_types() {
        let items = vec![HnItem {
            id: 1,
            item_type: "story".to_string(),
            by: Some("user".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(10),
            title: Some("Story".to_string()),
            descendants: None,
        }];

        let story_types = vec!["top", "new", "best", "ask", "show", "job"];

        for story_type in story_types {
            let output = transform_hn_items(items.clone(), story_type.to_string(), 1, 10, 1);
            assert_eq!(output.story_type, story_type);
        }
    }

    #[test]
    fn test_strip_html_tags() {
        let html = "<p>Hello <strong>world</strong></p>";
        let stripped = strip_html(html);
        assert_eq!(stripped, "Hello world");
    }

    #[test]
    fn test_strip_html_entities() {
        let html = "1 &lt; 2 &amp; 3 &gt; 0 &quot;test&quot; &#x27;yes&#x27; &#x2F;path";
        let stripped = strip_html(html);
        assert_eq!(stripped, "1 < 2 & 3 > 0 \"test\" 'yes' /path");
    }

    #[test]
    fn test_strip_html_complex() {
        let html = "<p>First paragraph &amp; some <em>emphasis</em></p><p>Second paragraph with &lt;code&gt;</p>";
        let stripped = strip_html(html);
        assert_eq!(
            stripped,
            "First paragraph & some emphasis\n\nSecond paragraph with <code>"
        );
    }

    #[test]
    fn test_strip_html_separates_paragraphs() {
        for (html, expected) in [
            ("One.<p>Two.<p>Three.", "One.\n\nTwo.\n\nThree."),
            ("<p>One.</p>\n<p>Two.</p>\n", "One.\n\nTwo."),
            ("<p></p><p>One.<p><p>Two.<p>", "One.\n\nTwo."),
            ("One.<P class=\"x\">Two.", "One.\n\nTwo."),
            (
                "One.<p><pre><code>  a\n    b\n</code></pre>\nTwo.",
                "One.\n\n  a\n    b\n\nTwo.",
            ),
            ("<pre><code>  a\n</code></pre>", "  a"),
        ] {
            assert_eq!(strip_html(html), expected, "input: {html:?}");
        }
    }

    #[test]
    fn test_strip_html_keeps_escaped_tags_literal() {
        assert_eq!(
            strip_html("Use &lt;p&gt; and &lt;b&gt;.<p>Done."),
            "Use <p> and <b>.\n\nDone."
        );
    }

    #[test]
    fn test_transform_comments_single() {
        let comments = vec![HnItem {
            id: 100,
            item_type: "comment".to_string(),
            by: Some("commenter".to_string()),
            time: Some(1609459200),
            text: Some("<p>Great post!</p>".to_string()),
            dead: None,
            deleted: None,
            parent: Some(99),
            kids: Some(vec![101, 102]),
            url: None,
            score: None,
            title: None,
            descendants: None,
        }];

        let outputs = transform_comments(comments);

        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].id, 100);
        assert_eq!(outputs[0].author, Some("commenter".to_string()));
        assert_eq!(outputs[0].time, Some("2021-01-01 00:00:00 UTC".to_string()));
        assert_eq!(outputs[0].text, Some("Great post!".to_string()));
        assert_eq!(outputs[0].replies_count, 2);
    }

    #[test]
    fn test_transform_comments_multiple() {
        let comments = vec![
            HnItem {
                id: 100,
                item_type: "comment".to_string(),
                by: Some("user1".to_string()),
                time: Some(1609459200),
                text: Some("First comment".to_string()),
                dead: None,
                deleted: None,
                parent: Some(99),
                kids: Some(vec![101]),
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 102,
                item_type: "comment".to_string(),
                by: Some("user2".to_string()),
                time: Some(1609459300),
                text: Some("Second comment".to_string()),
                dead: None,
                deleted: None,
                parent: Some(99),
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
        ];

        let outputs = transform_comments(comments);

        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].id, 100);
        assert_eq!(outputs[0].replies_count, 1);
        assert_eq!(outputs[1].id, 102);
        assert_eq!(outputs[1].replies_count, 0);
    }

    #[test]
    fn test_transform_comments_missing_fields() {
        let comments = vec![HnItem {
            id: 100,
            item_type: "comment".to_string(),
            by: None,
            time: None,
            text: None,
            dead: None,
            deleted: None,
            parent: Some(99),
            kids: None,
            url: None,
            score: None,
            title: None,
            descendants: None,
        }];

        let outputs = transform_comments(comments);

        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].id, 100);
        assert_eq!(outputs[0].author, None);
        assert_eq!(outputs[0].time, None);
        assert_eq!(outputs[0].text, None);
        assert_eq!(outputs[0].replies_count, 0);
    }

    #[test]
    fn test_build_post_output_full() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: Some("<p>Story text</p>".to_string()),
            dead: None,
            deleted: None,
            parent: None,
            kids: Some(vec![100, 101, 102]),
            url: Some("https://example.com".to_string()),
            score: Some(250),
            title: Some("Test Story".to_string()),
            descendants: Some(50),
        };

        let comments = vec![
            CommentOutput {
                id: 100,
                author: Some("user1".to_string()),
                time: Some("2021-01-01 00:10:00 UTC".to_string()),
                text: Some("First comment".to_string()),
                replies_count: 2,
            },
            CommentOutput {
                id: 101,
                author: Some("user2".to_string()),
                time: Some("2021-01-01 00:20:00 UTC".to_string()),
                text: Some("Second comment".to_string()),
                replies_count: 0,
            },
        ];

        let output = build_post_output(item, comments, 1, 10, 50);

        assert_eq!(output.id, 12345);
        assert_eq!(output.title, Some("Test Story".to_string()));
        assert_eq!(output.url, Some("https://example.com".to_string()));
        assert_eq!(output.author, Some("author".to_string()));
        assert_eq!(output.score, Some(250));
        assert_eq!(output.time, Some("2021-01-01 00:00:00 UTC".to_string()));
        assert_eq!(output.text, Some("Story text".to_string()));
        assert_eq!(output.total_comments, Some(50));
        assert_eq!(output.comments.len(), 2);
        assert_eq!(output.pagination.current_page, 1);
        assert_eq!(output.pagination.total_pages, 5);
        assert_eq!(output.pagination.total_comments, 50);
        assert_eq!(output.pagination.limit, 10);
    }

    #[test]
    fn test_build_post_output_minimal() {
        let item = HnItem {
            id: 999,
            item_type: "story".to_string(),
            by: None,
            time: None,
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: None,
            title: None,
            descendants: None,
        };

        let output = build_post_output(item, vec![], 1, 10, 0);

        assert_eq!(output.id, 999);
        assert_eq!(output.title, None);
        assert_eq!(output.url, None);
        assert_eq!(output.author, None);
        assert_eq!(output.score, None);
        assert_eq!(output.time, None);
        assert_eq!(output.text, None);
        assert_eq!(output.total_comments, None);
        assert_eq!(output.comments.len(), 0);
        assert_eq!(output.pagination.total_comments, 0);
        assert_eq!(output.pagination.total_pages, 0);
    }

    #[test]
    fn test_build_post_output_first_page() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: Some(vec![100, 101]),
            url: None,
            score: Some(100),
            title: Some("Test".to_string()),
            descendants: Some(50),
        };

        let output = build_post_output(item, vec![], 1, 10, 50);

        assert_eq!(output.pagination.current_page, 1);
        assert_eq!(output.pagination.total_pages, 5);
        assert!(output.pagination.prev_page_command.is_none());
        assert!(output.pagination.next_page_command.is_some());
        assert_eq!(
            output.pagination.next_page_command.unwrap(),
            "mcptools hn read 12345 --page 2"
        );
    }

    #[test]
    fn test_build_post_output_last_page() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(100),
            title: Some("Test".to_string()),
            descendants: Some(50),
        };

        let output = build_post_output(item, vec![], 5, 10, 50);

        assert_eq!(output.pagination.current_page, 5);
        assert_eq!(output.pagination.total_pages, 5);
        assert!(output.pagination.next_page_command.is_none());
        assert!(output.pagination.prev_page_command.is_some());
        assert_eq!(
            output.pagination.prev_page_command.unwrap(),
            "mcptools hn read 12345 --page 4"
        );
    }

    #[test]
    fn test_build_post_output_middle_page() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(100),
            title: Some("Test".to_string()),
            descendants: Some(50),
        };

        let output = build_post_output(item, vec![], 3, 10, 50);

        assert_eq!(output.pagination.current_page, 3);
        assert_eq!(output.pagination.total_pages, 5);
        assert!(output.pagination.next_page_command.is_some());
        assert!(output.pagination.prev_page_command.is_some());
        assert_eq!(
            output.pagination.next_page_command.unwrap(),
            "mcptools hn read 12345 --page 4"
        );
        assert_eq!(
            output.pagination.prev_page_command.unwrap(),
            "mcptools hn read 12345 --page 2"
        );
    }

    #[test]
    fn test_build_post_output_single_page() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(100),
            title: Some("Test".to_string()),
            descendants: Some(5),
        };

        let output = build_post_output(item, vec![], 1, 10, 5);

        assert_eq!(output.pagination.current_page, 1);
        assert_eq!(output.pagination.total_pages, 1);
        assert!(output.pagination.next_page_command.is_none());
        assert!(output.pagination.prev_page_command.is_none());
    }

    #[test]
    fn test_build_post_output_empty_comments() {
        let item = HnItem {
            id: 12345,
            item_type: "story".to_string(),
            by: Some("author".to_string()),
            time: Some(1609459200),
            text: None,
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: Some(100),
            title: Some("Test".to_string()),
            descendants: Some(0),
        };

        let output = build_post_output(item, vec![], 1, 10, 0);

        assert_eq!(output.comments.len(), 0);
        assert_eq!(output.pagination.total_comments, 0);
        assert_eq!(output.pagination.total_pages, 0);
        assert!(output.pagination.next_page_command.is_none());
        assert!(output.pagination.prev_page_command.is_none());
    }

    #[test]
    fn test_build_comment_tree_single_root() {
        let items = vec![HnItem {
            id: 100,
            item_type: "comment".to_string(),
            by: Some("user1".to_string()),
            time: Some(1609459200),
            text: Some("<p>Root comment</p>".to_string()),
            dead: None,
            deleted: None,
            parent: None,
            kids: None,
            url: None,
            score: None,
            title: None,
            descendants: None,
        }];

        let tree = build_comment_tree(items, 0);

        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].id, 100);
        assert_eq!(tree[0].author, Some("user1".to_string()));
        assert_eq!(tree[0].text, Some("Root comment".to_string()));
        assert_eq!(tree[0].replies.len(), 0);
        assert_eq!(tree[0].depth, 0);
    }

    #[test]
    fn test_build_comment_tree_with_replies() {
        let items = vec![
            HnItem {
                id: 100,
                item_type: "comment".to_string(),
                by: Some("user1".to_string()),
                time: Some(1609459200),
                text: Some("Root comment".to_string()),
                dead: None,
                deleted: None,
                parent: None,
                kids: Some(vec![101, 102]),
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 101,
                item_type: "comment".to_string(),
                by: Some("user2".to_string()),
                time: Some(1609459300),
                text: Some("First reply".to_string()),
                dead: None,
                deleted: None,
                parent: Some(100),
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 102,
                item_type: "comment".to_string(),
                by: Some("user3".to_string()),
                time: Some(1609459400),
                text: Some("Second reply".to_string()),
                dead: None,
                deleted: None,
                parent: Some(100),
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
        ];

        let tree = build_comment_tree(items, 0);

        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].id, 100);
        assert_eq!(tree[0].replies.len(), 2);
        assert_eq!(tree[0].replies[0].id, 101);
        assert_eq!(tree[0].replies[0].depth, 1);
        assert_eq!(tree[0].replies[1].id, 102);
        assert_eq!(tree[0].replies[1].depth, 1);
    }

    #[test]
    fn test_build_comment_tree_nested() {
        let items = vec![
            HnItem {
                id: 100,
                item_type: "comment".to_string(),
                by: Some("user1".to_string()),
                time: Some(1609459200),
                text: Some("Root".to_string()),
                dead: None,
                deleted: None,
                parent: None,
                kids: Some(vec![101]),
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 101,
                item_type: "comment".to_string(),
                by: Some("user2".to_string()),
                time: Some(1609459300),
                text: Some("Level 1".to_string()),
                dead: None,
                deleted: None,
                parent: Some(100),
                kids: Some(vec![102]),
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 102,
                item_type: "comment".to_string(),
                by: Some("user3".to_string()),
                time: Some(1609459400),
                text: Some("Level 2".to_string()),
                dead: None,
                deleted: None,
                parent: Some(101),
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
        ];

        let tree = build_comment_tree(items, 0);

        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].id, 100);
        assert_eq!(tree[0].depth, 0);
        assert_eq!(tree[0].replies.len(), 1);
        assert_eq!(tree[0].replies[0].id, 101);
        assert_eq!(tree[0].replies[0].depth, 1);
        assert_eq!(tree[0].replies[0].replies.len(), 1);
        assert_eq!(tree[0].replies[0].replies[0].id, 102);
        assert_eq!(tree[0].replies[0].replies[0].depth, 2);
    }

    #[test]
    fn test_build_comment_tree_multiple_roots() {
        let items = vec![
            HnItem {
                id: 100,
                item_type: "comment".to_string(),
                by: Some("user1".to_string()),
                time: Some(1609459200),
                text: Some("First root".to_string()),
                dead: None,
                deleted: None,
                parent: None,
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
            HnItem {
                id: 200,
                item_type: "comment".to_string(),
                by: Some("user2".to_string()),
                time: Some(1609459300),
                text: Some("Second root".to_string()),
                dead: None,
                deleted: None,
                parent: None,
                kids: None,
                url: None,
                score: None,
                title: None,
                descendants: None,
            },
        ];

        let tree = build_comment_tree(items, 0);

        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].id, 100);
        assert_eq!(tree[1].id, 200);
        assert_eq!(tree[0].depth, 0);
        assert_eq!(tree[1].depth, 0);
    }

    #[test]
    fn test_build_comment_tree_orphaned_parent() {
        // Test case where parent is not in the item list
        let items = vec![HnItem {
            id: 101,
            item_type: "comment".to_string(),
            by: Some("user1".to_string()),
            time: Some(1609459200),
            text: Some("Orphaned comment".to_string()),
            dead: None,
            deleted: None,
            parent: Some(100), // Parent 100 doesn't exist in items
            kids: None,
            url: None,
            score: None,
            title: None,
            descendants: None,
        }];

        let tree = build_comment_tree(items, 0);

        // Should treat as root since parent is missing
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].id, 101);
        assert_eq!(tree[0].depth, 0);
    }

    #[test]
    fn test_flatten_comment_tree_single() {
        let tree = vec![ThreadedCommentOutput {
            id: 100,
            author: Some("user1".to_string()),
            time: Some("2021-01-01 00:00:00 UTC".to_string()),
            text: Some("Comment".to_string()),
            replies: vec![],
            depth: 0,
        }];

        let flattened = flatten_comment_tree(tree);

        assert_eq!(flattened.len(), 1);
        assert_eq!(flattened[0].id, 100);
        assert_eq!(flattened[0].replies.len(), 0);
    }

    #[test]
    fn test_flatten_comment_tree_nested() {
        let tree = vec![ThreadedCommentOutput {
            id: 100,
            author: Some("user1".to_string()),
            time: Some("2021-01-01 00:00:00 UTC".to_string()),
            text: Some("Root".to_string()),
            replies: vec![
                ThreadedCommentOutput {
                    id: 101,
                    author: Some("user2".to_string()),
                    time: Some("2021-01-01 00:01:00 UTC".to_string()),
                    text: Some("Reply 1".to_string()),
                    replies: vec![],
                    depth: 1,
                },
                ThreadedCommentOutput {
                    id: 102,
                    author: Some("user3".to_string()),
                    time: Some("2021-01-01 00:02:00 UTC".to_string()),
                    text: Some("Reply 2".to_string()),
                    replies: vec![],
                    depth: 1,
                },
            ],
            depth: 0,
        }];

        let flattened = flatten_comment_tree(tree);

        assert_eq!(flattened.len(), 3);
        assert_eq!(flattened[0].id, 100);
        assert_eq!(flattened[0].depth, 0);
        assert_eq!(flattened[1].id, 101);
        assert_eq!(flattened[1].depth, 1);
        assert_eq!(flattened[2].id, 102);
        assert_eq!(flattened[2].depth, 1);
        // All replies should be cleared in flattened version
        assert_eq!(flattened[0].replies.len(), 0);
        assert_eq!(flattened[1].replies.len(), 0);
        assert_eq!(flattened[2].replies.len(), 0);
    }

    #[test]
    fn test_flatten_comment_tree_deeply_nested() {
        let tree = vec![ThreadedCommentOutput {
            id: 100,
            author: Some("user1".to_string()),
            time: Some("2021-01-01 00:00:00 UTC".to_string()),
            text: Some("Root".to_string()),
            replies: vec![ThreadedCommentOutput {
                id: 101,
                author: Some("user2".to_string()),
                time: Some("2021-01-01 00:01:00 UTC".to_string()),
                text: Some("Level 1".to_string()),
                replies: vec![ThreadedCommentOutput {
                    id: 102,
                    author: Some("user3".to_string()),
                    time: Some("2021-01-01 00:02:00 UTC".to_string()),
                    text: Some("Level 2".to_string()),
                    replies: vec![],
                    depth: 2,
                }],
                depth: 1,
            }],
            depth: 0,
        }];

        let flattened = flatten_comment_tree(tree);

        assert_eq!(flattened.len(), 3);
        assert_eq!(flattened[0].id, 100);
        assert_eq!(flattened[0].depth, 0);
        assert_eq!(flattened[1].id, 101);
        assert_eq!(flattened[1].depth, 1);
        assert_eq!(flattened[2].id, 102);
        assert_eq!(flattened[2].depth, 2);
    }

    #[test]
    fn test_count_tree_comments_empty() {
        let tree: Vec<ThreadedCommentOutput> = vec![];
        let count = count_tree_comments(&tree);
        assert_eq!(count, 0);
    }

    #[test]
    fn test_count_tree_comments_single() {
        let tree = vec![ThreadedCommentOutput {
            id: 100,
            author: Some("user1".to_string()),
            time: Some("2021-01-01 00:00:00 UTC".to_string()),
            text: Some("Comment".to_string()),
            replies: vec![],
            depth: 0,
        }];

        let count = count_tree_comments(&tree);
        assert_eq!(count, 1);
    }

    #[test]
    fn test_count_tree_comments_nested() {
        let tree = vec![ThreadedCommentOutput {
            id: 100,
            author: Some("user1".to_string()),
            time: Some("2021-01-01 00:00:00 UTC".to_string()),
            text: Some("Root".to_string()),
            replies: vec![
                ThreadedCommentOutput {
                    id: 101,
                    author: Some("user2".to_string()),
                    time: Some("2021-01-01 00:01:00 UTC".to_string()),
                    text: Some("Reply 1".to_string()),
                    replies: vec![],
                    depth: 1,
                },
                ThreadedCommentOutput {
                    id: 102,
                    author: Some("user3".to_string()),
                    time: Some("2021-01-01 00:02:00 UTC".to_string()),
                    text: Some("Reply 2".to_string()),
                    replies: vec![ThreadedCommentOutput {
                        id: 103,
                        author: Some("user4".to_string()),
                        time: Some("2021-01-01 00:03:00 UTC".to_string()),
                        text: Some("Nested reply".to_string()),
                        replies: vec![],
                        depth: 2,
                    }],
                    depth: 1,
                },
            ],
            depth: 0,
        }];

        let count = count_tree_comments(&tree);
        assert_eq!(count, 4); // 100, 101, 102, 103
    }

    #[test]
    fn test_count_tree_comments_multiple_roots() {
        let tree = vec![
            ThreadedCommentOutput {
                id: 100,
                author: Some("user1".to_string()),
                time: Some("2021-01-01 00:00:00 UTC".to_string()),
                text: Some("Root 1".to_string()),
                replies: vec![ThreadedCommentOutput {
                    id: 101,
                    author: Some("user2".to_string()),
                    time: Some("2021-01-01 00:01:00 UTC".to_string()),
                    text: Some("Reply".to_string()),
                    replies: vec![],
                    depth: 1,
                }],
                depth: 0,
            },
            ThreadedCommentOutput {
                id: 200,
                author: Some("user3".to_string()),
                time: Some("2021-01-01 00:02:00 UTC".to_string()),
                text: Some("Root 2".to_string()),
                replies: vec![],
                depth: 0,
            },
        ];

        let count = count_tree_comments(&tree);
        assert_eq!(count, 3); // 100, 101, 200
    }
}
