#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionError {
    pub path: String,
}

pub fn project(
    value: serde_json::Value,
    paths: &[String],
    schema: Option<&serde_json::Value>,
) -> Result<serde_json::Value, ProjectionError> {
    if paths.is_empty() {
        return Ok(value);
    }
    let mut out = serde_json::Value::Null;
    for path in paths {
        let segments: Vec<&str> = path.split('.').collect();
        let mut leaves = 0usize;
        insert(&mut out, &value, &segments, &mut leaves);
        let unknown_in_schema = schema.is_some_and(|root| {
            crosses_empty_array(&value, &segments) && !schema_allows(root, root, &segments)
        });
        if leaves == 0 || unknown_in_schema {
            return Err(ProjectionError { path: path.clone() });
        }
    }
    Ok(out)
}

fn crosses_empty_array(value: &serde_json::Value, segments: &[&str]) -> bool {
    match (value, segments.split_first()) {
        (serde_json::Value::Object(map), Some((head, rest))) => map
            .get(*head)
            .is_some_and(|child| crosses_empty_array(child, rest)),
        (serde_json::Value::Array(items), Some(_)) => {
            items.is_empty() || items.iter().any(|item| crosses_empty_array(item, segments))
        }
        _ => false,
    }
}

fn schema_allows(root: &serde_json::Value, node: &serde_json::Value, segments: &[&str]) -> bool {
    let Some((head, rest)) = segments.split_first() else {
        return true;
    };
    let Some(schema) = node.as_object() else {
        return node == &serde_json::Value::Bool(true);
    };
    if let Some(reference) = schema.get("$ref").and_then(serde_json::Value::as_str) {
        return root
            .pointer(reference.trim_start_matches('#'))
            .is_some_and(|target| schema_allows(root, target, segments));
    }
    let variants = ["anyOf", "oneOf", "allOf"]
        .iter()
        .filter_map(|key| schema.get(*key).and_then(serde_json::Value::as_array))
        .flatten();
    if variants
        .into_iter()
        .any(|variant| schema_allows(root, variant, segments))
    {
        return true;
    }
    if schema
        .get("items")
        .is_some_and(|items| schema_allows(root, items, segments))
    {
        return true;
    }
    if schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
        .and_then(|properties| properties.get(*head))
        .is_some_and(|child| schema_allows(root, child, rest))
    {
        return true;
    }
    match schema.get("additionalProperties") {
        Some(serde_json::Value::Bool(open)) => *open,
        Some(extra) => schema_allows(root, extra, rest),
        None => ["properties", "items", "anyOf", "oneOf", "allOf", "type"]
            .iter()
            .all(|key| !schema.contains_key(*key)),
    }
}

fn resolves(value: &serde_json::Value, segments: &[&str]) -> bool {
    match (value, segments.split_first()) {
        (_, None) => true,
        (serde_json::Value::Object(map), Some((head, rest))) => {
            map.get(*head).is_some_and(|child| resolves(child, rest))
        }
        (serde_json::Value::Array(items), Some(_)) => {
            items.is_empty() || items.iter().any(|item| resolves(item, segments))
        }
        _ => false,
    }
}

