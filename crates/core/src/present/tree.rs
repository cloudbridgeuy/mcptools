use super::TreeOpts;
use serde_json::Value;

pub fn tree(value: &Value, opts: &TreeOpts) -> String {
    match children(value) {
        Some(entries) if !entries.is_empty() => {
            let mut lines = Vec::new();
            walk(&entries, "", 0, opts.max_depth, &mut lines);
            lines.join("\n")
        }
        _ => scalar(value),
    }
}

fn children(value: &Value) -> Option<Vec<(String, &Value)>> {
    match value {
        Value::Object(map) => Some(map.iter().map(|(k, v)| (k.clone(), v)).collect()),
        Value::Array(items) => Some(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (format!("[{i}]"), v))
                .collect(),
        ),
        _ => None,
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::Object(_) => "{}".into(),
        Value::Array(_) => "[]".into(),
        other => other.to_string(),
    }
}

fn walk(
    entries: &[(String, &Value)],
    prefix: &str,
    depth: usize,
    max_depth: Option<usize>,
    lines: &mut Vec<String>,
) {
    for (index, (key, value)) in entries.iter().enumerate() {
        let last = index + 1 == entries.len();
        let connector = if last { "└── " } else { "├── " };
        let nested = children(value).filter(|c| !c.is_empty());
        match nested {
            None => lines.push(format!("{prefix}{connector}{key}: {}", scalar(value))),
            Some(inner) => {
                lines.push(format!("{prefix}{connector}{key}"));
                let next = format!("{prefix}{}", if last { "    " } else { "│   " });
                if max_depth.is_some_and(|max| depth + 1 >= max) {
                    lines.push(format!("{next}└── …"));
                } else {
                    walk(&inner, &next, depth + 1, max_depth, lines);
                }
            }
        }
    }
}
