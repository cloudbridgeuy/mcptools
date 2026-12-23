use crate::hn::{format_timestamp, strip_html, ListPaginationInfo};
pub use chrono::NaiveDate;
use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::num::NonZeroU32;
use std::str::FromStr;

pub const MAX_RESULTS: u32 = 1000;
const MAX_SITE_THREADS: usize = 150;
const SITE_POST_TAGS: &str = "(story,job)";
const DEFAULT_PAGE: NonZeroU32 = NonZeroU32::MIN;
const DEFAULT_LIMIT: NonZeroU32 = NonZeroU32::new(20).unwrap();
const SECONDS_PER_DAY: i64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum HnKind {
    Story,
    Comment,
    Ask,
    Show,
}

impl HnKind {
    pub const NAMES: [&'static str; 4] = ["story", "comment", "ask", "show"];

    fn name(self) -> &'static str {
        match self {
            Self::Story => "story",
            Self::Comment => "comment",
            Self::Ask => "ask",
            Self::Show => "show",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Story => "story",
            Self::Comment => "comment",
            Self::Ask => "ask_hn",
            Self::Show => "show_hn",
        }
    }
}

impl FromStr for HnKind {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        [Self::Story, Self::Comment, Self::Ask, Self::Show]
            .into_iter()
            .find(|kind| kind.name() == text)
            .ok_or_else(|| format!("expected one of {}", Self::NAMES.join(", ")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum HnSort {
    Relevance,
    Date,
}

impl HnSort {
    pub const NAMES: [&'static str; 2] = ["relevance", "date"];

    fn name(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Date => "date",
        }
    }
}

impl FromStr for HnSort {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        [Self::Relevance, Self::Date]
            .into_iter()
            .find(|sort| sort.name() == text)
            .ok_or_else(|| format!("expected one of {}", Self::NAMES.join(", ")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct SiteFilter {
    host: String,
    path: Option<String>,
}

fn without_www(host: &str) -> &str {
    host.strip_prefix("www.")
        .filter(|rest| rest.contains('.'))
        .unwrap_or(host)
}

fn is_host_label(label: &str) -> bool {
    !label.is_empty()
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn decoded_segments(path: &str) -> Vec<String> {
    path.trim_matches('/')
        .split('/')
        .map(|segment| {
            String::from_utf8_lossy(&urlencoding::decode_binary(segment.as_bytes())).into_owned()
        })
        .collect()
}

impl SiteFilter {
    pub fn matches(&self, url: &str) -> bool {
        let Ok(url) = Url::parse(url) else {
            return false;
        };
        let same_host = url
            .host_str()
            .is_some_and(|host| without_www(host) == self.host);
        same_host
            && self.path.as_deref().is_none_or(|path| {
                decoded_segments(url.path()).starts_with(&decoded_segments(path))
            })
    }
}

impl std::fmt::Display for SiteFilter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.host)?;
        match &self.path {
            Some(path) => write!(formatter, "/{path}"),
            None => Ok(()),
        }
    }
}

impl FromStr for SiteFilter {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (host, path) = text.split_once('/').unwrap_or((text, ""));
        let host = host.to_ascii_lowercase();
        let host = without_www(&host);
        let path = path.trim_matches('/');
        let valid_host = host.contains('.') && host.split('.').all(is_host_label);
        let valid_path = !path
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '?' | '#' | '\\'));
        if !valid_host || !valid_path {
            return Err(format!(
                "expected a host with an optional path prefix, such as github.com/minimaxir, without scheme, port or query; got {text:?}"
            ));
        }
        Ok(Self {
            host: host.to_string(),
            path: (!path.is_empty()).then(|| path.to_string()),
        })
    }
}

impl TryFrom<String> for SiteFilter {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct HnUsername(String);

impl HnUsername {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for HnUsername {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let valid = !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        if !valid {
            return Err(format!(
                "expected a username of letters, digits, '-' and '_'; got {text:?}"
            ));
        }
        Ok(Self(text.to_string()))
    }
}

impl TryFrom<String> for HnUsername {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawItemId {
    Number(u64),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawItemId")]
pub struct HnItemId(u64);

impl HnItemId {
    pub fn get(self) -> u64 {
        self.0
    }
}

fn item_url_id(text: &str) -> Option<String> {
    let url = Url::parse(text).ok()?;
    let is_item = matches!(url.scheme(), "http" | "https")
        && url.host_str() == Some("news.ycombinator.com")
        && url.path() == "/item";
    url.query_pairs()
        .find(|(name, _)| is_item && name == "id")
        .map(|(_, id)| id.into_owned())
}

impl FromStr for HnItemId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        Some(item_url_id(text).unwrap_or_else(|| text.to_string()))
            .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|id| id.parse().ok())
            .filter(|id| *id > 0)
            .map(Self)
            .ok_or_else(|| {
                format!(
                    "expected an item ID such as 8863 or https://news.ycombinator.com/item?id=8863; got {text:?}"
                )
            })
    }
}

impl TryFrom<RawItemId> for HnItemId {
    type Error = String;