fn insert(
    out: &mut serde_json::Value,
    value: &serde_json::Value,
    segments: &[&str],
    leaves: &mut usize,
) {
    let Some((head, rest)) = segments.split_first() else {
        *out = value.clone();
        *leaves += 1;
        return;
    };
    match value {
        serde_json::Value::Object(map) => {
            let Some(child) = map.get(*head) else {
                return;
            };
            if !resolves(child, rest) {
                return;
            }
            if !out.is_object() {
                *out = serde_json::Value::Object(serde_json::Map::new());
            }
            let Some(sinks) = out.as_object_mut() else {
                return;
            };
            let sink = sinks
                .entry((*head).to_string())
                .or_insert(serde_json::Value::Null);
            insert(sink, child, rest, leaves);
        }
        serde_json::Value::Array(items) => {
            if items.is_empty() {
                if !out.is_array() {
                    *out = serde_json::Value::Array(Vec::new());
                }
                *leaves += 1;
                return;
            }
            if !out.is_array() {
                *out = serde_json::Value::Array(Vec::new());
            }
            let Some(sinks) = out.as_array_mut() else {
                return;
            };
            sinks.resize(
                items.len(),
                serde_json::Value::Object(serde_json::Map::new()),
            );
            for (sink, item) in sinks.iter_mut().zip(items) {
                insert(sink, item, segments, leaves);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projected(
        value: serde_json::Value,
        paths: &[&str],
    ) -> Result<serde_json::Value, ProjectionError> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        project(value, &paths, None)
    }

    fn projected_with_schema(
        value: serde_json::Value,
        paths: &[&str],
        schema: &serde_json::Value,
    ) -> Result<serde_json::Value, ProjectionError> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        project(value, &paths, Some(schema))
    }

    fn list_schema() -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "nodes": {
                    "type": "array",
                    "items": {"$ref": "#/$defs/Node"}
                },
                "pageInfo": {"type": "object", "properties": {"hasNextPage": {"type": "boolean"}}}
            },
            "$defs": {
                "Node": {
                    "type": "object",
                    "properties": {
                        "identifier": {"type": "string"},
                        "assignee": {
                            "anyOf": [{"type": "null"}, {"$ref": "#/$defs/User"}]
                        }
                    }
                },
                "User": {"type": "object", "properties": {"name": {"type": "string"}}}
            }
        })
    }

    #[test]
    fn flat_select_keeps_only_named_keys() {
        assert_eq!(
            projected(json!({"a": 1, "b": 2}), &["a"]),
            Ok(json!({"a": 1}))
        );
    }

    #[test]
    fn union_keeps_every_named_key() {
        assert_eq!(
            projected(json!({"a": 1, "b": 2}), &["a", "b"]),
            Ok(json!({"a": 1, "b": 2}))
        );
    }

    #[test]
    fn ancestors_kept_and_siblings_dropped() {
        let value = json!({
            "nodes": [{"title": "t", "body": "x"}],
            "pageInfo": {"endCursor": "e", "hasNextPage": false}
        });
        assert_eq!(
            projected(value, &["nodes.title"]),
            Ok(json!({"nodes": [{"title": "t"}]}))
        );
    }

    #[test]
    fn array_element_missing_the_key_contributes_empty_object() {
        let value = json!({"nodes": [{"title": "t"}, {"body": "x"}]});
        assert_eq!(
            projected(value, &["nodes.title"]),
            Ok(json!({"nodes": [{"title": "t"}, {}]}))
        );
    }

    #[test]
    fn wider_path_wins() {
        let value = json!({"nodes": [{"title": "t", "body": "x"}]});
        assert_eq!(
            projected(value, &["nodes", "nodes.title"]),
            Ok(json!({"nodes": [{"title": "t", "body": "x"}]}))
        );
    }

    #[test]
    fn top_level_path_resolving_nowhere_errors() {
        assert_eq!(
            projected(json!({"a": 1}), &["bogus"]),
            Err(ProjectionError {
                path: "bogus".to_string()
            })
        );
    }

    #[test]
    fn path_under_array_resolving_nowhere_errors() {
        let value = json!({"nodes": [{"title": "t"}]});
        assert_eq!(
            projected(value, &["nodes.nope"]),
            Err(ProjectionError {
                path: "nodes.nope".to_string()
            })
        );
    }

    #[test]
    fn empty_segment_errors() {
        assert_eq!(
            projected(json!({"a": {"b": 1}}), &["a..b"]),
            Err(ProjectionError {
                path: "a..b".to_string()
            })
        );
    }

    #[test]
    fn empty_array_projects_to_empty_array() {
        let value = json!({
            "nodes": [],
            "pageInfo": {"endCursor": "e", "hasNextPage": false}
        });
        assert_eq!(
            projected(value, &["nodes.identifier"]),
            Ok(json!({"nodes": []}))
        );
    }

    #[test]
    fn no_paths_returns_value_unchanged() {
        let value = json!({"a": 1, "nested": {"b": [1, 2]}});
        assert_eq!(project(value.clone(), &[], None), Ok(value));
    }

    #[test]
    fn empty_array_with_unknown_path_is_reported() {
        let value = json!({"nodes": [], "pageInfo": {"hasNextPage": false}});
        assert_eq!(
            projected_with_schema(value, &["nodes.description"], &list_schema()),
            Err(ProjectionError {
                path: "nodes.description".to_string()
            })
        );
    }

    #[test]
    fn empty_array_with_known_path_stays_empty() {
        let value = json!({"nodes": [], "pageInfo": {"hasNextPage": false}});
        for path in [
            "nodes.identifier",
            "nodes.assignee.name",
            "nodes",
            "pageInfo",
        ] {
            assert!(
                projected_with_schema(value.clone(), &[path], &list_schema()).is_ok(),
                "{path}"
            );
        }
        assert_eq!(
            projected_with_schema(value, &["nodes.identifier"], &list_schema()),
            Ok(json!({"nodes": []}))
        );
    }

    #[test]
    fn empty_array_with_unknown_nested_path_is_reported() {
        let value = json!({"nodes": []});
        assert!(projected_with_schema(value, &["nodes.assignee.bogus"], &list_schema()).is_err());
    }

    #[test]
    fn empty_array_without_schema_keeps_lenient_behaviour() {
        let value = json!({"nodes": []});
        assert_eq!(
            projected(value, &["nodes.anything"]),
            Ok(json!({"nodes": []}))
        );
    }

    #[test]
    fn open_schema_accepts_any_path_under_empty_array() {
        let schema = json!({"type": "object", "additionalProperties": true});
        let value = json!({"nodes": []});
        assert!(projected_with_schema(value, &["nodes.anything"], &schema).is_ok());
    }
}
