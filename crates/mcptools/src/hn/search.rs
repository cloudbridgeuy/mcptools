use crate::prelude::{eprintln, println, *};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use colored::Colorize;
use mcptools_core::hn_search::{
    parse_day, parse_response, HnItemId, HnKind, HnSearchArgs, HnSearchItem, HnSearchOutput,
    HnSort, HnUsername, NaiveDate, SearchPlan, SearchRequest, SearchResponse, SiteFilter,
};
use std::num::NonZeroU32;
use std::time::Duration;

const SEARCH_API_BASE: &str = "https://hn.algolia.com/api/v1";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, clap::Args, Clone)]
pub struct SearchOptions {
    #[arg(
        value_name = "QUERY",
        help = "Free text; all words must match, small typos are tolerated. Omit to list by filters only"
    )]
    query: Option<String>,

    #[arg(
        long,
        help = "Only this kind; story includes ask and show",
        value_parser = PossibleValuesParser::new(HnKind::NAMES).try_map(|name| name.parse::<HnKind>())
    )]
    kind: Option<HnKind>,

    #[arg(
        long,
        help = "relevance (default) or date (newest first)",
        value_parser = PossibleValuesParser::new(HnSort::NAMES).try_map(|name| name.parse::<HnSort>())
    )]
    sort: Option<HnSort>,

    #[arg(long, value_name = "POINTS", help = "Minimum points; posts only")]
    min_points: Option<u32>,

    #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_day, help = "First UTC day, inclusive")]
    since: Option<NaiveDate>,

    #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_day, help = "Last UTC day, inclusive")]
    until: Option<NaiveDate>,

    #[arg(
        long,
        value_name = "HOST[/PATH]",
        help = "Posts on this host and path prefix, such as github.com/minimaxir"
    )]
    site: Option<SiteFilter>,

    #[arg(long, value_name = "USERNAME", help = "Exact, case-sensitive username")]
    author: Option<HnUsername>,

    #[arg(
        long,
        value_name = "ID_OR_URL",
        help = "Search the comments of this story"
    )]
    story_id: Option<HnItemId>,

    #[arg(
        short,
        long,
        env = "HN_LIMIT",
        default_value = "20",
        help = "Results per page, 1 to 1000"
    )]
    limit: NonZeroU32,

    #[arg(short, long, default_value = "1", help = "Page number (1-indexed)")]
    page: NonZeroU32,

    #[arg(long, help = "Output as JSON")]
    json: bool,
}

impl From<SearchOptions> for HnSearchArgs {
    fn from(options: SearchOptions) -> Self {
        Self {
            query: options.query,
            kind: options.kind,
            sort: options.sort,
            min_points: options.min_points,
            since: options.since,
            until: options.until,
            site: options.site,
            author: options.author,
            story_id: options.story_id,
            limit: options.limit,
            page: options.page,
        }
    }
}

pub async fn run(options: SearchOptions, global: crate::Global) -> Result<()> {
    let json = options.json;
    let plan = SearchPlan::new(options.into()).map_err(|error| eyre!(error))?;
    if global.verbose {
        eprintln!("Searching {SEARCH_API_BASE}...");
    }
    let output = search_data(&plan).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        println!("{}", format_text(&output));
    }
    Ok(())
}

pub async fn search_data(plan: &SearchPlan) -> Result<HnSearchOutput> {
    search_at(SEARCH_API_BASE, plan).await
}

async fn search_at(base: &str, plan: &SearchPlan) -> Result<HnSearchOutput> {
    let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
    let threads = match plan.site_lookup() {
        Some(lookup) => match plan.threads(&fetch(&client, base, lookup).await?) {
            Some(threads) => Some(threads),
            None => return Ok(plan.output(&SearchResponse::default(), None)),
        },
        None => None,
    };
    let response = fetch(&client, base, plan.request(threads.as_ref())).await?;
    Ok(plan.output(&response, threads.as_ref()))
}

async fn fetch(
    client: &reqwest::Client,
    base: &str,
    request: SearchRequest,
) -> Result<SearchResponse> {
    let failed = |error| eyre!("Failed to reach the Hacker News search API: {error}");
    let response = client
        .get(format!("{base}/{}", request.path))
        .query(&request.params)
        .send()
        .await
        .map_err(failed)?;
    let status = response.status().as_u16();
    let body = response.text().await.map_err(failed)?;
    parse_response(status, &body).map_err(|error| eyre!(error))
}