    fn try_from(raw: RawItemId) -> Result<Self, String> {
        match raw {
            RawItemId::Number(id) => id.to_string().parse(),
            RawItemId::Text(text) => text.parse(),
        }
    }
}

pub fn parse_day(text: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .filter(|day| day.to_string() == text)
        .ok_or_else(|| {
            format!("expected a UTC date as YYYY-MM-DD, such as 2024-01-31; got {text:?}")
        })
}

fn optional_day<'de, D: Deserializer<'de>>(source: D) -> Result<Option<NaiveDate>, D::Error> {
    Option::<String>::deserialize(source)?
        .map(|text| parse_day(&text).map_err(serde::de::Error::custom))
        .transpose()
}

fn default_limit() -> NonZeroU32 {
    DEFAULT_LIMIT
}

fn default_page() -> NonZeroU32 {
    DEFAULT_PAGE
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HnSearchArgs {
    #[schemars(
        description = "Free text; all words must match, small typos are tolerated. \"quoted phrase\" and -excluded work. Omit to list by filters only"
    )]
    pub query: Option<String>,
    #[schemars(
        description = "Only this kind; story includes ask and show. Default: every kind, or posts when site is set"
    )]
    pub kind: Option<HnKind>,
    #[schemars(description = "relevance (default) or date (newest first)")]
    pub sort: Option<HnSort>,
    #[schemars(description = "Minimum points; posts only, comment points are not public")]
    pub min_points: Option<u32>,
    #[serde(default, deserialize_with = "optional_day")]
    #[schemars(
        with = "Option<String>",
        description = "First UTC day, inclusive, as YYYY-MM-DD, such as 2024-01-31",
        extend("pattern" = r"^\d{4}-\d{2}-\d{2}$")
    )]
    pub since: Option<NaiveDate>,
    #[serde(default, deserialize_with = "optional_day")]
    #[schemars(
        with = "Option<String>",
        description = "Last UTC day, inclusive, as YYYY-MM-DD, such as 2024-12-31",
        extend("pattern" = r"^\d{4}-\d{2}-\d{2}$")
    )]
    pub until: Option<NaiveDate>,
    #[schemars(
        with = "Option<String>",
        description = "Host with optional path prefix, such as github.com/minimaxir; no scheme, port or query. www. is ignored, other subdomains differ, path segments match whole and case-sensitive. With kind comment or story_id: comments on posts from that site"
    )]
    pub site: Option<SiteFilter>,
    #[schemars(
        with = "Option<String>",
        description = "Exact, case-sensitive username: letters, digits, '-' and '_' only, such as pg",
        extend("pattern" = "^[A-Za-z0-9_-]+$")
    )]
    pub author: Option<HnUsername>,
    #[schemars(
        with = "Option<String>",
        description = "Story whose comments to search: item ID such as 8863, or https://news.ycombinator.com/item?id=8863. Must be the story, not a comment"
    )]
    pub story_id: Option<HnItemId>,
    #[serde(default = "default_limit")]
    #[schemars(description = "Results per page, 1 to 1000 (default 20)")]
    pub limit: NonZeroU32,
    #[serde(default = "default_page")]
    #[schemars(
        description = "Page number from 1 (default 1); only the first 1000 results are reachable"
    )]
    pub page: NonZeroU32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    pub path: &'static str,
    pub params: Vec<(&'static str, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteThreads {
    ids: Vec<u64>,
    truncated: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct SearchResponse {
    #[serde(rename = "nbHits")]
    total: usize,
    #[serde(rename = "nbPages")]
    pages: usize,
    hits: Vec<Hit>,
    message: Option<String>,
}

fn numeric_text<'de, D: Deserializer<'de>>(source: D) -> Result<u64, D::Error> {
    String::deserialize(source)?
        .parse()
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
struct Hit {
    #[serde(rename = "objectID", deserialize_with = "numeric_text")]
    id: u64,
    #[serde(rename = "_tags")]
    tags: Vec<String>,
    author: Option<String>,
    created_at_i: Option<u64>,
    title: Option<String>,
    url: Option<String>,
    points: Option<u64>,
    num_comments: Option<u64>,
    story_text: Option<String>,
    comment_text: Option<String>,
    job_text: Option<String>,
    parent_id: Option<u64>,
    story_id: Option<u64>,
    story_title: Option<String>,
    story_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HnSearchItem {
    #[schemars(
        description = "For story, ask and show, pass to hn_read_item as item; for a comment, pass its story_id instead. Jobs, polls and poll options cannot be read"
    )]
    pub id: u64,
    #[schemars(description = "story, ask, show, comment, job, poll or pollopt")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Thread of a comment; pass to hn_read_item as item. Fails if the thread is a poll"
    )]
    pub story_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_url: Option<String>,
}

