use super::{PresentError, TableOpts, TableStyle, MAX_ROWS};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

const MARKDOWN_MIN_WIDTH: usize = 3;

pub fn table(rows: &[Value], opts: &TableOpts) -> Result<String, PresentError> {
    if rows.is_empty() {
        return Err(PresentError::EmptyData);
    }
    let limit = opts.max_rows.unwrap_or(MAX_ROWS);
    if rows.len() > limit {
        return Err(PresentError::TooLarge { limit });
    }
    let (mut header, mut body) = grid(rows, opts)?;
    if opts.style == TableStyle::Markdown {
        let escape = |text: &mut String| *text = text.replace('|', "\\|");
        header.iter_mut().for_each(escape);
        body.iter_mut().flatten().for_each(escape);
    }
    let min_width = match opts.style {
        TableStyle::Markdown => MARKDOWN_MIN_WIDTH,
        _ => 0,
    };
    let widths: Vec<usize> = (0..header.len())
        .map(|col| {
            body.iter()
                .map(|row| row[col].width())
                .chain([header[col].width(), min_width])
                .max()
                .unwrap_or(0)
        })
        .collect();
    Ok(match opts.style {
        TableStyle::Markdown => markdown(&header, &body, &widths),
        TableStyle::Box => boxed(&header, &body, &widths),
        TableStyle::Compact => compact(&header, &body, &widths),
    })
}

fn grid(rows: &[Value], opts: &TableOpts) -> Result<(Vec<String>, Vec<Vec<String>>), PresentError> {
    if rows.iter().all(Value::is_object) {
        let header = opts.columns.clone().unwrap_or_else(|| {
            let mut keys: Vec<String> = Vec::new();
            for row in rows {
                for key in row.as_object().into_iter().flat_map(|map| map.keys()) {
                    if !keys.contains(key) {
                        keys.push(key.clone());
                    }
                }
            }
            keys
        });
        let body = rows
            .iter()
            .map(|row| {
                header
                    .iter()
                    .map(|key| row.get(key).map(cell).unwrap_or_default())
                    .collect()
            })
            .collect();
        return Ok((header, body));
    }
    let mut body = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let cells: Vec<String> = match row {
            Value::Array(items) => items.iter().map(cell).collect(),
            other => vec![cell(other)],
        };
        if body
            .first()
            .is_some_and(|first: &Vec<String>| first.len() != cells.len())
        {
            return Err(PresentError::RaggedRows { row: index });
        }
        body.push(cells);
    }
    let header = opts
        .columns
        .clone()
        .unwrap_or_else(|| (1..=body[0].len()).map(|n| n.to_string()).collect());
    if header.len() != body[0].len() {
        return Err(PresentError::RaggedRows { row: 0 });
    }
    Ok((header, body))
}

fn cell(value: &Value) -> String {
    let raw = match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    raw.replace(['\r', '\n'], " ")
}

fn pad(text: &str, width: usize) -> String {
    let gap = width.saturating_sub(text.width());
    format!("{text}{}", " ".repeat(gap))
}

fn joined(cells: &[String], widths: &[usize], left: &str, sep: &str, right: &str) -> String {
    let padded: Vec<String> = cells.iter().zip(widths).map(|(c, w)| pad(c, *w)).collect();
    format!("{left}{}{right}", padded.join(sep))
}

fn markdown(header: &[String], body: &[Vec<String>], widths: &[usize]) -> String {
    let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    let mut lines = vec![
        joined(header, widths, "| ", " | ", " |"),
        joined(&rule, widths, "| ", " | ", " |"),
    ];
    lines.extend(
        body.iter()
            .map(|row| joined(row, widths, "| ", " | ", " |")),
    );
    lines.join("\n")
}

fn boxed(header: &[String], body: &[Vec<String>], widths: &[usize]) -> String {
    let rule = |left: &str, mid: &str, right: &str| {
        let segments: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        format!("{left}{}{right}", segments.join(mid))
    };
    let mut lines = vec![
        rule("┌", "┬", "┐"),
        joined(header, widths, "│ ", " │ ", " │"),
        rule("├", "┼", "┤"),
    ];
    lines.extend(
        body.iter()
            .map(|row| joined(row, widths, "│ ", " │ ", " │")),
    );
    lines.push(rule("└", "┴", "┘"));
    lines.join("\n")
}

fn compact(header: &[String], body: &[Vec<String>], widths: &[usize]) -> String {
    let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    let mut lines = vec![
        joined(header, widths, "", "  ", ""),
        joined(&rule, widths, "", "  ", ""),
    ];
    lines.extend(body.iter().map(|row| joined(row, widths, "", "  ", "")));
    lines
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}
