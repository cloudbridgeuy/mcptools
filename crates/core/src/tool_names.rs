use serde_json::Value;

pub struct CatalogEntry<'a> {
    pub name: &'a str,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Resolved(String),
    Suggest(Vec<String>),
}

const MAX_SUGGESTIONS: usize = 3;
const AUTO_RESOLVE_SCORE: f64 = 0.85;
const AUTO_RESOLVE_GAP: f64 = 0.1;

const SYNONYMS: &[(&str, &str)] = &[
    ("destroy", "delete"),
    ("remove", "delete"),
    ("del", "delete"),
    ("view", "get"),
    ("show", "get"),
    ("read", "get"),
    ("fetch", "get"),
    ("find", "search"),
    ("lookup", "search"),
    ("add", "create"),
    ("new", "create"),
    ("edit", "update"),
    ("modify", "update"),
    ("ticket", "issue"),
];

fn normalize(name: &str) -> Vec<&str> {
    let mut tokens: Vec<&str> = Vec::new();
    for token in name.split('_').filter(|token| !token.is_empty()) {
        let token = SYNONYMS
            .iter()
            .find(|(from, _)| *from == token)
            .map_or(token, |(_, to)| *to);
        if token == "request" && tokens.last() == Some(&"pull") {
            tokens.pop();
            tokens.push("pr");
        } else {
            tokens.push(token);
        }
    }
    tokens
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

fn similarity(requested: &[&str], candidate: &[&str]) -> f64 {
    let (left, right) = (requested.join("_"), candidate.join("_"));
    let longest = left.chars().count().max(right.chars().count()).max(1);
    let character = 1.0 - edit_distance(&left, &right) as f64 / longest as f64;
    let shared = requested.iter().filter(|t| candidate.contains(t)).count();
    let union = requested.len() + candidate.len() - shared;
    let overlap = if union == 0 {
        0.0
    } else {
        shared as f64 / union as f64
    };
    character.max(overlap)
}

pub fn resolve(requested: &str, catalog: &[CatalogEntry]) -> Resolution {
    if catalog.iter().any(|entry| entry.name == requested) {
        return Resolution::Resolved(requested.to_string());
    }
    let wanted = normalize(requested);
    let mut ranked: Vec<(f64, &CatalogEntry)> = catalog
        .iter()
        .map(|entry| (similarity(&wanted, &normalize(entry.name)), entry))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    if let Some((score, best)) = ranked.first() {
        let clear = ranked
            .get(1)
            .is_none_or(|(second, _)| score - second >= AUTO_RESOLVE_GAP);
        if best.read && *score >= AUTO_RESOLVE_SCORE && clear {
            return Resolution::Resolved(best.name.to_string());
        }
    }
    Resolution::Suggest(
        ranked
            .iter()
            .take(MAX_SUGGESTIONS)
            .map(|(_, entry)| entry.name.to_string())
            .collect(),
    )
}

pub fn suggestion_message(requested: &str, candidates: &[String]) -> String {
    if candidates.is_empty() {
        format!("Unknown tool: {requested}")
    } else {
        format!(
            "Unknown tool: {requested}; did you mean {}?",
            candidates.join(", ")
        )
    }
}

fn is_tool_like(identifier: &str) -> bool {
    let mut parts = identifier.split('_');
    let first_ok = parts.next().is_some_and(|part| {
        part.starts_with(|c: char| c.is_ascii_lowercase())
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    });
    let mut rest = 0;
    let rest_ok = parts.all(|part| {
        rest += 1;
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    });
    first_ok && rest_ok && rest > 0
}

pub fn called_identifiers(code: &str) -> Vec<String> {
    let chars: Vec<char> = code.chars().collect();
    let mut found: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '\'' | '"' | '`') {
            i += 1;
            while i < chars.len() && chars[i] != c {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let identifier: String = chars[start..i].iter().collect();
            let member = chars[..start]
                .iter()
                .rev()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| *c == '.');
            let called = chars[i..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| *c == '(');
            if called && !member && is_tool_like(&identifier) && !found.contains(&identifier) {
                found.push(identifier);
            }
        } else {
            i += 1;
        }
    }
    found
}

