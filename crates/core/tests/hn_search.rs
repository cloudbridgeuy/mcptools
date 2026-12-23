use mcptools_core::hn_search::{
    parse_response, HnItemId, HnSearchArgs, HnUsername, SearchPlan, SearchRequest, SiteFilter,
};
use serde_json::{json, Value};

fn args(value: Value) -> HnSearchArgs {
    HnSearchArgs::from_json(value).unwrap()
}

fn plan(value: Value) -> SearchPlan {
    SearchPlan::new(args(value)).unwrap()
}

fn param<'a>(request: &'a SearchRequest, name: &str) -> Option<&'a str> {
    request
        .params
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.as_str())
}

fn story(id: u64, url: &str) -> Value {
    json!({
        "objectID": id.to_string(), "_tags": ["story", "author_pg", format!("story_{id}")],
        "author": "pg", "created_at_i": 1609459200, "title": format!("Story {id}"),
        "url": url, "points": 10, "num_comments": 3, "story_id": id
    })
}

fn response(total: usize, pages: usize, hits: Vec<Value>) -> String {
    json!({"nbHits": total, "nbPages": pages, "page": 0, "hits": hits}).to_string()
}

fn ids(output: &mcptools_core::hn_search::HnSearchOutput) -> Vec<u64> {
    output.items.iter().map(|item| item.id).collect()
}

#[test]
fn no_filters_use_relevance_and_default_page() {
    let request = plan(json!({})).request(None);
    assert_eq!(request.path, "search");
    assert_eq!(param(&request, "hitsPerPage"), Some("20"));
    assert_eq!(param(&request, "page"), Some("0"));
    for name in ["query", "tags", "numericFilters"] {
        assert_eq!(param(&request, name), None, "{name}");
    }
}

#[test]
fn each_filter_maps_to_its_algolia_parameter() {
    for (input, name, want) in [
        (
            json!({"query": " rust async "}),
            "query",
            Some("rust async"),
        ),
        (json!({"query": "  "}), "query", None),
        (json!({"kind": "story"}), "tags", Some("story")),
        (json!({"kind": "comment"}), "tags", Some("comment")),
        (json!({"kind": "ask"}), "tags", Some("ask_hn")),
        (json!({"kind": "show"}), "tags", Some("show_hn")),
        (json!({"author": "p-g_1"}), "tags", Some("author_p-g_1")),
        (
            json!({"story_id": "8863"}),
            "tags",
            Some("comment,story_8863"),
        ),
        (
            json!({"min_points": 100}),
            "numericFilters",
            Some("points>=100"),
        ),
        (json!({"min_points": 0}), "numericFilters", None),
        (
            json!({"since": "2021-01-01"}),
            "numericFilters",
            Some("created_at_i>=1609459200"),
        ),
        (
            json!({"until": "2021-01-01"}),
            "numericFilters",
            Some("created_at_i<1609545600"),
        ),
        (json!({"limit": 5}), "hitsPerPage", Some("5")),
        (json!({"page": 3}), "page", Some("2")),
    ] {
        let request = plan(input.clone()).request(None);
        assert_eq!(param(&request, name), want, "{input}");
    }
    assert_eq!(
        plan(json!({"sort": "date"})).request(None).path,
        "search_by_date"
    );
    assert_eq!(
        plan(json!({"sort": "relevance"})).request(None).path,
        "search"
    );
}

#[test]
fn filters_combine_in_one_request() {
    let request = plan(json!({
        "query": "naughty", "kind": "show", "sort": "date", "min_points": 5,
        "since": "2021-01-01", "until": "2021-01-02",
        "site": "github.com/minimaxir", "author": "minimaxir", "limit": 7, "page": 2
    }))
    .request(None);
    assert_eq!(request.path, "search_by_date");
    assert_eq!(
        param(&request, "query"),
        Some("\"github.com/minimaxir\" naughty")
    );
    assert_eq!(param(&request, "tags"), Some("show_hn,author_minimaxir"));
    assert_eq!(
        param(&request, "numericFilters"),
        Some("points>=5,created_at_i>=1609459200,created_at_i<1609632000")
    );
    assert_eq!(param(&request, "hitsPerPage"), Some("1000"));
    assert_eq!(param(&request, "page"), Some("0"));
}

#[test]
fn site_alone_searches_only_the_url_of_posts() {
    let request = plan(json!({"site": "github.com"})).request(None);
    assert_eq!(param(&request, "query"), Some("\"github.com\""));
    assert_eq!(param(&request, "restrictSearchableAttributes"), Some("url"));
    assert_eq!(param(&request, "typoTolerance"), Some("false"));
    assert_eq!(param(&request, "tags"), Some("(story,job)"));
}

