use html2md::tables::TableHandler;
use html2md::{Handle, NodeData, StructuredPrinter, TagHandler, TagHandlerFactory};
use regex::Regex;
use reqwest::Url;
use schemars::{JsonSchema, Schema};
use scraper::{ElementRef, Html, Selector as CssSelector};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

mod render;
pub use render::{render_filename, render_markdown_html, RenderArgs, RenderAssets, RenderOutput};

pub const MIN_CHROME_MAJOR: u32 = 156;

pub fn parse_chrome_major(version: &str) -> Result<u32, String> {
    let version = [
        "Google Chrome for Testing ",
        "Google Chrome ",
        "Chromium ",
        "HeadlessChrome/",
        "Chrome/",
    ]
    .into_iter()
    .find_map(|prefix| version.trim().strip_prefix(prefix))
    .and_then(|version| version.split_ascii_whitespace().next())
    .ok_or_else(|| "Cannot parse Chrome version".to_string())?;
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() != 4
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err("Cannot parse Chrome version".to_string());
    }
    parts[0]
        .parse()
        .map_err(|_| "Cannot parse Chrome version".to_string())
}

pub fn validate_chrome_major(major: u32) -> Result<(), String> {
    if major < MIN_CHROME_MAJOR {
        Err(format!(
            "Chrome {major} is unsupported. Upgrade Chrome to current stable (Chrome {MIN_CHROME_MAJOR} or newer). CHROME=<path> selects a binary."
        ))
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownHeading {
    pub level: usize,
    pub text: String,
    pub char_offset: usize,
}

pub fn extract_headings(markdown: &str) -> Vec<MarkdownHeading> {
    let atx = Regex::new(r"^(#{1,6})\s+(.+)$").unwrap();
    let fence_line = Regex::new(r"^ {0,3}(`{3,}|~{3,})(.*)$").unwrap();
    let underline = Regex::new(r"^ {0,3}(=+|-+)\s*$").unwrap();
    let mut headings = Vec::new();
    let mut fence = None;
    let mut candidate: Option<(&str, usize)> = None;
    let mut char_position = 0;

    for chunk in markdown.split_inclusive('\n') {
        let offset = char_position;
        char_position += chunk.chars().count();
        let line = chunk
            .strip_suffix('\n')
            .map_or(chunk, |line| line.strip_suffix('\r').unwrap_or(line));
        let fence_match = fence_line.captures(line);

        if let Some((opening_char, opening_length)) = fence {
            if fence_match.is_some_and(|caps| {
                let run = &caps[1];
                run.as_bytes()[0] == opening_char
                    && run.len() >= opening_length
                    && caps[2].trim().is_empty()
            }) {
                fence = None;
            }
            continue;
        }

        if let Some(caps) = fence_match {
            let run = &caps[1];
            fence = Some((run.as_bytes()[0], run.len()));
            candidate = None;
        } else if let Some(caps) = atx.captures(line) {
            headings.push(MarkdownHeading {
                level: caps[1].len(),
                text: caps[2].trim().to_string(),
                char_offset: offset,
            });
            candidate = None;
        } else if let Some(caps) = underline.captures(line) {
            if let Some((text, char_offset)) = candidate.take() {
                headings.push(MarkdownHeading {
                    level: if caps[1].starts_with('=') { 1 } else { 2 },
                    text: text.to_string(),
                    char_offset,
                });
            }
        } else if line.trim().is_empty() {
            candidate = None;
        } else {
            candidate = Some((
                line.trim(),
                offset + line.chars().take_while(|c| c.is_whitespace()).count(),
            ));
        }
    }

    headings
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectionStrategy {
    First,
    Last,
    All,
    N,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MdPaginationInfo {
    pub current_page: usize,
    pub total_pages: usize,
    pub total_characters: usize,
    pub limit: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FetchOutput {
    pub url: String,
    pub title: Option<String>,
    pub content: String,
    pub html_length: usize,
    pub fetch_time_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector_used: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elements_found: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy_applied: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_content: Option<MainContentChoice>,
    pub pagination: MdPaginationInfo,
}

#[derive(Debug, Clone)]
pub struct ProcessedContent {
    pub content: String,
    pub selector_used: Option<String>,
    pub elements_found: Option<usize>,
    pub strategy_applied: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaginationResult {
    pub start_offset: usize,
    pub end_offset: usize,
    pub current_page: usize,
    pub pagination_info: MdPaginationInfo,
}

pub fn clean_html(html: &str) -> String {
    let mut document = Html::parse_document(html);
    let selector = CssSelector::parse("*").expect("universal CSS selector");
    let removed: Vec<_> = document
        .select(&selector)
        .filter(|element| {
            let node = element.value();
            matches!(node.name(), "script" | "style") || node.attr("data-mcptools-hidden").is_some()
        })
        .map(|element| element.id())
        .collect();
    for id in removed {
        if let Some(mut node) = document.tree.get_mut(id) {
            node.detach();
        }
    }
    document.html()
}

pub fn validate_document_status(status: u16) -> Result<(), String> {
    if (400..600).contains(&status) {
        Err(format!("Document request failed with HTTP {status}"))
    } else {
        Ok(())
    }
}

/// Apply CSS selector to HTML and return filtered HTML and count of elements found
pub fn apply_selector(
    html: &str,
    selector_str: &str,
    strategy: &SelectionStrategy,
    index: Option<usize>,
) -> Result<(String, usize), String> {
    let document = Html::parse_document(html);

    let selector = CssSelector::parse(selector_str)
        .map_err(|e| format!("Invalid CSS selector '{selector_str}': {e:?}"))?;

    let elements: Vec<_> = document.select(&selector).collect();
    let count = elements.len();

    if count == 0 {
        return Err(format!(
            "No elements found matching selector: '{selector_str}'"
        ));
    }

    let selected_html = match strategy {
        SelectionStrategy::First => elements
            .first()
            .map(|el| el.html())
            .ok_or_else(|| "No first element found".to_string())?,
        SelectionStrategy::Last => elements
            .last()
            .map(|el| el.html())
            .ok_or_else(|| "No last element found".to_string())?,
        SelectionStrategy::All => elements
            .iter()
            .map(|el| el.html())
            .collect::<Vec<_>>()
            .join("\n"),
        SelectionStrategy::N => {
            let idx = index.ok_or_else(|| "Index required for 'n' strategy".to_string())?;
            elements
                .get(idx)
                .map(|el| el.html())
                .ok_or_else(|| format!("Index {idx} out of bounds (found {count} elements)"))?
        }
    };

    Ok((selected_html, count))
}

fn code_language(tag: &Handle) -> Option<String> {
    html2md::common::get_tag_attr(tag, "class").and_then(|classes| {
        classes.split_ascii_whitespace().find_map(|class| {
            class
                .strip_prefix("language-")
                .or_else(|| class.strip_prefix("lang-"))
                .filter(|language| {
                    !language.is_empty()
                        && language.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '.' | '#')
                        })
                })
                .map(str::to_string)
        })
    })
}

fn normalize_code_language(tag: &Handle) {
    let source = tag
        .children
        .borrow()
        .iter()
        .filter(|child| {
            matches!(&child.data, NodeData::Element { name, .. } if name.local.as_ref() == "code")
        })
        .find_map(|child| code_language(child).map(|language| (child.clone(), language)))
        .or_else(|| code_language(tag).map(|language| (tag.clone(), language)));
    let mut data = tag.data.clone();
    if let NodeData::Element { name, attrs, .. } = &mut data {
        name.local = "code".into();
        let class = source.and_then(|(source, language)| {
            let NodeData::Element { attrs, .. } = &source.data else {
                return None;
            };
            attrs
                .borrow()
                .iter()
                .find(|attr| attr.name.local.as_ref() == "class")
                .cloned()
                .map(|mut attr| {
                    attr.value = format!("language-{language}").into();
                    attr
                })
        });
        *attrs.get_mut() = class.into_iter().collect();
    }
    let code = <Handle as std::ops::Deref>::Target::new(data);
    *code.children.borrow_mut() = std::mem::take(&mut *tag.children.borrow_mut());
    tag.children.borrow_mut().push(code);
}

fn html_to_markdown(html: &str, page_url: &str) -> Result<String, String> {
    let base_url = Url::parse(page_url).map_err(|e| format!("Invalid page URL: {e}"))?;
    let mut handlers: HashMap<String, Box<dyn TagHandlerFactory>> = HashMap::new();
    handlers.insert(
        "html".to_string(),
        Box::new(move || PageDocumentHandler {
            base_url: base_url.clone(),
        }),
    );
    handlers.insert(
        "table".to_string(),
        Box::new(|| LayoutTableHandler { flattened: false }),
    );
    handlers.insert("tr".to_string(), Box::new(|| BoundaryHandler("\n\n")));
    for cell in ["td", "th"] {
        handlers.insert(cell.to_string(), Box::new(|| BoundaryHandler(" ")));
    }
    Ok(html2md::parse_html_custom(html, &handlers))
}

fn prepare_html(tag: &Handle, base_url: &Url) {
    if let NodeData::Element { name, attrs, .. } = &tag.data {
        if name.local.as_ref() == "pre" {
            normalize_code_language(tag);
            return;
        }
        let attribute = match name.local.as_ref() {
            "a" => Some("href"),
            "img" => Some("src"),
            _ => None,
        };
        for attr in attrs.borrow_mut().iter_mut() {
            if attribute == Some(attr.name.local.as_ref()) && Url::parse(&attr.value).is_err() {
                if let Ok(url) = base_url.join(&attr.value) {
                    attr.value = url.as_str().into();
                }
            }
        }
    }
    for child in tag.children.borrow().iter() {
        prepare_html(child, base_url);
    }
}

struct PageDocumentHandler {
    base_url: Url,
}

impl TagHandler for PageDocumentHandler {
    fn handle(&mut self, tag: &Handle, _printer: &mut StructuredPrinter) {
        prepare_html(tag, &self.base_url);
    }

    fn after_handle(&mut self, _printer: &mut StructuredPrinter) {}
}

fn count_descendants(tag: &Handle, name: &str) -> usize {
    tag.children
        .borrow()
        .iter()
        .map(|child| {
            let matches = matches!(&child.data, NodeData::Element { name: tag_name, .. } if tag_name.local.as_ref() == name);
            usize::from(matches) + count_descendants(child, name)
        })
        .sum()
}

fn is_layout_table(table: &Handle, inside_layout_table: bool) -> bool {
    count_descendants(table, "table") > 0
        || (inside_layout_table && count_descendants(table, "tr") < 2)
}

struct LayoutTableHandler {
    flattened: bool,
}

impl TagHandler for LayoutTableHandler {
    fn handle(&mut self, tag: &Handle, printer: &mut StructuredPrinter) {
        let inside_layout_table = printer.parent_chain.iter().any(|parent| parent == "table");
        self.flattened = is_layout_table(tag, inside_layout_table);
        if self.flattened {
            printer.append_str("\n\n");
        } else {
            TableHandler.handle(tag, printer);
        }
    }

    fn after_handle(&mut self, printer: &mut StructuredPrinter) {
        if self.flattened {
            printer.append_str("\n\n");
        }
    }

    fn skip_descendants(&self) -> bool {
        !self.flattened
    }
}

struct BoundaryHandler(&'static str);

impl TagHandler for BoundaryHandler {
    fn handle(&mut self, _tag: &Handle, _printer: &mut StructuredPrinter) {}

    fn after_handle(&mut self, printer: &mut StructuredPrinter) {
        printer.append_str(self.0);
    }
}

pub fn process_html_content(
    html: String,
    page_url: &str,
    selector: Option<String>,
    strategy: SelectionStrategy,
    index: Option<usize>,
    raw_html: bool,
) -> Result<ProcessedContent, String> {
    let html = clean_html(&html);
    let (filtered_html, selector_used, elements_found, strategy_applied) =
        if let Some(ref sel) = selector {
            let (filtered, count) = apply_selector(&html, sel, &strategy, index)?;
            let strategy_desc = match strategy {
                SelectionStrategy::First => "first".to_string(),
                SelectionStrategy::Last => "last".to_string(),
                SelectionStrategy::All => "all".to_string(),
                SelectionStrategy::N => format!("nth (index: {})", index.unwrap_or(0)),
            };
            (
                filtered,
                Some(sel.clone()),
                Some(count),
                Some(strategy_desc),
            )
        } else {
            (html, None, None, None)
        };

    let content = if raw_html {
        filtered_html
    } else {
        html_to_markdown(&filtered_html, page_url)?
    };

    Ok(ProcessedContent {
        content,
        selector_used,
        elements_found,
        strategy_applied,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandmarkRule {
    ArticleBody,
    Article,
    Main,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FullPageReason {
    NoUniqueLandmark,
    TooLittleText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[schemars(transform = tagged_union_as_any_of)]
pub enum MainContentChoice {
    Landmark { rule: LandmarkRule, element: String },
    FullPage { reason: FullPageReason },
}

fn tagged_union_as_any_of(schema: &mut Schema) {
    let Some(Value::Array(mut variants)) = schema.remove("oneOf") else {
        return;
    };
    for variant in &mut variants {
        if let Some(tag) = variant
            .pointer_mut("/properties/outcome")
            .and_then(Value::as_object_mut)
        {
            if let Some(value) = tag.remove("const") {
                tag.insert("enum".to_string(), Value::Array(vec![value]));
            }
        }
    }
    schema.insert("anyOf".to_string(), Value::Array(variants));
}

#[derive(Debug, Clone)]
pub struct MainContentPage {
    pub content: String,
    pub choice: MainContentChoice,
}

const MAIN_CONTENT_MIN_PERCENT: usize = 50;

const LANDMARK_RULES: [(LandmarkRule, &str); 3] = [
    (LandmarkRule::ArticleBody, "[itemprop=articleBody]"),
    (LandmarkRule::Article, "article"),
    (LandmarkRule::Main, "main, [role=main]"),
];

pub fn process_main_content(
    html: String,
    page_url: &str,
    raw_html: bool,
) -> Result<MainContentPage, String> {
    let cleaned = clean_html(&html);
    let (picked, choice) = select_main_content(&Html::parse_document(&cleaned))?;
    let selected = picked.unwrap_or(cleaned);
    let content = if raw_html {
        selected
    } else {
        html_to_markdown(&selected, page_url)?
    };
    Ok(MainContentPage { content, choice })
}

fn select_main_content(document: &Html) -> Result<(Option<String>, MainContentChoice), String> {
    let parse = |css: &str| {
        CssSelector::parse(css).map_err(|e| format!("Invalid CSS selector '{css}': {e:?}"))
    };
    let body_chars = document
        .select(&parse("body")?)
        .next()
        .map_or(0, visible_unlinked_chars);
    let mut reason = FullPageReason::NoUniqueLandmark;

    for (rule, css) in LANDMARK_RULES {
        let selector = parse(css)?;
        let mut outermost = document.select(&selector).filter(|element| {
            !element
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|ancestor| selector.matches(&ancestor))
        });
        let (Some(element), None) = (outermost.next(), outermost.next()) else {
            continue;
        };
        let chars = visible_unlinked_chars(element);
        if chars == 0 || chars * 100 < body_chars * MAIN_CONTENT_MIN_PERCENT {
            reason = FullPageReason::TooLittleText;
            continue;
        }
        let choice = MainContentChoice::Landmark {
            rule,
            element: describe_landmark(element, rule),
        };
        return Ok((Some(element.html()), choice));
    }

    Ok((None, MainContentChoice::FullPage { reason }))
}

fn visible_unlinked_chars(root: ElementRef) -> usize {
    root.descendants()
        .filter_map(|node| node.value().as_text().map(|text| (node, text)))
        .filter(|(node, _)| {
            !node
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|ancestor| {
                    let element = ancestor.value();
                    matches!(
                        element.name(),
                        "script" | "style" | "noscript" | "template" | "svg" | "head"
                    ) || (element.name() == "a" && element.attr("href").is_some())
                })
        })
        .map(|(_, text)| text.chars().filter(|c| !c.is_whitespace()).count())
        .sum()
}

fn describe_landmark(element: ElementRef, rule: LandmarkRule) -> String {
    let node = element.value();
    let name = node.name();
    match (node.id(), rule) {
        (Some(id), _) => format!("{name}#{id}"),
        (None, LandmarkRule::ArticleBody) => format!("{name}[itemprop=articleBody]"),
        (None, LandmarkRule::Main) if name != "main" => format!("{name}[role=main]"),
        (None, _) => name.to_string(),
    }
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
    total_characters: usize,
    offset: usize,
    limit: usize,
    page: usize,
) -> Result<PaginationResult, String> {
    validate_pagination(limit, page)?;

    let (total_pages, start_offset, end_offset, current_page) = if offset > 0 {
        let start_offset = offset.min(total_characters);
        let end_offset = start_offset.saturating_add(limit).min(total_characters);
        let total_pages = if limit >= total_characters {
            1
        } else {
            total_characters.div_ceil(limit)
        };
        let current_page = (offset / limit).saturating_add(1);
        (total_pages, start_offset, end_offset, current_page)
    } else if limit >= total_characters {
        (1, 0, total_characters, 1)
    } else {
        let total_pages = total_characters.div_ceil(limit);
        let current_page = page.min(total_pages.max(1));
        let start_offset = (current_page - 1) * limit;
        let end_offset = start_offset.saturating_add(limit).min(total_characters);
        (total_pages, start_offset, end_offset, current_page)
    };

    let has_more = current_page < total_pages;

    let pagination_info = MdPaginationInfo {
        current_page,
        total_pages,
        total_characters,
        limit,
        has_more,
    };

    Ok(PaginationResult {
        start_offset,
        end_offset,
        current_page,
        pagination_info,
    })
}

/// Extract paginated content from full content using character offsets
pub fn slice_content(content: String, start_offset: usize, end_offset: usize) -> String {
    content
        .chars()
        .skip(start_offset)
        .take(end_offset - start_offset)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_version_parses_supported_product_names() {
        for version in [
            "Google Chrome 156.0.8078.80\n",
            "Chromium 156.0.8078.0 (Developer Build)",
            "Google Chrome for Testing 156.0.8078.0",
            "HeadlessChrome/156.0.8078.0",
            "Chrome/156.0.8078.0",
        ] {
            assert_eq!(parse_chrome_major(version), Ok(156));
        }
        assert_eq!(parse_chrome_major("Google Chrome 125.0.6422.112"), Ok(125));
    }

    #[test]
    fn chrome_version_rejects_malformed_output() {
        for version in [
            "",
            "156.0.0.0",
            "Firefox 156.0.0.0",
            "Chromium 156",
            "Chrome/156.0.0",
            "Chrome/156..0.0",
            "Chrome/-156.0.0.0",
            "Chrome/156.0.0.x",
            "Chrome/4294967296.0.0.0",
            "Chrome/156.0.0.0.1",
        ] {
            assert!(parse_chrome_major(version).is_err(), "{version}");
        }
    }

    #[test]
    fn chrome_minimum_rejects_old_and_accepts_current_or_newer() {
        for major in [0, 125, MIN_CHROME_MAJOR - 1] {
            let error = validate_chrome_major(major).unwrap_err();
            assert!(error.contains("Upgrade Chrome"));
            assert!(error.contains("CHROME=<path>"));
        }
        for major in [MIN_CHROME_MAJOR, MIN_CHROME_MAJOR + 1, u32::MAX] {
            assert!(validate_chrome_major(major).is_ok());
        }
    }

    #[test]
    fn headings_preserve_atx_matching() {
        let markdown = "# First ###  \n ## Indented\n#No space\n####### Too deep\n##\tSecond\t\n###\n###### Last";
        let headings = extract_headings(markdown);
        assert_eq!(headings.len(), 3);
        assert_eq!(
            (headings[0].level, headings[0].text.as_str()),
            (1, "First ###")
        );
        assert_eq!(
            (headings[1].level, headings[1].text.as_str()),
            (2, "Second")
        );
        assert_eq!((headings[2].level, headings[2].text.as_str()), (6, "Last"));
        assert_eq!(headings[0].char_offset, 0);
        assert_eq!(headings[1].char_offset, markdown.find("##\t").unwrap());
    }

    #[test]
    fn headings_recognize_setext_levels_and_single_character_underlines() {
        let headings = extract_headings("  Title  \n   ===  \nSection\n-\nLast\n=\n");
        assert_eq!(
            headings,
            vec![
                MarkdownHeading {
                    level: 1,
                    text: "Title".into(),
                    char_offset: 2
                },
                MarkdownHeading {
                    level: 2,
                    text: "Section".into(),
                    char_offset: 19
                },
                MarkdownHeading {
                    level: 1,
                    text: "Last".into(),
                    char_offset: 29
                },
            ]
        );
    }

    #[test]
    fn headings_use_only_the_line_before_a_setext_underline() {
        let headings = extract_headings("Paragraph\n  Last line  \n===");
        assert_eq!(
            headings,
            vec![MarkdownHeading {
                level: 1,
                text: "Last line".into(),
                char_offset: 12,
            }]
        );
    }

    #[test]
    fn headings_skip_both_fence_types_with_info_strings() {
        for fence in ["```", "~~~"] {
            let markdown = format!(
                "# Before\n   {fence}rust\n# Hidden\nHidden Setext\n===\n  {fence} \t\n# After"
            );
            let headings = extract_headings(&markdown);
            assert_eq!(
                headings.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(),
                ["Before", "After"]
            );
        }
    }

    #[test]
    fn headings_require_matching_fence_closers() {
        for (opening, wrong, short) in [("````", "~~~~", "```"), ("~~~~", "````", "~~~")] {
            let markdown = format!("{opening}lang\n{wrong}\n# Hidden 1\n{short}\n# Hidden 2\n{opening}text\n# Hidden 3\n{opening}{opening}\n# Visible");
            let headings = extract_headings(&markdown);
            assert_eq!(headings.len(), 1);
            assert_eq!(headings[0].text, "Visible");
        }
    }

    #[test]
    fn headings_skip_unclosed_fences_and_reset_setext_candidate() {
        assert!(extract_headings("Text\n```rust\n# Hidden\nTitle\n===").is_empty());
        assert!(extract_headings("Text\n~~~lang\n# Hidden").is_empty());
        let headings = extract_headings("Text\n\n---\n===\n# Visible\n---\n");
        assert_eq!(headings.len(), 1);
        assert_eq!(headings[0].text, "Visible");
        assert!(extract_headings("Text\n    ===\n\nOther\n=-=\n").is_empty());
        assert!(extract_headings("Text\n```\n```\n===").is_empty());
    }

    #[test]
    fn headings_count_unicode_and_crlf_offsets() {
        for newline in ["\n", "\r\n"] {
            let prefix = format!("🚀 préface{newline}");
            let title = format!("日本語{newline}==={newline}");
            let markdown = format!("{prefix}{title}## Café");
            let headings = extract_headings(&markdown);
            assert_eq!(headings.len(), 2);
            assert_eq!(headings[0].text, "日本語");
            assert_eq!(headings[0].char_offset, prefix.chars().count());
            assert_eq!(headings[1].text, "Café");
            assert_eq!(
                headings[1].char_offset,
                prefix.chars().count() + title.chars().count()
            );
        }
    }

    #[test]
    fn test_clean_html_removes_script_tags() {
        let html = r#"<div>Content</div><script>alert('hi');</script><p>More</p>"#;
        let cleaned = clean_html(html);
        assert!(!cleaned.contains("<script"));
        assert!(!cleaned.contains("alert"));
        assert!(cleaned.contains("<div>Content</div>"));
        assert!(cleaned.contains("<p>More</p>"));
    }

    #[test]
    fn test_clean_html_removes_style_tags() {
        let html = r#"<div>Content</div><style>.class { color: red; }</style><p>More</p>"#;
        let cleaned = clean_html(html);
        assert!(!cleaned.contains("<style"));
        assert!(!cleaned.contains("color: red"));
        assert!(cleaned.contains("<div>Content</div>"));
        assert!(cleaned.contains("<p>More</p>"));
    }

    #[test]
    fn test_clean_html_removes_both() {
        let html = r#"<div>Content</div><script>alert('hi');</script><style>.class { color: red; }</style><p>More</p>"#;
        let cleaned = clean_html(html);
        assert!(!cleaned.contains("<script"));
        assert!(!cleaned.contains("<style"));
        assert!(cleaned.contains("<div>Content</div>"));
        assert!(cleaned.contains("<p>More</p>"));
    }

    #[test]
    fn hidden_elements_and_descendants_are_removed() {
        let html = r#"<main><p>visible</p><div data-mcptools-hidden><b>inline hidden</b></div><div data-mcptools-hidden><p>stylesheet hidden</p></div><p style="display: block">shown</p></main>"#;
        let cleaned = clean_html(html);
        assert!(cleaned.contains("visible"));
        assert!(cleaned.contains("shown"));
        assert!(!cleaned.contains(" hidden"));
    }

    #[test]
    fn unmarked_visibility_is_not_inferred_from_css_or_attributes() {
        let html = r#"<div hidden style="display:block">attribute override</div><p style="display:none;display:block">display override</p><div style="visibility:hidden"><p style="visibility:visible">visible descendant</p></div>"#;
        let cleaned = clean_html(html);
        for text in [
            "attribute override",
            "display override",
            "visible descendant",
        ] {
            assert!(cleaned.contains(text));
        }
    }

    #[test]
    fn document_error_statuses_are_rejected() {
        for status in [400, 404, 500, 599] {
            assert!(validate_document_status(status).is_err());
        }
        for status in [200, 301, 399, 600] {
            assert!(validate_document_status(status).is_ok());
        }
    }

    #[test]
    fn test_apply_selector_first_strategy() {
        let html = r#"<div class="item">First</div><div class="item">Second</div>"#;
        let (result, count) =
            apply_selector(html, ".item", &SelectionStrategy::First, None).unwrap();
        assert_eq!(count, 2);
        assert!(result.contains("First"));
        assert!(!result.contains("Second"));
    }

    #[test]
    fn test_apply_selector_last_strategy() {
        let html = r#"<div class="item">First</div><div class="item">Second</div>"#;
        let (result, count) =
            apply_selector(html, ".item", &SelectionStrategy::Last, None).unwrap();
        assert_eq!(count, 2);
        assert!(!result.contains("First"));
        assert!(result.contains("Second"));
    }

    #[test]
    fn test_apply_selector_all_strategy() {
        let html = r#"<div class="item">First</div><div class="item">Second</div>"#;
        let (result, count) = apply_selector(html, ".item", &SelectionStrategy::All, None).unwrap();
        assert_eq!(count, 2);
        assert!(result.contains("First"));
        assert!(result.contains("Second"));
    }

    #[test]
    fn test_apply_selector_n_strategy() {
        let html = r#"<div class="item">First</div><div class="item">Second</div><div class="item">Third</div>"#;
        let (result, count) =
            apply_selector(html, ".item", &SelectionStrategy::N, Some(1)).unwrap();
        assert_eq!(count, 3);
        assert!(result.contains("Second"));
        assert!(!result.contains("First"));
        assert!(!result.contains("Third"));
    }

    #[test]
    fn test_apply_selector_no_matches() {
        let html = r#"<div class="item">Content</div>"#;
        let result = apply_selector(html, ".nonexistent", &SelectionStrategy::First, None);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("No elements found"));
    }

    #[test]
    fn test_apply_selector_invalid_selector() {
        let html = r#"<div>Content</div>"#;
        let result = apply_selector(html, "::invalid::selector", &SelectionStrategy::First, None);
        assert!(result.is_err());
    }

    #[test]
    fn test_apply_selector_n_out_of_bounds() {
        let html = r#"<div class="item">First</div><div class="item">Second</div>"#;
        let result = apply_selector(html, ".item", &SelectionStrategy::N, Some(5));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("out of bounds"));
    }

    #[test]
    fn test_apply_selector_n_missing_index() {
        let html = r#"<div class="item">First</div>"#;
        let result = apply_selector(html, ".item", &SelectionStrategy::N, None);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Index required"));
    }

    #[test]
    fn process_resolves_links_and_images_against_page_url() {
        let page_url = "https://example.com/docs/guide/page?old=1#old";
        for (target, expected) in [
            ("next", "https://example.com/docs/guide/next"),
            ("/root", "https://example.com/root"),
            ("../next", "https://example.com/docs/next"),
            ("//cdn.example.com/a", "https://cdn.example.com/a"),
            (
                "#section",
                "https://example.com/docs/guide/page?old=1#section",
            ),
            (
                "?new=2&amp;x=3",
                "https://example.com/docs/guide/page?new=2&x=3",
            ),
            ("", "https://example.com/docs/guide/page?old=1"),
            ("https://other.example/a", "https://other.example/a"),
            ("mailto:user@example.com", "mailto:user@example.com"),
            ("data:image/png;base64,AAAA", "data:image/png;base64,AAAA"),
            ("http://[invalid", "http://[invalid"),
        ] {
            let html =
                format!(r#"<p><a href="{target}">Link</a><img src="{target}" alt="Image"></p>"#);
            let result =
                process_html_content(html, page_url, None, SelectionStrategy::First, None, false)
                    .unwrap();
            assert!(
                result.content.contains(&format!("[Link]({expected})")),
                "{}",
                result.content
            );
            assert!(
                result.content.contains(&format!("![Image]({expected})")),
                "{}",
                result.content
            );
        }
        let result = html_to_markdown(
            r#"<table><tr><th>Header</th></tr><tr><td><a href="../next">Link</a><img src="image.png" alt="Image"></td></tr></table>"#,
            page_url,
        )
        .unwrap();
        assert!(result.contains("[Link](https://example.com/docs/next)"));
        assert!(result.contains("![Image](https://example.com/docs/guide/image.png)"));
    }

    #[test]
    fn process_preserves_code_languages_and_heading_boundaries() {
        for (pre_class, code_class, language) in [
            ("", "highlight language-rust", "rust"),
            ("language-python", "", "python"),
            ("lang-shell", "", "shell"),
            ("", "highlight\tlang-c++\nother", "c++"),
            ("language-python", "language-rust", "rust"),
            ("language-", "highlight", ""),
            ("", "language-bad`fence", ""),
            ("", "", ""),
        ] {
            let html = format!(
                r#"<h1>Before</h1><pre class="{pre_class}"><code class="{code_class}"># Hidden
Title
===
&lt;tag&gt;  indented
[literal](../path)</code></pre><h2>After</h2><p><code class="language-rust">inline</code></p>"#
            );
            let result = process_html_content(
                html,
                "https://example.com",
                None,
                SelectionStrategy::First,
                None,
                false,
            )
            .unwrap();
            assert!(result.content.contains(&format!(
                "```{language}\n# Hidden\nTitle\n===\n<tag>  indented\n[literal](../path)\n```"
            )));
            assert!(result.content.contains("`inline`"));
            assert_eq!(
                extract_headings(&result.content)
                    .iter()
                    .map(|h| h.text.as_str())
                    .collect::<Vec<_>>(),
                ["Before", "After"]
            );
            let table = format!(
                r#"<table><tr><th>Code</th></tr><tr><td><pre class="{pre_class}"><code class="{code_class}">value</code></pre></td></tr></table>"#
            );
            let table = html_to_markdown(&table, "https://example.com").unwrap();
            assert!(
                table.contains(&format!("```{language}<br/>value<br/>```")),
                "{table}"
            );
        }
        let result = html_to_markdown(
            "<pre class=language-rust>plain code</pre>",
            "https://example.com",
        )
        .unwrap();
        assert_eq!(result, "```rust\nplain code\n```");
        let result = html_to_markdown(
            "<table><tr><td><pre class=lang-rust>plain code</pre></td></tr></table>",
            "https://example.com",
        )
        .unwrap();
        assert!(result.contains("```rust<br/>plain code<br/>```"));
    }

    #[test]
    fn process_selected_content_keeps_metadata_and_raw_html() {
        let html = r##"<div class="item"><a href="other">Other</a></div><div class="item"><a href="#section">Selected</a><pre class="language-rust">code</pre><script>hidden</script></div>"##;
        for raw_html in [false, true] {
            let result = process_html_content(
                html.to_string(),
                "https://example.com/docs/page",
                Some(".item".to_string()),
                SelectionStrategy::N,
                Some(1),
                raw_html,
            )
            .unwrap();
            assert_eq!(result.selector_used.as_deref(), Some(".item"));
            assert_eq!(result.elements_found, Some(2));
            assert_eq!(result.strategy_applied.as_deref(), Some("nth (index: 1)"));
            assert!(!result.content.contains("Other"));
            assert!(!result.content.contains("hidden"));
            if raw_html {
                assert_eq!(
                    result.content,
                    r##"<div class="item"><a href="#section">Selected</a><pre class="language-rust">code</pre></div>"##
                );
            } else {
                assert!(result
                    .content
                    .contains("[Selected](https://example.com/docs/page#section)"));
                assert!(result.content.contains("```rust\ncode\n```"));
            }
        }
    }

    #[test]
    fn conversion_keeps_ordinary_markdown_stable() {
        let html = r#"<h1>Title</h1><p>Hello <strong>world</strong> and <em>friends</em>.</p><ul><li>One</li><li>Two</li></ul><pre><code>plain code</code></pre><p><a href="https://example.com/a">Link</a><img src="https://example.com/image.png" alt="Image"></p>"#;
        let result = process_html_content(
            html.to_string(),
            "https://example.com/docs/page",
            None,
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap();
        assert_eq!(result.content, html2md::parse_html(html));
        for html in [
            "<pre>\n\n\ncode</pre>",
            "<pre><code>\n\ncode</code></pre>",
            "<pre>code\n</pre><p>after</p>",
            "<blockquote><pre>code</pre></blockquote>",
            "<ul><li>before<pre>code</pre>after</li></ul>",
            "<table><tr><td><pre>code</pre></td></tr></table>",
            "<pre><code class=language-rust>code</code></pre>",
        ] {
            assert_eq!(
                html_to_markdown(html, "https://example.com").unwrap(),
                html2md::parse_html(html)
            );
        }
        assert!(process_html_content(
            html.to_string(),
            "not a URL",
            None,
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap_err()
        .contains("Invalid page URL"));
    }

    fn nested_layout_tables(depth: usize, text: &str) -> String {
        (1..=depth).fold(text.to_string(), |inner, level| {
            format!(
                "<table><tr><td>L{level}</td><td>{text}</td></tr><tr><td>R{level}</td><td>{inner}</td></tr></table>"
            )
        })
    }

    #[test]
    fn nested_tables_keep_markdown_proportional_to_html() {
        for text_length in [10, 40, 160] {
            for depth in 1..=4 {
                let html = nested_layout_tables(depth, &"x".repeat(text_length));
                let markdown = html_to_markdown(&html, "https://example.com").unwrap();
                let (input, output) = (html.chars().count(), markdown.chars().count());
                assert!(
                    output <= input * 2,
                    "depth {depth}, text {text_length}: {input} HTML characters became {output}"
                );
            }
        }
    }

    #[test]
    fn nested_table_text_and_links_appear_once_in_reading_order() {
        let html = r#"<table><tr><td>first</td></tr><tr><td><table><tr><td>second</td><td><a href="/third">third</a></td></tr><tr><td><table><tr><td>fourth</td><td><a href="/fifth">fifth</a></td></tr></table></td><td>sixth</td></tr></table></td></tr><tr><td>seventh</td></tr></table>"#;
        let markdown = html_to_markdown(html, "https://example.com").unwrap();
        let positions: Vec<usize> = [
            "first",
            "second",
            "[third](https://example.com/third)",
            "fourth",
            "[fifth](https://example.com/fifth)",
            "sixth",
            "seventh",
        ]
        .into_iter()
        .map(|expected| {
            let found: Vec<usize> = markdown
                .match_indices(expected)
                .map(|(position, _)| position)
                .collect();
            assert_eq!(found.len(), 1, "{expected:?} in:\n{markdown}");
            found[0]
        })
        .collect();
        assert!(positions.is_sorted(), "{positions:?} in:\n{markdown}");
    }

    #[test]
    fn data_table_with_nested_table_loses_grid_but_keeps_text_in_order() {
        let html = "<table><tr><th>Name</th><th>Sizes</th></tr><tr><td>Apple</td><td><table><tr><td>small</td><td>medium</td></tr><tr><td>large</td><td>huge</td></tr></table></td></tr><tr><td>Fig</td><td>tiny</td></tr></table>";
        let markdown = html_to_markdown(html, "https://example.com").unwrap();
        let positions: Vec<usize> = [
            "Name", "Sizes", "Apple", "small", "medium", "large", "huge", "Fig", "tiny",
        ]
        .into_iter()
        .map(|expected| {
            assert_eq!(
                markdown.matches(expected).count(),
                1,
                "{expected:?} in:\n{markdown}"
            );
            markdown.find(expected).unwrap()
        })
        .collect();
        assert!(positions.is_sorted(), "{positions:?} in:\n{markdown}");
        for outer_cell in ["Name", "Sizes", "Apple", "Fig", "tiny"] {
            assert!(
                markdown
                    .lines()
                    .filter(|line| line.contains(outer_cell))
                    .all(|line| !line.contains('|')),
                "{outer_cell:?} in:\n{markdown}"
            );
        }
    }

    #[test]
    fn simple_data_table_stays_a_markdown_table() {
        let html = "<table><thead><tr><th>Name</th><th>Qty</th></tr></thead><tbody><tr><td>Apple</td><td>3</td></tr><tr><td>Fig</td><td>12</td></tr></tbody></table>";
        assert_eq!(
            html_to_markdown(html, "https://example.com").unwrap(),
            "|Name |Qty|\n|-----|---|\n|Apple| 3 |\n| Fig |12 |"
        );
    }

    #[test]
    fn test_process_html_content_without_selector() {
        let html = r#"<div>Content</div>"#.to_string();
        let result = process_html_content(
            html,
            "https://example.com",
            None,
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap();

        assert!(result.content.contains("Content"));
        assert!(result.selector_used.is_none());
        assert!(result.elements_found.is_none());
        assert!(result.strategy_applied.is_none());
    }

    #[test]
    fn test_process_html_content_with_selector() {
        let html = r#"<div class="content">Main</div><div>Other</div>"#.to_string();
        let result = process_html_content(
            html,
            "https://example.com",
            Some(".content".to_string()),
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap();

        assert!(result.content.contains("Main"));
        assert_eq!(result.selector_used, Some(".content".to_string()));
        assert_eq!(result.elements_found, Some(1));
        assert_eq!(result.strategy_applied, Some("first".to_string()));
    }

    #[test]
    fn test_process_html_content_raw_html() {
        let html = r#"<div><p>Content</p></div>"#.to_string();
        let result = process_html_content(
            html,
            "https://example.com",
            None,
            SelectionStrategy::First,
            None,
            true,
        )
        .unwrap();

        assert!(result.content.contains("<p>Content</p>"));
    }

    #[test]
    fn test_process_html_content_removes_scripts() {
        let html = r#"<div>Content</div><script>alert('hi');</script>"#.to_string();
        let result = process_html_content(
            html,
            "https://example.com",
            None,
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap();

        assert!(!result.content.contains("alert"));
        assert!(result.content.contains("Content"));
    }

    #[test]
    fn pagination_rejects_zero_limit_and_page_in_all_modes() {
        for (total, offset) in [(0, 0), (100, 0), (1000, 0), (1000, 250)] {
            assert_eq!(
                calculate_pagination(total, offset, 0, 1).unwrap_err(),
                "limit must be greater than 0"
            );
            assert_eq!(
                calculate_pagination(total, offset, 100, 0).unwrap_err(),
                "page must be greater than 0 (1-indexed)"
            );
        }
    }

    #[test]
    fn zero_page_on_multi_page_content_errors_instead_of_underflowing() {
        for offset in [0, 1, 250, usize::MAX] {
            let result = calculate_pagination(1000, offset, 100, 0);
            assert_eq!(
                result.unwrap_err(),
                "page must be greater than 0 (1-indexed)"
            );
        }
        assert!(validate_pagination(100, 0).is_err());
        assert!(validate_pagination(0, 1).is_err());
    }

    #[test]
    fn pagination_handles_maximum_offsets_and_limits() {
        let result = calculate_pagination(100, 50, usize::MAX, 1).unwrap();
        assert_eq!((result.start_offset, result.end_offset), (50, 100));
        let result = calculate_pagination(100, usize::MAX, 1, 1).unwrap();
        assert_eq!((result.start_offset, result.end_offset), (100, 100));
    }

    #[test]
    fn test_calculate_pagination_single_page() {
        let result = calculate_pagination(100, 0, 1000, 1).unwrap();
        assert_eq!(result.start_offset, 0);
        assert_eq!(result.end_offset, 100);
        assert_eq!(result.current_page, 1);
        assert_eq!(result.pagination_info.total_pages, 1);
        assert!(!result.pagination_info.has_more);
    }

    #[test]
    fn test_calculate_pagination_multi_page_first() {
        let result = calculate_pagination(1000, 0, 100, 1).unwrap();
        assert_eq!(result.start_offset, 0);
        assert_eq!(result.end_offset, 100);
        assert_eq!(result.current_page, 1);
        assert_eq!(result.pagination_info.total_pages, 10);
        assert!(result.pagination_info.has_more);
    }

    #[test]
    fn test_calculate_pagination_multi_page_middle() {
        let result = calculate_pagination(1000, 0, 100, 5).unwrap();
        assert_eq!(result.start_offset, 400);
        assert_eq!(result.end_offset, 500);
        assert_eq!(result.current_page, 5);
        assert_eq!(result.pagination_info.total_pages, 10);
        assert!(result.pagination_info.has_more);
    }

    #[test]
    fn test_calculate_pagination_multi_page_last() {
        let result = calculate_pagination(1000, 0, 100, 10).unwrap();
        assert_eq!(result.start_offset, 900);
        assert_eq!(result.end_offset, 1000);
        assert_eq!(result.current_page, 10);
        assert_eq!(result.pagination_info.total_pages, 10);
        assert!(!result.pagination_info.has_more);
    }

    #[test]
    fn test_calculate_pagination_offset_based() {
        let result = calculate_pagination(1000, 250, 100, 999).unwrap();
        assert_eq!(result.start_offset, 250);
        assert_eq!(result.end_offset, 350);
        assert_eq!(result.current_page, 3);
        assert_eq!(result.pagination_info.total_pages, 10);
    }

    #[test]
    fn test_calculate_pagination_offset_beyond_end() {
        let result = calculate_pagination(100, 150, 50, 1).unwrap();
        assert_eq!(result.start_offset, 100);
        assert_eq!(result.end_offset, 100);
        assert_eq!(result.pagination_info.total_characters, 100);
    }

    #[test]
    fn test_calculate_pagination_empty_content() {
        let result = calculate_pagination(0, 0, 100, 1).unwrap();
        assert_eq!(result.start_offset, 0);
        assert_eq!(result.end_offset, 0);
        assert_eq!(result.current_page, 1);
        assert_eq!(result.pagination_info.total_pages, 1);
    }

    #[test]
    fn test_calculate_pagination_page_out_of_bounds() {
        let result = calculate_pagination(1000, 0, 100, 999).unwrap();
        assert_eq!(result.current_page, 10);
        assert_eq!(result.start_offset, 900);
        assert_eq!(result.end_offset, 1000);
    }

    #[test]
    fn test_slice_content_basic() {
        let content = "Hello, World!".to_string();
        let sliced = slice_content(content, 0, 5);
        assert_eq!(sliced, "Hello");
    }

    #[test]
    fn test_slice_content_middle() {
        let content = "Hello, World!".to_string();
        let sliced = slice_content(content, 7, 12);
        assert_eq!(sliced, "World");
    }

    #[test]
    fn test_slice_content_unicode() {
        let content = "Hello 世界!".to_string();
        let sliced = slice_content(content, 6, 8);
        assert_eq!(sliced, "世界");
    }

    #[test]
    fn test_slice_content_empty() {
        let content = "Hello".to_string();
        let sliced = slice_content(content, 5, 5);
        assert_eq!(sliced, "");
    }

    #[test]
    fn test_slice_content_full() {
        let content = "Hello, World!".to_string();
        let len = content.chars().count();
        let sliced = slice_content(content.clone(), 0, len);
        assert_eq!(sliced, content);
    }

    const BODY_TEXT: &str = "The body of the page explains the subject in enough words to be the bulk of the visible text, well beyond any menu or footer.";

    fn main_content(body: &str) -> MainContentPage {
        let html = format!("<html><body>{body}</body></html>");
        process_main_content(html, "https://example.com/page", false).unwrap()
    }

    fn assert_landmark(page: &MainContentPage, rule: LandmarkRule, element: &str) {
        assert_eq!(
            page.choice,
            MainContentChoice::Landmark {
                rule,
                element: element.to_string()
            }
        );
        assert!(page.content.contains(BODY_TEXT));
        assert!(!page.content.contains("Site menu"));
    }

    #[test]
    fn main_content_uses_the_only_article_body() {
        let page = main_content(&format!(
            "<nav>Site menu</nav><article><div itemprop=\"articleBody\"><p>{BODY_TEXT}</p></div></article>"
        ));
        assert_landmark(
            &page,
            LandmarkRule::ArticleBody,
            "div[itemprop=articleBody]",
        );
    }

    #[test]
    fn main_content_uses_the_only_article() {
        let page = main_content(&format!(
            "<nav>Site menu</nav><main><article id=\"post\"><p>{BODY_TEXT}</p></article></main>"
        ));
        assert_landmark(&page, LandmarkRule::Article, "article#post");
    }

    #[test]
    fn main_content_uses_the_only_main() {
        for (markup, element) in [
            ("main id=\"content\"", "main#content"),
            ("div role=\"main\"", "div[role=main]"),
        ] {
            let tag = markup.split(' ').next().unwrap();
            let page = main_content(&format!(
                "<nav>Site menu</nav><{markup}><p>{BODY_TEXT}</p></{tag}>"
            ));
            assert_landmark(&page, LandmarkRule::Main, element);
        }
    }

    #[test]
    fn main_content_falls_through_to_main_when_there_are_several_articles() {
        let page = main_content(&format!(
            "<nav>Site menu</nav><main><article><p>{BODY_TEXT}</p></article><article><p>Another story</p></article></main>"
        ));
        assert_landmark(&page, LandmarkRule::Main, "main");
        assert!(page.content.contains("Another story"));
    }

    #[test]
    fn main_content_rejects_a_teaser_article() {
        let page = main_content(&format!(
            "<article><p>Teaser</p></article><div><p>{BODY_TEXT}</p></div>"
        ));
        assert_eq!(
            page.choice,
            MainContentChoice::FullPage {
                reason: FullPageReason::TooLittleText
            }
        );
        assert!(page.content.contains(BODY_TEXT));
    }

    #[test]
    fn main_content_without_a_landmark_returns_the_full_page_with_a_reason() {
        let page = main_content(&format!(
            "<nav>Site menu</nav><div><p>{BODY_TEXT}</p></div>"
        ));
        assert_eq!(
            page.choice,
            MainContentChoice::FullPage {
                reason: FullPageReason::NoUniqueLandmark
            }
        );
        assert!(page.content.contains("Site menu"));
        assert!(page.content.contains(BODY_TEXT));
    }

    #[test]
    fn default_processing_keeps_everything_outside_the_landmarks() {
        let html = format!(
            "<html><body><nav>Site menu</nav><main><article><p>{BODY_TEXT}</p></article></main><footer>Site footer</footer></body></html>"
        );
        let page = process_html_content(
            html,
            "https://example.com/page",
            None,
            SelectionStrategy::First,
            None,
            false,
        )
        .unwrap();
        assert!(page.content.contains("Site menu"));
        assert!(page.content.contains(BODY_TEXT));
        assert!(page.content.contains("Site footer"));
    }

    fn sized_page(picked: usize, rest: usize) -> MainContentPage {
        main_content(&format!(
            "<article><p>{}</p></article><div><p>{}</p></div>",
            "a".repeat(picked),
            "b".repeat(rest)
        ))
    }

    #[test]
    fn main_content_guard_sits_at_half_of_the_visible_text() {
        assert_eq!(
            sized_page(49, 51).choice,
            MainContentChoice::FullPage {
                reason: FullPageReason::TooLittleText
            }
        );
        for (picked, rest) in [(50, 50), (51, 49)] {
            assert_eq!(
                sized_page(picked, rest).choice,
                MainContentChoice::Landmark {
                    rule: LandmarkRule::Article,
                    element: "article".to_string()
                }
            );
        }
    }

    #[test]
    fn main_content_guard_ignores_link_and_hidden_text() {
        let page = main_content(&format!(
            "<nav><a href=\"/a\">{}</a></nav><div data-mcptools-hidden><p>{}</p></div><article><p>{BODY_TEXT}</p></article>",
            "link ".repeat(200),
            "hidden ".repeat(200)
        ));
        assert_landmark(&page, LandmarkRule::Article, "article");
    }

    #[test]
    fn main_content_counts_nested_landmarks_once() {
        let inner = format!("<p>{BODY_TEXT}</p>");
        for (markup, rule, element) in [
            (
                format!("<main><div role=\"main\">{inner}</div></main>"),
                LandmarkRule::Main,
                "main",
            ),
            (
                format!("<article id=\"outer\"><article>{inner}</article></article>"),
                LandmarkRule::Article,
                "article#outer",
            ),
            (
                format!("<div itemprop=\"articleBody\"><div itemprop=\"articleBody\">{inner}</div></div>"),
                LandmarkRule::ArticleBody,
                "div[itemprop=articleBody]",
            ),
        ] {
            let page = main_content(&format!("<nav>Site menu</nav>{markup}"));
            assert_landmark(&page, rule, element);
        }
    }

    #[test]
    fn main_content_side_by_side_landmarks_are_not_unique() {
        let page = main_content(&format!(
            "<main><p>{BODY_TEXT}</p></main><div role=\"main\"><p>{BODY_TEXT}</p></div>"
        ));
        assert_eq!(
            page.choice,
            MainContentChoice::FullPage {
                reason: FullPageReason::NoUniqueLandmark
            }
        );
    }

    #[test]
    fn main_content_uses_main_after_the_guard_rejects_a_teaser_article() {
        let page = main_content(&format!(
            "<nav>Site menu</nav><article><p>Teaser</p></article><main><p>{BODY_TEXT}</p></main>"
        ));
        assert_landmark(&page, LandmarkRule::Main, "main");
    }
}