pub fn missing_field_hint(message: &str, input: &Value, properties: &[&str]) -> Option<String> {
    const MARKER: &str = "missing field `";
    let after = &message[message.find(MARKER)? + MARKER.len()..];
    let expected = &after[..after.find('`')?];
    if !properties.contains(&expected) {
        return None;
    }
    let mut unknown = input
        .as_object()?
        .keys()
        .filter(|key| !properties.contains(&key.as_str()));
    let got = unknown.next()?;
    if unknown.next().is_some() {
        return None;
    }
    Some(format!("did you mean {expected}? (got {got})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CATALOG: &[(&str, bool)] = &[
        ("linear_issue_get", true),
        ("linear_issue_list", true),
        ("linear_issue_delete", false),
        ("linear_issue_create", false),
        ("linear_issue_update", false),
        ("linear_comment_delete", false),
        ("bitbucket_pr_read", true),
        ("bitbucket_pr_comment_list", true),
        ("jira_search", true),
        ("jira_create", false),
        ("trace_get", true),
        ("trace_list", true),
    ];

    fn catalog() -> Vec<CatalogEntry<'static>> {
        CATALOG
            .iter()
            .map(|(name, read)| CatalogEntry { name, read: *read })
            .collect()
    }

    fn resolved(name: &str) -> Resolution {
        Resolution::Resolved(name.to_string())
    }

    fn suggestions(requested: &str) -> Vec<String> {
        match resolve(requested, &catalog()) {
            Resolution::Suggest(names) => names,
            other => panic!("expected suggestions, got {other:?}"),
        }
    }

    #[test]
    fn exact_name_resolves_to_itself() {
        assert_eq!(
            resolve("linear_issue_delete", &catalog()),
            resolved("linear_issue_delete")
        );
    }

    #[test]
    fn noun_and_read_verb_synonyms_resolve_read_tools() {
        assert_eq!(
            resolve("linear_ticket_view", &catalog()),
            resolved("linear_issue_get")
        );
        assert_eq!(
            resolve("linear_issue_show", &catalog()),
            resolved("linear_issue_get")
        );
        assert_eq!(resolve("jira_find", &catalog()), resolved("jira_search"));
    }

    #[test]
    fn pull_request_noun_matches_pr() {
        assert_eq!(
            resolve("bitbucket_pull_request_get", &catalog()),
            resolved("bitbucket_pr_read")
        );
    }

    #[test]
    fn write_target_never_auto_resolves() {
        for requested in [
            "linear_ticket_destroy",
            "linear_issue_remove",
            "linear_ticket_new",
            "jira_add",
            "linear_issue_edit",
        ] {
            assert!(matches!(
                resolve(requested, &catalog()),
                Resolution::Suggest(_)
            ));
        }
        assert_eq!(
            suggestions("linear_ticket_destroy")[0],
            "linear_issue_delete"
        );
        assert_eq!(suggestions("linear_issue_edit")[0], "linear_issue_update");
    }

    #[test]
    fn small_typo_on_read_tool_resolves() {
        assert_eq!(
            resolve("linear_issue_gt", &catalog()),
            resolved("linear_issue_get")
        );
    }

    #[test]
    fn ambiguous_match_suggests_instead_of_resolving() {
        let names = suggestions("trace_x");
        assert!(names.contains(&"trace_get".to_string()));
        assert!(names.contains(&"trace_list".to_string()));
    }

    #[test]
    fn nonsense_still_lists_up_to_three_candidates() {
        let names = suggestions("zzzzqqqq_wwww");
        assert_eq!(names.len(), 3);
        let again = suggestions("zzzzqqqq_wwww");
        assert_eq!(names, again);
    }

    #[test]
    fn empty_catalog_has_no_candidates() {
        assert_eq!(resolve("x_y", &[]), Resolution::Suggest(Vec::new()));
    }

    #[test]
    fn message_names_request_and_candidates() {
        let message = suggestion_message(
            "linear_ticket_destroy",
            &[
                "linear_issue_delete".to_string(),
                "linear_comment_delete".to_string(),
            ],
        );
        assert_eq!(
            message,
            "Unknown tool: linear_ticket_destroy; did you mean linear_issue_delete, linear_comment_delete?"
        );
        assert_eq!(suggestion_message("x_y", &[]), "Unknown tool: x_y");
    }

    #[test]
    fn called_identifiers_finds_snake_case_calls_only() {
        let code = "const a = await foo_bar({x: 1}); obj.baz_qux(); const f = (x) => x; my_fn (); console.log(1); camelCase(); 'str_in(' ; _lead(); Mixed_Case()";
        let mut found = called_identifiers(code);
        found.sort();
        assert_eq!(found, ["foo_bar", "my_fn"]);
    }

    #[test]
    fn called_identifiers_dedups() {
        assert_eq!(called_identifiers("a_b(); a_b(); a_b()"), ["a_b"]);
    }

    #[test]
    fn missing_field_with_single_unknown_key_names_expected_field() {
        let hint = missing_field_hint(
            "Invalid arguments: missing field `traceId`",
            &json!({"id": "abc"}),
            &["traceId"],
        );
        assert_eq!(hint.as_deref(), Some("did you mean traceId? (got id)"));
    }

    #[test]
    fn hint_requires_exactly_one_unknown_key_and_known_field() {
        let message = "Invalid arguments: missing field `traceId`";
        assert_eq!(
            missing_field_hint(message, &json!({"id": 1, "other": 2}), &["traceId"]),
            None
        );
        assert_eq!(missing_field_hint(message, &json!({}), &["traceId"]), None);
        assert_eq!(
            missing_field_hint(message, &json!({"id": 1}), &["other"]),
            None
        );
        assert_eq!(
            missing_field_hint("other failure", &json!({"id": 1}), &["traceId"]),
            None
        );
        assert_eq!(
            missing_field_hint(message, &json!("text"), &["traceId"]),
            None
        );
    }
}