impl HnSearchItem {
    pub fn read_command(&self) -> Option<String> {
        match self.kind.as_str() {
            "story" | "ask" | "show" => Some(format!("mcptools hn read {}", self.id)),
            "comment" => self
                .story_id
                .map(|story| format!("mcptools hn read {story} --thread {}", self.id)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HnSearchOutput {
    pub items: Vec<HnSearchItem>,
    pub pagination: ListPaginationInfo,
    #[schemars(
        description = "More matches may exist than these pages reach; narrow with since and until"
    )]
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct SearchPlan {
    args: HnSearchArgs,
}

impl HnSearchArgs {
    pub fn from_json(arguments: Value) -> Result<Self, String> {
        let mut fields = match arguments {
            Value::Null => Map::new(),
            Value::Object(fields) => fields,
            _ => return Err("arguments must be an object".to_string()),
        };
        fields.retain(|_, value| !value.is_null());
        for (name, value) in &fields {
            let alone = Map::from_iter([(name.clone(), value.clone())]);
            serde_json::from_value::<Self>(Value::Object(alone))
                .map_err(|error| format!("{name}: {error}"))?;
        }
        serde_json::from_value(Value::Object(fields)).map_err(|error| error.to_string())
    }

    fn wants_comments(&self) -> bool {
        self.story_id.is_some() || self.kind == Some(HnKind::Comment)
    }

    fn text(&self) -> Option<&str> {
        self.query
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    fn command(&self, page: usize) -> String {
        let mut words = vec!["mcptools hn search".to_string()];
        let mut flag = |name: &str, value: Option<String>| {
            words.extend(value.map(|value| format!("--{name}={}", shell_word(&value))));
        };
        flag("kind", self.kind.map(|kind| kind.name().to_string()));
        flag("sort", self.sort.map(|sort| sort.name().to_string()));
        flag(
            "min-points",
            self.min_points.map(|points| points.to_string()),
        );
        flag("since", self.since.map(|day| day.to_string()));
        flag("until", self.until.map(|day| day.to_string()));
        flag("site", self.site.as_ref().map(SiteFilter::to_string));
        flag("author", self.author.as_ref().map(|name| name.0.clone()));
        flag("story-id", self.story_id.map(|id| id.0.to_string()));
        flag("limit", Some(self.limit.to_string()));
        flag("page", Some(page.to_string()));
        words.extend(self.text().map(|text| format!("-- {}", shell_word(text))));
        words.join(" ")
    }
}

fn shell_word(text: &str) -> String {
    let plain = text
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

fn day_start(day: NaiveDate) -> i64 {
    day.and_time(chrono::NaiveTime::MIN).and_utc().timestamp()
}

fn site_params(site: &SiteFilter, text: Option<&str>, tags: String) -> Vec<(&'static str, String)> {
    let mut params = vec![("typoTolerance", "false".to_string()), ("tags", tags)];
    match text {
        Some(text) => params.push(("query", format!("\"{site}\" {text}"))),
        None => {
            params.push(("query", format!("\"{site}\"")));
            params.push(("restrictSearchableAttributes", "url".to_string()));
        }
    }
    params
}

fn page_params(limit: u32, page_index: u32) -> [(&'static str, String); 3] {
    [
        ("hitsPerPage", limit.to_string()),
        ("page", page_index.to_string()),
        ("attributesToHighlight", "none".to_string()),
    ]
}

impl SearchPlan {
    pub fn new(args: HnSearchArgs) -> Result<Self, String> {
        let limit = args.limit.get();
        if limit > MAX_RESULTS {
            return Err(format!("limit: must be at most {MAX_RESULTS}; got {limit}"));
        }
        if u64::from(args.page.get() - 1) * u64::from(limit) >= u64::from(MAX_RESULTS) {
            return Err(format!(
                "page: only the first {MAX_RESULTS} results are reachable, so page {} with limit {limit} is out of range; narrow with since and until",
                args.page
            ));
        }
        if let (Some(since), Some(until)) = (args.since, args.until) {
            if since > until {
                return Err(format!("since: {since} is after until {until}"));
            }
        }
        if args.story_id.is_some() && args.kind.is_some_and(|kind| kind != HnKind::Comment) {
            return Err(
                "story_id: returns comments, so kind must be comment or omitted".to_string(),
            );
        }
        if args.wants_comments() && args.min_points.is_some_and(|points| points > 0) {
            return Err(
                "min_points: comment points are not public, so it cannot filter comments"
                    .to_string(),
            );
        }
        Ok(Self { args })
    }

    fn filtered_site(&self) -> Option<&SiteFilter> {
        self.args
            .site
            .as_ref()
            .filter(|_| !self.args.wants_comments())
    }

    pub fn site_lookup(&self) -> Option<SearchRequest> {
        let site = self
            .args
            .site
            .as_ref()
            .filter(|_| self.args.wants_comments())?;
        let tags = match self.args.story_id {
            Some(id) => format!("{SITE_POST_TAGS},story_{}", id.0),
            None => SITE_POST_TAGS.to_string(),
        };
        let mut params = site_params(site, None, tags);
        params.extend(page_params(MAX_RESULTS, 0));
        Some(SearchRequest {
            path: "search",
            params,
        })
    }

    pub fn threads(&self, response: &SearchResponse) -> Option<SiteThreads> {
        let mut ids: Vec<u64> = response
            .hits
            .iter()
            .filter(|hit| self.args.site.as_ref().is_none_or(|site| hit.is_on(site)))
            .map(|hit| hit.id)
            .collect();
        let truncated = response.is_partial() || ids.len() > MAX_SITE_THREADS;
        ids.truncate(MAX_SITE_THREADS);
        (!ids.is_empty()).then_some(SiteThreads { ids, truncated })
    }

    fn tags(&self, threads: Option<&SiteThreads>) -> Option<String> {
        let args = &self.args;
        let kind = if args.wants_comments() {
            Some(HnKind::Comment.tag())
        } else {
            args.kind
                .map(HnKind::tag)
                .or(args.site.as_ref().map(|_| SITE_POST_TAGS))
        };
        let thread = match threads {
            Some(threads) => {
                let ids: Vec<_> = threads.ids.iter().map(|id| format!("story_{id}")).collect();
                Some(format!("({})", ids.join(",")))
            }
            None => args.story_id.map(|id| format!("story_{}", id.0)),
        };
        let author = args
            .author
            .as_ref()
            .map(|name| format!("author_{}", name.0));
        let tags: Vec<String> = [kind.map(str::to_string), thread, author]
            .into_iter()
            .flatten()
            .collect();
        (!tags.is_empty()).then(|| tags.join(","))
    }

    fn numeric_filters(&self) -> Option<String> {
        let args = &self.args;
        let filters: Vec<String> = [
            args.min_points
                .filter(|points| *points > 0)
                .map(|points| format!("points>={points}")),
            args.since
                .map(|day| format!("created_at_i>={}", day_start(day))),
            args.until
                .map(|day| format!("created_at_i<{}", day_start(day) + SECONDS_PER_DAY)),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!filters.is_empty()).then(|| filters.join(","))
    }

    pub fn request(&self, threads: Option<&SiteThreads>) -> SearchRequest {
        let args = &self.args;
        let tags = self.tags(threads);
        let mut params = match self.filtered_site() {
            Some(site) => {
                let mut params = site_params(site, args.text(), tags.unwrap_or_default());
                params.extend(page_params(MAX_RESULTS, 0));
                params
            }
            None => {
                let mut params = page_params(args.limit.get(), args.page.get() - 1).to_vec();
                params.extend(tags.map(|tags| ("tags", tags)));
                params.extend(args.text().map(|text| ("query", text.to_string())));
                params
            }
        };
        params.extend(
            self.numeric_filters()
                .map(|filters| ("numericFilters", filters)),
        );
        SearchRequest {
            path: match args.sort {
                Some(HnSort::Date) => "search_by_date",
                Some(HnSort::Relevance) | None => "search",
            },
            params,
        }
    }

    pub fn output(
        &self,
        response: &SearchResponse,
        threads: Option<&SiteThreads>,
    ) -> HnSearchOutput {
        let limit = self.args.limit.get() as usize;
        let page = self.args.page.get() as usize;
        let (items, total_items, total_pages, truncated) = match self.filtered_site() {
            Some(site) => {
                let matching: Vec<&Hit> =
                    response.hits.iter().filter(|hit| hit.is_on(site)).collect();
                let items = matching
                    .iter()
                    .skip((page - 1) * limit)
                    .take(limit)
                    .map(|hit| hit.item())
                    .collect();
                let total = matching.len();
                (items, total, total.div_ceil(limit), response.is_partial())
            }
            None => (
                response.hits.iter().map(Hit::item).collect(),
                response.total,
                response.pages,
                response.total > MAX_RESULTS as usize
                    || threads.is_some_and(|threads| threads.truncated),
            ),
        };
        let previous = (page - 1).min(total_pages);
        HnSearchOutput {
            items,
            pagination: ListPaginationInfo {
                current_page: page,
                total_pages,
                total_items,
                limit,
                next_page_command: (page < total_pages).then(|| self.args.command(page + 1)),
                prev_page_command: (previous > 0).then(|| self.args.command(previous)),
            },
            truncated,
        }
    }
}

impl SearchResponse {
    fn is_partial(&self) -> bool {
        self.total > self.hits.len()
    }
}

impl Hit {
    fn is_on(&self, site: &SiteFilter) -> bool {
        self.url.as_deref().is_some_and(|url| site.matches(url))
    }

    fn kind(&self) -> &str {
        [
            ("ask_hn", "ask"),
            ("show_hn", "show"),
            ("story", "story"),
            ("comment", "comment"),
            ("job", "job"),
            ("poll", "poll"),
            ("pollopt", "pollopt"),
        ]
        .into_iter()
        .find(|(tag, _)| self.tags.iter().any(|own| own == tag))
        .map_or("unknown", |(_, kind)| kind)
    }

    fn item(&self) -> HnSearchItem {
        HnSearchItem {
            id: self.id,
            kind: self.kind().to_string(),
            title: self.title.clone(),
            url: self.url.clone(),
            author: self.author.clone(),
            score: self.points,
            time: format_timestamp(self.created_at_i),
            comments: self.num_comments,
            text: [&self.comment_text, &self.story_text, &self.job_text]
                .into_iter()
                .flatten()
                .find(|text| !text.is_empty())
                .map(|text| strip_html(text)),
            parent_id: self.parent_id,
            story_id: self.story_id.filter(|id| *id != self.id),
            story_title: self.story_title.clone(),
            story_url: self.story_url.clone(),
        }
    }
}

pub fn parse_response(status: u16, body: &str) -> Result<SearchResponse, String> {
    if !(200..300).contains(&status) {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|value| value["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| body.to_string());
        let detail: String = detail.trim().chars().take(300).collect();
        return Err(format!(
            "Hacker News search API returned HTTP {status}: {detail}"
        ));
    }
    let response: SearchResponse = serde_json::from_str(body).map_err(|error| {
        format!("Hacker News search API returned a malformed response: {error}")
    })?;
    match &response.message {
        Some(message) if response.hits.is_empty() => Err(format!(
            "Hacker News search API returned no results: {message}"
        )),
        _ => Ok(response),
    }
}