#[test]
fn site_matches_host_and_whole_path_segments() {
    let site: SiteFilter = "GitHub.com/minimaxir/".parse().unwrap();
    for url in [
        "https://github.com/minimaxir",
        "http://www.github.com/minimaxir/repo?x=1#y",
        "https://GITHUB.com/minimaxir/",
        "https://github.com/%6Dinimaxir/repo",
    ] {
        assert!(site.matches(url), "{url}");
    }
    for url in [
        "https://github.com/minimaxir2/repo",
        "https://github.com/other/minimaxir",
        "https://gist.github.com/minimaxir",
        "https://github.com.evil.com/minimaxir",
        "https://evil.com/github.com/minimaxir",
        "https://evil.com/?u=https://github.com/minimaxir",
        "https://github.com@evil.com/minimaxir",
        "https://github.com/",
        "not a url",
        "",
    ] {
        assert!(!site.matches(url), "{url}");
    }
    let host: SiteFilter = "www.example.com".parse().unwrap();
    assert!(host.matches("https://example.com"));
    assert!(host.matches("https://www.example.com/any/path"));
    assert!(!host.matches("https://blog.example.com/"));
}

#[test]
fn site_results_are_filtered_before_paging() {
    let hits = vec![
        story(1, "https://github.com/minimaxir/a"),
        story(2, "https://github.com/minimaxir2/b"),
        story(3, "https://github.com/minimaxir/c"),
        story(4, "https://github.com/minimaxir/d"),
    ];
    let body = parse_response(200, &response(4, 1, hits.clone())).unwrap();
    let input = |page: u32| json!({"site": "github.com/minimaxir", "limit": 2, "page": page});
    let first = plan(input(1)).output(&body, None);
    assert_eq!(ids(&first), [1, 3]);
    assert_eq!(first.pagination.total_items, 3);
    assert_eq!(first.pagination.total_pages, 2);
    assert!(!first.truncated);
    assert!(first.pagination.next_page_command.is_some());
    let second = plan(input(2)).output(&body, None);
    assert_eq!(ids(&second), [4]);
    assert_eq!(second.pagination.next_page_command, None);
    let third = plan(input(3)).output(&body, None);
    assert!(third.items.is_empty());
    let capped = parse_response(200, &response(5000, 1, hits)).unwrap();
    assert!(plan(input(1)).output(&capped, None).truncated);
}

#[test]
fn comments_on_a_site_are_found_through_its_stories() {
    let plan = plan(json!({
        "query": "license", "kind": "comment", "site": "github.com/minimaxir",
        "author": "pg", "since": "2021-01-01", "sort": "date"
    }));
    let lookup = plan.site_lookup().unwrap();
    assert_eq!(lookup.path, "search");
    assert_eq!(param(&lookup, "query"), Some("\"github.com/minimaxir\""));
    assert_eq!(param(&lookup, "tags"), Some("(story,job)"));
    assert_eq!(param(&lookup, "numericFilters"), None);
    let stories = parse_response(
        200,
        &response(
            3,
            1,
            vec![
                story(1, "https://github.com/minimaxir/a"),
                story(2, "https://github.com/minimaxir2/b"),
                story(3, "https://github.com/minimaxir/c"),
            ],
        ),
    )
    .unwrap();
    let threads = plan.threads(&stories).unwrap();
    let request = plan.request(Some(&threads));
    assert_eq!(request.path, "search_by_date");
    assert_eq!(param(&request, "query"), Some("license"));
    assert_eq!(
        param(&request, "tags"),
        Some("comment,(story_1,story_3),author_pg")
    );
    assert_eq!(
        param(&request, "numericFilters"),
        Some("created_at_i>=1609459200")
    );
}

#[test]
fn comments_on_a_site_cap_threads_and_report_truncation() {
    let plan = plan(json!({"kind": "comment", "site": "example.com"}));
    let hits = (1..=200)
        .map(|id| story(id, "https://example.com/"))
        .collect();
    let stories = parse_response(200, &response(200, 1, hits)).unwrap();
    let threads = plan.threads(&stories).unwrap();
    let request = plan.request(Some(&threads));
    assert_eq!(
        param(&request, "tags").unwrap().matches("story_").count(),
        150
    );
    let empty = parse_response(200, &response(0, 0, vec![])).unwrap();
    assert!(plan.output(&empty, Some(&threads)).truncated);
    assert!(plan.threads(&empty).is_none());
}