fn format_item(item: &HnSearchItem) -> String {
    let heading = item.title.as_ref().or(item.story_title.as_ref());
    let mut lines = vec![format!(
        "{} {}",
        format!("[{}]", item.kind).yellow().bold(),
        heading.map_or("(No title)", String::as_str).bold()
    )];
    if let Some(url) = item.url.as_ref().or(item.story_url.as_ref()) {
        lines.push(format!("    {}", url.cyan().underline()));
    }
    let facts = [
        item.author.as_ref().map(|author| format!("By: {author}")),
        item.score.map(|score| format!("Score: {score}")),
        item.comments.map(|count| format!("Comments: {count}")),
        item.time.as_ref().map(|time| format!("Time: {time}")),
    ];
    lines.push(format!(
        "    {}",
        facts.into_iter().flatten().collect::<Vec<_>>().join(" | ")
    ));
    if let Some(text) = &item.text {
        lines.extend(text.lines().map(|line| format!("    {line}")));
    }
    lines.extend(
        item.read_command()
            .map(|command| format!("    {}", command.green())),
    );
    lines.join("\n")
}

fn format_text(output: &HnSearchOutput) -> String {
    let pagination = &output.pagination;
    let mut blocks: Vec<String> = output.items.iter().map(format_item).collect();
    if blocks.is_empty() {
        blocks.push("No results.".to_string());
    }
    blocks.push(format!(
        "Page {} of {} ({} results)",
        pagination.current_page, pagination.total_pages, pagination.total_items
    ));
    if output.truncated {
        blocks.push(
            "More matches may exist than these pages reach; narrow with --since and --until."
                .to_string(),
        );
    }
    for (label, command) in [
        ("Next page", &pagination.next_page_command),
        ("Previous page", &pagination.prev_page_command),
    ] {
        blocks.extend(
            command
                .as_ref()
                .map(|command| format!("{label}: {command}")),
        );
    }
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;
    use wiremock::matchers::{path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn plan(value: serde_json::Value) -> SearchPlan {
        SearchPlan::new(HnSearchArgs::from_json(value).unwrap()).unwrap()
    }

    fn hits(items: serde_json::Value) -> ResponseTemplate {
        let total = items.as_array().unwrap().len();
        ResponseTemplate::new(200)
            .set_body_json(json!({"nbHits": total, "nbPages": 1, "hits": items}))
    }

    fn parse(words: &[&str]) -> Result<HnSearchArgs, clap::Error> {
        let app = crate::hn::App::try_parse_from(["hn", "search"].iter().chain(words))?;
        match app.command {
            crate::hn::Commands::Search(options) => Ok(options.into()),
            _ => Err(clap::Error::new(clap::error::ErrorKind::InvalidSubcommand)),
        }
    }

    #[test]
    fn cli_flags_build_the_same_arguments_as_mcp() {
        let cli = parse(&[
            "--kind=story",
            "--sort=date",
            "--min-points=5",
            "--since=2021-01-01",
            "--until=2021-02-01",
            "--site=github.com/minimaxir",
            "--author=-pg",
            "--limit=10",
            "--page=2",
            "--",
            "-it's",
        ])
        .unwrap();
        let mcp = HnSearchArgs::from_json(json!({
            "query": "-it's", "kind": "story", "sort": "date", "min_points": 5,
            "since": "2021-01-01", "until": "2021-02-01", "site": "github.com/minimaxir",
            "author": "-pg", "limit": 10, "page": 2
        }))
        .unwrap();
        assert_eq!(cli, mcp);
    }

    #[test]
    fn cli_rejects_invalid_values_naming_the_flag() {
        for (flag, value) in [
            ("--kind", "job"),
            ("--sort", "points"),
            ("--since", "2024-13-01"),
            ("--until", "x"),
            ("--site", "https://github.com"),
            ("--author", "a,b"),
            ("--story-id", "abc"),
            ("--limit", "0"),
            ("--page", "0"),
        ] {
            let error = parse(&[&format!("{flag}={value}")]).unwrap_err();
            assert!(error.to_string().contains(flag), "{error}");
        }
    }

    #[tokio::test]
    async fn sends_encoded_parameters_and_returns_items() {
        let server = MockServer::start().await;
        Mock::given(path("/search_by_date"))
            .and(query_param("query", "a&b=c"))
            .and(query_param("tags", "comment,story_8863"))
            .and(query_param("numericFilters", "created_at_i>=1609459200"))
            .respond_with(hits(json!([{"objectID": "9224", "_tags": ["comment"]}])))
            .expect(1)
            .mount(&server)
            .await;
        let plan = plan(json!({
            "query": "a&b=c", "story_id": "8863", "since": "2021-01-01", "sort": "date"
        }));
        let output = search_at(&server.uri(), &plan).await.unwrap();
        assert_eq!(output.items[0].id, 9224);
    }

    #[tokio::test]
    async fn site_comments_search_the_matching_stories_only() {
        let server = MockServer::start().await;
        Mock::given(path("/search"))
            .and(query_param("tags", "(story,job)"))
            .respond_with(hits(json!([
                {"objectID": "1", "_tags": ["story"], "url": "https://a.com/x"},
                {"objectID": "2", "_tags": ["story"], "url": "https://b.com/a.com"}
            ])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/search"))
            .and(query_param("tags", "comment,(story_1)"))
            .respond_with(hits(json!([{"objectID": "7", "_tags": ["comment"]}])))
            .expect(1)
            .mount(&server)
            .await;
        let plan = plan(json!({"kind": "comment", "site": "a.com"}));
        let output = search_at(&server.uri(), &plan).await.unwrap();
        assert_eq!(output.items[0].id, 7);
    }

    #[tokio::test]
    async fn site_comments_without_a_matching_story_stop_after_the_lookup() {
        let server = MockServer::start().await;
        Mock::given(path("/search"))
            .respond_with(hits(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        let plan = plan(json!({"kind": "comment", "site": "a.com"}));
        let output = search_at(&server.uri(), &plan).await.unwrap();
        assert!(output.items.is_empty());
        assert_eq!(output.pagination.total_items, 0);
        assert!(!output.truncated);
    }

    #[tokio::test]
    async fn failures_are_clear_errors() {
        let server = MockServer::start().await;
        Mock::given(path("/search"))
            .respond_with(ResponseTemplate::new(503).set_body_string("down"))
            .mount(&server)
            .await;
        let plan = plan(json!({"query": "x"}));
        let error = search_at(&server.uri(), &plan).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Hacker News search API returned HTTP 503: down"
        );
        let error = search_at("http://127.0.0.1:1", &plan).await.unwrap_err();
        assert!(error
            .to_string()
            .starts_with("Failed to reach the Hacker News search API"));
    }

    #[test]
    fn text_output_suggests_only_reads_that_work() {
        colored::control::set_override(false);
        for (item, want) in [
            (
                json!({"id": 1, "kind": "story"}),
                Some("mcptools hn read 1"),
            ),
            (json!({"id": 2, "kind": "ask"}), Some("mcptools hn read 2")),
            (json!({"id": 3, "kind": "show"}), Some("mcptools hn read 3")),
            (
                json!({"id": 9224, "kind": "comment", "story_id": 8863}),
                Some("mcptools hn read 8863 --thread 9224"),
            ),
            (json!({"id": 4, "kind": "comment"}), None),
            (json!({"id": 5, "kind": "job"}), None),
            (json!({"id": 6, "kind": "poll"}), None),
            (json!({"id": 7, "kind": "pollopt", "story_id": 6}), None),
            (json!({"id": 8, "kind": "unknown"}), None),
        ] {
            let text = format_item(&serde_json::from_value(item.clone()).unwrap());
            let suggested = text
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with("mcptools hn read"));
            assert_eq!(suggested, want, "{item}");
        }
    }

    #[test]
    fn text_output_shows_results_and_navigation() {
        let output: HnSearchOutput = serde_json::from_value(json!({
            "items": [{"id": 9224, "kind": "comment", "author": "BrandonM", "text": "qualms",
                       "story_id": 8863, "story_title": "Dropbox"}],
            "pagination": {"current_page": 1, "total_pages": 2, "total_items": 21, "limit": 20,
                           "next_page_command": "mcptools hn search --page=2"},
            "truncated": true
        }))
        .unwrap();
        let text = format_text(&output);
        for want in [
            "Dropbox",
            "BrandonM",
            "qualms",
            "mcptools hn read 8863 --thread 9224",
            "Page 1 of 2 (21 results)",
            "narrow with --since",
            "Next page: mcptools hn search --page=2",
        ] {
            assert!(text.contains(want), "missing {want} in {text}");
        }
    }
}
