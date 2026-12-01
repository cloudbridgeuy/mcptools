use super::{PresentError, MAX_DIMENSION, MAX_POINTS};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub labels: Vec<String>,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AsciiChart {
    Bar {
        labels: Vec<String>,
        values: Vec<f64>,
    },
    Line {
        values: Vec<f64>,
    },
    Sparkline(Vec<f64>),
    Histogram {
        values: Vec<f64>,
        bins: usize,
    },
}

fn number(value: &Value, field: String) -> Result<f64, PresentError> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or(PresentError::NonNumeric { field })
}

pub fn series(data: &Value) -> Result<Series, PresentError> {
    let mut labels = Vec::new();
    let mut values = Vec::new();
    match data {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                match item {
                    Value::Object(map) if map.contains_key("value") => {
                        let label = match map.get("label") {
                            Some(Value::String(text)) => text.clone(),
                            Some(other) => other.to_string(),
                            None => index.to_string(),
                        };
                        labels.push(label);
                        values.push(number(&map["value"], format!("[{index}].value"))?);
                    }
                    other => {
                        labels.push(index.to_string());
                        values.push(number(other, format!("[{index}]"))?);
                    }
                }
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                labels.push(key.clone());
                values.push(number(item, key.clone())?);
            }
        }
        _ => {
            return Err(PresentError::InvalidArgument {
                message: "data must be an array or an object".into(),
            })
        }
    }
    if values.is_empty() {
        return Err(PresentError::EmptyData);
    }
    Ok(Series { labels, values })
}

pub fn ascii_chart(
    chart: &AsciiChart,
    width: usize,
    height: usize,
) -> Result<String, PresentError> {
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(PresentError::TooLarge {
            limit: MAX_DIMENSION,
        });
    }
    let values = match chart {
        AsciiChart::Bar { values, .. }
        | AsciiChart::Line { values }
        | AsciiChart::Histogram { values, .. }
        | AsciiChart::Sparkline(values) => values,
    };
    if values.is_empty() {
        return Err(PresentError::EmptyData);
    }
    if values.len() > MAX_POINTS {
        return Err(PresentError::TooLarge { limit: MAX_POINTS });
    }
    Ok(match chart {
        AsciiChart::Bar { labels, values } => bar(labels, values, width),
        AsciiChart::Line { values } => line(values, width, height),
        AsciiChart::Sparkline(values) => sparkline(values),
        AsciiChart::Histogram { values, bins } => histogram(values, *bins, width),
    })
}

fn bounds(values: &[f64]) -> (f64, f64) {
    values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        })
}

pub(super) fn fmt(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn scaled(value: f64, lo: f64, hi: f64, steps: usize) -> usize {
    if hi <= lo {
        return steps / 2;
    }
    (((value - lo) / (hi - lo)) * steps as f64).round() as usize
}

fn sparkline(values: &[f64]) -> String {
    let (lo, hi) = bounds(values);
    values
        .iter()
        .map(|v| BLOCKS[scaled(*v, lo, hi, BLOCKS.len() - 1)])
        .collect()
}

fn pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}

fn bar(labels: &[String], values: &[f64], width: usize) -> String {
    let names: Vec<String> = (0..values.len())
        .map(|i| labels.get(i).cloned().unwrap_or_else(|| i.to_string()))
        .collect();
    let label_width = names.iter().map(|n| n.width()).max().unwrap_or(0);
    let texts: Vec<String> = values.iter().map(|v| fmt(*v)).collect();
    let value_width = texts.iter().map(|t| t.width()).max().unwrap_or(0);
    let space = width.saturating_sub(label_width + 3 + value_width).max(1);
    let peak = values.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    names
        .iter()
        .zip(values)
        .zip(&texts)
        .map(|((name, value), text)| {
            let len = if peak == 0.0 {
                0
            } else {
                let scaled = (value.abs() / peak * space as f64).round() as usize;
                if *value == 0.0 {
                    0
                } else {
                    scaled.max(1)
                }
            };
            let glyph = if *value < 0.0 { "░" } else { "█" };
            format!("{} │{} {text}", pad(name, label_width), glyph.repeat(len))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn line(values: &[f64], width: usize, height: usize) -> String {
    let (lo, hi) = bounds(values);
    let columns = width.max(1);
    let rows = height.max(1);
    let last = values.len() - 1;
    let mut grid = vec![vec![' '; columns]; rows];
    let points = (0..columns).map(|column| {
        let index = if columns == 1 {
            0
        } else {
            (column as f64 * last as f64 / (columns - 1) as f64).round() as usize
        };
        (rows - 1 - scaled(values[index], lo, hi, rows - 1), column)
    });
    for (row, column) in points {
        grid[row][column] = '*';
    }
    let top = fmt(hi);
    let bottom = fmt(lo);
    let label_width = top.width().max(bottom.width());
    grid.iter()
        .enumerate()
        .map(|(row, cells)| {
            let label = match row {
                0 => top.as_str(),
                r if r == rows - 1 => bottom.as_str(),
                _ => "",
            };
            let plot: String = cells.iter().collect();
            format!("{} │{}", pad(label, label_width), plot)
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn histogram(values: &[f64], bins: usize, width: usize) -> String {
    let bins = bins.max(1);
    let (lo, hi) = bounds(values);
    let step = (hi - lo) / bins as f64;
    let mut counts = vec![0.0; bins];
    for value in values {
        let index = if step == 0.0 {
            0
        } else {
            (((value - lo) / step) as usize).min(bins - 1)
        };
        counts[index] += 1.0;
    }
    let labels: Vec<String> = (0..bins)
        .map(|i| {
            let from = fmt(lo + step * i as f64);
            let to = fmt(lo + step * (i + 1) as f64);
            let close = if i + 1 == bins { ']' } else { ')' };
            format!("[{from}, {to}{close}")
        })
        .collect();
    bar(&labels, &counts, width)
}