#[test]
fn story_id_with_site_looks_up_only_that_story() {
    let plan = plan(json!({"story_id": 8863, "site": "getdropbox.com"}));
    assert_eq!(
        param(&plan.site_lookup().unwrap(), "tags"),
        Some("(story,job),story_8863")
    );
}

#[test]
fn only_comment_searches_on_a_site_need_a_lookup() {
    assert!(plan(json!({"story_id": 8863})).site_lookup().is_none());
    assert!(plan(json!({"site": "example.com"})).site_lookup().is_none());
}

#[test]
fn invalid_fields_are_rejected_by_name() {
    for (field, value) in [
        ("since", json!("2024-13-01")),
        ("since", json!("2024-1-5")),
        ("since", json!("yesterday")),
        ("until", json!("2023-02-29")),
        ("until", json!("2024-01-01T00:00:00Z")),
        ("until", json!(20240101)),
        ("site", json!("")),
        ("site", json!("github")),
        ("site", json!("https://github.com/minimaxir")),
        ("site", json!("github.com:443")),
        ("site", json!("user@github.com")),
        ("site", json!("github.com/a b")),
        ("site", json!("github.com/a\"b")),
        ("site", json!("github.com/a?b=c")),
        ("site", json!("github.com/a#b")),
        ("site", json!("-github.com")),
        ("site", json!("github..com")),
        ("author", json!("")),
        ("author", json!("pg,story")),
        ("author", json!("(pg)")),
        ("author", json!("p g")),
        ("author", json!("pé")),
        ("story_id", json!("")),
        ("story_id", json!("0")),
        ("story_id", json!(0)),
        ("story_id", json!("-1")),
        ("story_id", json!("8863,story_1")),
        ("story_id", json!("https://example.com/item?id=8863")),
        (
            "story_id",
            json!("https://news.ycombinator.com/user?id=8863"),
        ),
        ("story_id", json!("https://news.ycombinator.com/item?id=x")),
        ("limit", json!(0)),
        ("page", json!(0)),
        ("limit", json!(-1)),
        ("kind", json!("job")),
        ("sort", json!("points")),
        ("min_points", json!(-5)),
        ("unknown", json!(1)),
    ] {
        let error = HnSearchArgs::from_json(json!({field: value})).unwrap_err();
        assert!(error.starts_with(&format!("{field}: ")), "{value}: {error}");
    }
    assert!(HnSearchArgs::from_json(json!([])).is_err());
}

#[test]
fn contradictory_or_unreachable_filters_are_rejected_by_name() {
    for (input, field) in [
        (
            json!({"since": "2024-02-01", "until": "2024-01-01"}),
            "since",
        ),
        (json!({"story_id": "8863", "kind": "story"}), "story_id"),
        (json!({"story_id": "8863", "min_points": 1}), "min_points"),
        (json!({"kind": "comment", "min_points": 1}), "min_points"),
        (json!({"limit": 1001}), "limit"),
        (json!({"limit": 100, "page": 11}), "page"),
        (json!({"limit": 1000, "page": u32::MAX}), "page"),
    ] {
        let error = SearchPlan::new(args(input.clone())).err().unwrap();
        assert!(error.starts_with(&format!("{field}: ")), "{input}: {error}");
    }
    for input in [
        json!({"since": "2024-01-01", "until": "2024-01-01"}),
        json!({"limit": 100, "page": 10}),
        json!({"limit": 300, "page": 4}),
        json!({"story_id": "8863", "kind": "comment", "min_points": 0}),
    ] {
        assert!(SearchPlan::new(args(input.clone())).is_ok(), "{input}");
    }
}

#[test]
fn nulls_and_valid_text_forms_are_accepted() {
    args(json!({"query": null, "limit": null, "page": null, "since": null, "site": null}));
    HnSearchArgs::from_json(Value::Null).unwrap();
    for id in [
        "8863",
        "https://news.ycombinator.com/item?id=8863",
        "http://news.ycombinator.com/item?id=8863&p=2#9224",
    ] {
        assert_eq!(id.parse::<HnItemId>().unwrap().get(), 8863, "{id}");
    }
    assert_eq!("p-g_1".parse::<HnUsername>().unwrap().as_str(), "p-g_1");
}

