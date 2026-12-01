mod chart;
mod diff;
mod image;
mod table;
mod timeline;
mod tree;

#[cfg(test)]
mod image_tests;
#[cfg(test)]
mod tests;

use serde::Deserialize;
use serde_json::Value;

pub use chart::{ascii_chart, series, AsciiChart, Series};
pub use diff::diff;
pub use image::{
    chart_svg, expired_images, image_file_name, image_markdown, mermaid_page, parse_chart,
    ChartSpec, Frame, ImageFormat, Theme,
};
pub use table::table;
pub use timeline::{timeline, TimelineItem};
pub use tree::tree;

pub const MAX_ROWS: usize = 10_000;
pub const MAX_POINTS: usize = 10_000;
pub const MAX_DIMENSION: usize = 500;
const DEFAULT_WIDTH: usize = 40;
const DEFAULT_HEIGHT: usize = 10;
const DEFAULT_BINS: usize = 10;
const DEFAULT_CONTEXT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresentError {
    #[error("no data to present")]
    EmptyData,
    #[error("row {row} has a different number of cells than row 0")]
    RaggedRows { row: usize },
    #[error("value at {field} is not a finite number")]
    NonNumeric { field: String },
    #[error("input exceeds the limit of {limit}")]
    TooLarge { limit: usize },
    #[error("{message}")]
    InvalidArgument { message: String },
    #[error("{message}")]
    Render { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TableStyle {
    #[default]
    Markdown,
    Box,
    Compact,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TableOpts {
    pub style: TableStyle,
    pub columns: Option<Vec<String>>,
    pub max_rows: Option<usize>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TreeOpts {
    pub max_depth: Option<usize>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ChartOpts {
    width: Option<usize>,
    height: Option<usize>,
    bins: Option<usize>,
}

fn invalid(message: impl std::fmt::Display) -> PresentError {
    PresentError::InvalidArgument {
        message: message.to_string(),
    }
}

fn arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a Value, PresentError> {
    args.get(index)
        .ok_or_else(|| invalid(format!("missing argument: {name}")))
}

fn options<T: serde::de::DeserializeOwned + Default>(
    args: &[Value],
    index: usize,
) -> Result<T, PresentError> {
    match args.get(index) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(value) => serde_json::from_value(value.clone()).map_err(invalid),
    }
}

fn text<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a str, PresentError> {
    arg(args, index, name)?
        .as_str()
        .ok_or_else(|| invalid(format!("{name} must be a string")))
}

fn rows(value: &Value) -> Result<&[Value], PresentError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("rows must be an array"))
}

pub fn call(op: &str, args: &[Value]) -> Result<String, PresentError> {
    match op {
        "table" => table(rows(arg(args, 0, "rows")?)?, &options(args, 1)?),
        "bar" | "line" | "sparkline" | "histogram" => {
            let data = series(arg(args, 0, "data")?)?;
            let opts: ChartOpts = options(args, 1)?;
            let chart = match op {
                "bar" => AsciiChart::Bar {
                    labels: data.labels,
                    values: data.values,
                },
                "line" => AsciiChart::Line {
                    values: data.values,
                },
                "sparkline" => AsciiChart::Sparkline(data.values),
                _ => AsciiChart::Histogram {
                    values: data.values,
                    bins: opts.bins.unwrap_or(DEFAULT_BINS),
                },
            };
            ascii_chart(
                &chart,
                opts.width.unwrap_or(DEFAULT_WIDTH),
                opts.height.unwrap_or(DEFAULT_HEIGHT),
            )
        }
        "tree" => Ok(tree(arg(args, 0, "value")?, &options(args, 1)?)),
        "diff" => {
            let context = match args.get(2) {
                None | Some(Value::Null) => DEFAULT_CONTEXT,
                Some(value) => serde_json::from_value(value.clone()).map_err(invalid)?,
            };
            Ok(diff(
                text(args, 0, "before")?,
                text(args, 1, "after")?,
                context,
            ))
        }
        "timeline" => {
            let items: Vec<TimelineItem> =
                serde_json::from_value(arg(args, 0, "items")?.clone()).map_err(invalid)?;
            let width = match args.get(1) {
                None | Some(Value::Null) => DEFAULT_WIDTH,
                Some(value) => serde_json::from_value(value.clone()).map_err(invalid)?,
            };
            Ok(timeline(&items, width))
        }
        other => Err(invalid(format!("unknown present operation: {other}"))),
    }
}
