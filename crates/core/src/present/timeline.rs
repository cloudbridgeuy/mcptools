use super::MAX_DIMENSION;
use serde::Deserialize;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TimelineItem {
    pub label: String,
    pub start: f64,
    #[serde(default)]
    pub end: Option<f64>,
}

pub fn timeline(items: &[TimelineItem], width: usize) -> String {
    let items: Vec<&TimelineItem> = items
        .iter()
        .filter(|i| i.start.is_finite() && i.end.is_none_or(f64::is_finite))
        .collect();
    if items.is_empty() {
        return String::new();
    }
    let track = width.clamp(1, MAX_DIMENSION);
    let ends = |item: &TimelineItem| item.end.unwrap_or(item.start).max(item.start);
    let lo = items.iter().map(|i| i.start).fold(f64::INFINITY, f64::min);
    let hi = items
        .iter()
        .map(|i| ends(i))
        .fold(f64::NEG_INFINITY, f64::max);
    let column = |value: f64| {
        if hi <= lo {
            0
        } else {
            ((value - lo) / (hi - lo) * (track - 1) as f64).round() as usize
        }
    };
    let label_width = items.iter().map(|i| i.label.width()).max().unwrap_or(0);
    items
        .iter()
        .map(|item| {
            let from = column(item.start);
            let to = column(ends(item));
            let bar = if item.end.is_some() {
                "█".repeat(to - from + 1)
            } else {
                "●".to_string()
            };
            let gap = label_width - item.label.width();
            format!(
                "{}{} │{}{bar}",
                item.label,
                " ".repeat(gap),
                " ".repeat(from)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