#[test]
fn story_hit_carries_what_hn_read_item_needs() {
    let mut hit = story(8863, "https://example.com/");
    hit["story_text"] = json!("<i>Hi</i> &amp; bye");
    hit["_tags"] = json!(["story", "author_pg", "story_8863", "show_hn"]);
    let body = parse_response(200, &response(2500, 50, vec![hit])).unwrap();
    let output = plan(json!({"query": "x"})).output(&body, None);
    assert_eq!(
        serde_json::to_value(&output.items[0]).unwrap(),
        json!({
            "id": 8863, "kind": "show", "title": "Story 8863", "url": "https://example.com/",
            "author": "pg", "score": 10, "time": "2021-01-01 00:00:00 UTC", "comments": 3,
            "text": "Hi & bye"
        })
    );
    assert_eq!(output.pagination.total_items, 2500);
    assert_eq!(output.pagination.total_pages, 50);
    assert!(output.truncated);
}

#[test]
fn comment_hit_carries_its_thread() {
    let hit = json!({
        "objectID": "9224", "_tags": ["comment", "author_BrandonM", "story_8863"],
        "author": "BrandonM", "created_at_i": 1175786214, "comment_text": "I have a few qualms",
        "parent_id": 8863, "story_id": 8863, "story_title": "Dropbox",
        "story_url": "http://www.getdropbox.com/", "points": null
    });
    let body = parse_response(200, &response(1, 1, vec![hit])).unwrap();
    let output = plan(json!({"story_id": "8863"})).output(&body, None);
    assert_eq!(
        serde_json::to_value(&output.items[0]).unwrap(),
        json!({
            "id": 9224, "kind": "comment", "author": "BrandonM", "time": "2007-04-05 15:16:54 UTC",
            "text": "I have a few qualms", "parent_id": 8863, "story_id": 8863,
            "story_title": "Dropbox", "story_url": "http://www.getdropbox.com/"
        })
    );
    assert!(!output.truncated);
}

#[test]
fn zero_hits_is_an_empty_success() {
    let body = parse_response(200, &response(0, 0, vec![])).unwrap();
    let output = plan(json!({"query": "zzxxqq"})).output(&body, None);
    assert!(output.items.is_empty());
    assert_eq!(output.pagination.total_items, 0);
    assert_eq!(output.pagination.next_page_command, None);
    assert_eq!(output.pagination.prev_page_command, None);
    assert!(!output.truncated);
}

#[test]
fn page_commands_repeat_every_filter_safely_quoted() {
    let body = parse_response(200, &response(500, 50, vec![])).unwrap();
    let output = plan(json!({
        "query": "-it's $(rm)", "kind": "story", "sort": "date", "min_points": 5,
        "since": "2021-01-01", "until": "2021-02-01", "author": "-pg",
        "limit": 10, "page": 2
    }))
    .output(&body, None);
    let command = |page: u32| {
        format!(
            "mcptools hn search --kind=story --sort=date --min-points=5 --since=2021-01-01 \
             --until=2021-02-01 --author=-pg --limit=10 --page={page} -- '-it'\\''s $(rm)'"
        )
    };
    assert_eq!(output.pagination.next_page_command, Some(command(3)));
    assert_eq!(output.pagination.prev_page_command, Some(command(1)));
    let body = parse_response(200, &response(0, 0, vec![])).unwrap();
    let output = plan(json!({"site": "a.com/x$y"})).output(&body, None);
    assert_eq!(output.pagination.next_page_command, None);
    let past = plan(json!({"story_id": 1, "page": 9})).output(
        &parse_response(200, &response(30, 2, vec![])).unwrap(),
        None,
    );
    assert_eq!(
        past.pagination.prev_page_command.as_deref(),
        Some("mcptools hn search --story-id=1 --limit=20 --page=2")
    );
}

#[test]
fn api_failures_and_malformed_bodies_are_clear_errors() {
    for (status, body, want) in [
        (
            400,
            r#"{"message":"Invalid syntax"}"#,
            "HTTP 400: Invalid syntax",
        ),
        (502, "<html>bad gateway</html>", "HTTP 502"),
        (200, "<html>", "malformed response"),
        (200, r#"{"message":"x"}"#, "malformed response"),
        (
            200,
            r#"{"nbHits":1,"nbPages":1,"hits":[{"objectID":"abc","_tags":[]}]}"#,
            "malformed response",
        ),
        (
            200,
            r#"{"nbHits":0,"nbPages":0,"hits":[],"message":"you can only fetch the 1000 hits"}"#,
            "you can only fetch the 1000 hits",
        ),
    ] {
        let error = parse_response(status, body).err().unwrap();
        assert!(error.contains(want), "{error}");
        assert!(error.contains("Hacker News search API"), "{error}");
    }
    let long = parse_response(500, &"é".repeat(5000)).err().unwrap();
    assert!(long.chars().count() < 400);
}
