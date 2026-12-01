use super::chart::{fmt, series};
use super::{invalid, PresentError, MAX_DIMENSION, MAX_POINTS};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

const DEFAULT_WIDTH: u32 = 640;
const DEFAULT_HEIGHT: u32 = 400;
const MIN_SIZE: u32 = 100;
const MAX_SIZE: u32 = MAX_DIMENSION as u32 * 4;
const MARGIN_LEFT: f64 = 64.0;
const MARGIN_RIGHT: f64 = 24.0;
const MARGIN_BOTTOM: f64 = 40.0;
const MAX_INTERVALS: i64 = 5;
const MIN_BAR_HEIGHT: f64 = 3.0;
const LABEL_SIZE: f64 = 11.0;
const LABEL_GAP: f64 = 4.0;
const TITLE_BOTTOM: f64 = 34.0;
const FILE_PREFIX: &str = "present-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    #[default]
    Png,
    Svg,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub title: Option<String>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChartSpec {
    Bar {
        frame: Frame,
        labels: Vec<String>,
        values: Vec<f64>,
    },
    Line {
        frame: Frame,
        labels: Vec<String>,
        values: Vec<f64>,
    },
    Pie {
        frame: Frame,
        labels: Vec<String>,
        values: Vec<f64>,
    },
    Scatter {
        frame: Frame,
        points: Vec<(f64, f64)>,
    },
}

impl ChartSpec {
    pub fn title(&self) -> Option<&str> {
        match self {
            Self::Bar { frame, .. }
            | Self::Line { frame, .. }
            | Self::Pie { frame, .. }
            | Self::Scatter { frame, .. } => frame.title.as_deref(),
        }
    }
}

struct Palette {
    background: &'static str,
    text: &'static str,
    grid: &'static str,
    series: [&'static str; 6],
}

impl Theme {
    fn palette(self) -> Palette {
        match self {
            Self::Light => Palette {
                background: "#ffffff",
                text: "#1f2933",
                grid: "#d9dee3",
                series: [
                    "#2f6fdb", "#e8743b", "#19a974", "#9b5de5", "#d6336c", "#868e96",
                ],
            },
            Self::Dark => Palette {
                background: "#1b1f24",
                text: "#e6edf3",
                grid: "#3a424b",
                series: [
                    "#58a6ff", "#ff9a5c", "#3fcf8e", "#c297ff", "#ff6fa5", "#a0a8b0",
                ],
            },
        }
    }
}

fn dimension(spec: &Value, key: &str, default: u32) -> Result<u32, PresentError> {
    let Some(value) = spec.get(key).filter(|v| !v.is_null()) else {
        return Ok(default);
    };
    let size = value
        .as_u64()
        .ok_or_else(|| invalid(format!("{key} must be a positive integer")))?;
    if size > u64::from(MAX_SIZE) {
        return Err(PresentError::TooLarge {
            limit: MAX_SIZE as usize,
        });
    }
    if size < u64::from(MIN_SIZE) {
        return Err(invalid(format!("{key} must be at least {MIN_SIZE}")));
    }
    Ok(size as u32)
}

fn point(value: &Value, index: usize) -> Result<(f64, f64), PresentError> {
    let pair = match value {
        Value::Array(items) if items.len() == 2 => (items[0].as_f64(), items[1].as_f64()),
        Value::Object(map) => (
            map.get("x").and_then(Value::as_f64),
            map.get("y").and_then(Value::as_f64),
        ),
        _ => (None, None),
    };
    match pair {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
        _ => Err(PresentError::NonNumeric {
            field: format!("[{index}]"),
        }),
    }
}

pub fn parse_chart(spec: &Value) -> Result<(ChartSpec, Theme), PresentError> {
    let kind = spec
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("chart spec needs a type: bar, line, pie, or scatter"))?;
    let data = spec
        .get("data")
        .ok_or_else(|| invalid("chart spec needs data"))?;
    let theme = match spec.get("theme").filter(|v| !v.is_null()) {
        None => Theme::default(),
        Some(value) => serde_json::from_value(value.clone()).map_err(invalid)?,
    };
    let frame = Frame {
        title: spec.get("title").and_then(Value::as_str).map(String::from),
        width: dimension(spec, "width", DEFAULT_WIDTH)?,
        height: dimension(spec, "height", DEFAULT_HEIGHT)?,
    };
    let chart = if kind == "scatter" {
        let items = data
            .as_array()
            .ok_or_else(|| invalid("scatter data must be an array of [x, y] or {x, y}"))?;
        if items.is_empty() {
            return Err(PresentError::EmptyData);
        }
        if items.len() > MAX_POINTS {
            return Err(PresentError::TooLarge { limit: MAX_POINTS });
        }
        let points = items
            .iter()
            .enumerate()
            .map(|(index, item)| point(item, index))
            .collect::<Result<_, _>>()?;
        ChartSpec::Scatter { frame, points }
    } else {
        let parsed = series(data)?;
        if parsed.values.len() > MAX_POINTS {
            return Err(PresentError::TooLarge { limit: MAX_POINTS });
        }
        let (labels, values) = (parsed.labels, parsed.values);
        match kind {
            "bar" => ChartSpec::Bar {
                frame,
                labels,
                values,
            },
            "line" => ChartSpec::Line {
                frame,
                labels,
                values,
            },
            "pie" => ChartSpec::Pie {
                frame,
                labels,
                values,
            },
            other => return Err(invalid(format!("unknown chart type: {other}"))),
        }
    };
    Ok((chart, theme))
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn n(value: f64) -> String {
    let text = fmt(value);
    if text == "-0" {
        "0".into()
    } else {
        text
    }
}

fn text_el(x: f64, y: f64, anchor: &str, size: u32, fill: &str, content: &str) -> String {
    format!(
        r#"<text x="{}" y="{}" text-anchor="{anchor}" font-family="sans-serif" font-size="{size}" fill="{fill}">{}</text>"#,
        n(x),
        n(y),
        esc(content)
    )
}

struct Plot {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Plot {
    fn new(frame: &Frame) -> Self {
        Self {
            left: MARGIN_LEFT,
            right: f64::from(frame.width) - MARGIN_RIGHT,
            top: if frame.title.is_some() { 44.0 } else { 20.0 },
            bottom: f64::from(frame.height) - MARGIN_BOTTOM,
        }
    }

    fn x(&self, v: f64, lo: f64, hi: f64) -> f64 {
        self.left + (v - lo) / (hi - lo) * (self.right - self.left)
    }

    fn y(&self, v: f64, lo: f64, hi: f64) -> f64 {
        self.bottom - (v - lo) / (hi - lo) * (self.bottom - self.top)
    }

    fn band(&self, count: usize) -> f64 {
        (self.right - self.left) / count as f64
    }
}

fn span(lo: f64, hi: f64) -> (f64, f64) {
    if hi > lo {
        (lo, hi)
    } else {
        (lo - 1.0, hi + 1.0)
    }
}

struct Axis {
    lo: f64,
    hi: f64,
    ticks: Vec<(f64, String)>,
}

fn nice_axis(lo: f64, hi: f64) -> Axis {
    let (lo, hi) = span(lo, hi);
    let base = ((hi - lo).log10().floor() as i32) - 2;
    let (step, first, last, decimals) = (base..=base + 4)
        .flat_map(|e| [1.0, 2.0, 5.0].map(|m| (m, e)))
        .map(|(m, e)| (m * 10f64.powi(e), e))
        .map(|(step, e)| {
            let first = (lo / step + 1e-9).floor() as i64;
            let last = (hi / step - 1e-9).ceil() as i64;
            (step, first, last, (-e).max(0) as usize)
        })
        .find(|(_, first, last, _)| last - first <= MAX_INTERVALS)
        .unwrap_or((hi - lo, 0, 1, 0));
    let scale = 10f64.powi(decimals as i32);
    let ticks: Vec<(f64, String)> = (first..=last)
        .map(|k| {
            let rounded = (k as f64 * step * scale).round() / scale;
            let value = if rounded == 0.0 { 0.0 } else { rounded };
            (value, format!("{value:.decimals$}"))
        })
        .collect();
    Axis {
        lo: ticks[0].0,
        hi: ticks[ticks.len() - 1].0,
        ticks,
    }
}

fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

fn open(frame: &Frame, palette: &Palette) -> Vec<String> {
    let mut out = vec![
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
            w = frame.width,
            h = frame.height
        ),
        format!(
            r#"<rect width="{}" height="{}" fill="{}"/>"#,
            frame.width, frame.height, palette.background
        ),
    ];
    if let Some(title) = &frame.title {
        out.push(text_el(
            f64::from(frame.width) / 2.0,
            28.0,
            "middle",
            18,
            palette.text,
            title,
        ));
    }
    out
}

fn y_axis(out: &mut Vec<String>, plot: &Plot, axis: &Axis, palette: &Palette) {
    for (value, text) in &axis.ticks {
        let y = plot.y(*value, axis.lo, axis.hi);
        out.push(format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}"/>"#,
            n(plot.left),
            n(y),
            n(plot.right),
            n(y),
            palette.grid
        ));
        out.push(text_el(
            plot.left - 8.0,
            y + 4.0,
            "end",
            11,
            palette.text,
            text,
        ));
    }
}

fn x_axis(out: &mut Vec<String>, plot: &Plot, axis: &Axis, palette: &Palette) {
    for (value, text) in &axis.ticks {
        out.push(text_el(
            plot.x(*value, axis.lo, axis.hi),
            plot.bottom + 18.0,
            "middle",
            11,
            palette.text,
            text,
        ));
    }
}

fn category_labels(
    out: &mut Vec<String>,
    plot: &Plot,
    labels: &[String],
    count: usize,
    palette: &Palette,
) {
    let band = plot.band(count);
    for i in 0..count {
        let name = labels.get(i).cloned().unwrap_or_else(|| i.to_string());
        out.push(text_el(
            plot.left + band * (i as f64 + 0.5),
            plot.bottom + 18.0,
            "middle",
            11,
            palette.text,
            &name,
        ));
    }
}

fn bar_label(
    out: &mut Vec<String>,
    plot: &Plot,
    frame: &Frame,
    (x, top, bottom): (f64, f64, f64),
    value: f64,
    palette: &Palette,
) {
    let floor = if frame.title.is_some() {
        TITLE_BOTTOM
    } else {
        0.0
    };
    let (y, fill) = if value >= 0.0 {
        if top - LABEL_GAP - LABEL_SIZE >= floor {
            (top - LABEL_GAP, palette.text)
        } else {
            (top + LABEL_GAP + LABEL_SIZE, palette.background)
        }
    } else if bottom + LABEL_GAP + LABEL_SIZE <= plot.bottom {
        (bottom + LABEL_GAP + LABEL_SIZE, palette.text)
    } else {
        (bottom - LABEL_GAP, palette.background)
    };
    out.push(text_el(x, y, "middle", LABEL_SIZE as u32, fill, &n(value)));
}

fn bar_svg(frame: &Frame, labels: &[String], values: &[f64], palette: &Palette) -> Vec<String> {
    let plot = Plot::new(frame);
    let (min, max) = range(values.iter().copied());
    let (min, max) = (min.min(0.0), max.max(0.0));
    let axis = if max > min {
        nice_axis(min, max)
    } else {
        nice_axis(0.0, 1.0)
    };
    let mut out = open(frame, palette);
    y_axis(&mut out, &plot, &axis, palette);
    let band = plot.band(values.len());
    let width = band * 0.6;
    let base = plot.y(0.0, axis.lo, axis.hi);
    for (i, value) in values.iter().enumerate() {
        let x = plot.left + band * i as f64 + (band - width) / 2.0;
        let height = if *value == 0.0 {
            0.0
        } else {
            (plot.y(*value, axis.lo, axis.hi) - base)
                .abs()
                .max(MIN_BAR_HEIGHT)
        };
        let (top, bottom) = if *value >= 0.0 {
            (base - height, base)
        } else {
            (base, base + height)
        };
        out.push(format!(
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
            n(x),
            n(top),
            n(width),
            n(height),
            palette.series[0]
        ));
        bar_label(
            &mut out,
            &plot,
            frame,
            (x + width / 2.0, top, bottom),
            *value,
            palette,
        );
    }
    category_labels(&mut out, &plot, labels, values.len(), palette);
    out
}

fn line_svg(frame: &Frame, labels: &[String], values: &[f64], palette: &Palette) -> Vec<String> {
    let plot = Plot::new(frame);
    let (min, max) = range(values.iter().copied());
    let axis = nice_axis(min, max);
    let (lo, hi) = (axis.lo, axis.hi);
    let mut out = open(frame, palette);
    y_axis(&mut out, &plot, &axis, palette);
    let band = plot.band(values.len());
    let points: Vec<(f64, f64)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| (plot.left + band * (i as f64 + 0.5), plot.y(*v, lo, hi)))
        .collect();
    let path: Vec<String> = points
        .iter()
        .map(|(x, y)| format!("{},{}", n(*x), n(*y)))
        .collect();
    out.push(format!(
        r#"<polyline points="{}" fill="none" stroke="{}" stroke-width="2"/>"#,
        path.join(" "),
        palette.series[0]
    ));
    for (x, y) in &points {
        out.push(format!(
            r#"<circle cx="{}" cy="{}" r="3" fill="{}"/>"#,
            n(*x),
            n(*y),
            palette.series[0]
        ));
    }
    category_labels(&mut out, &plot, labels, values.len(), palette);
    out
}

fn scatter_svg(frame: &Frame, points: &[(f64, f64)], palette: &Palette) -> Vec<String> {
    let plot = Plot::new(frame);
    let x_axis_spec = axis_of(points.iter().map(|p| p.0));
    let y_axis_spec = axis_of(points.iter().map(|p| p.1));
    let (x_lo, x_hi) = (x_axis_spec.lo, x_axis_spec.hi);
    let (y_lo, y_hi) = (y_axis_spec.lo, y_axis_spec.hi);
    let mut out = open(frame, palette);
    y_axis(&mut out, &plot, &y_axis_spec, palette);
    x_axis(&mut out, &plot, &x_axis_spec, palette);
    for (x, y) in points {
        out.push(format!(
            r#"<circle cx="{}" cy="{}" r="4" fill="{}"/>"#,
            n(plot.x(*x, x_lo, x_hi)),
            n(plot.y(*y, y_lo, y_hi)),
            palette.series[0]
        ));
    }
    out
}

fn axis_of(values: impl Iterator<Item = f64>) -> Axis {
    let (lo, hi) = range(values);
    nice_axis(lo, hi)
}

fn pie_svg(
    frame: &Frame,
    labels: &[String],
    values: &[f64],
    palette: &Palette,
) -> Result<Vec<String>, PresentError> {
    if values.iter().any(|v| *v < 0.0) {
        return Err(invalid("pie values must not be negative"));
    }
    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        return Err(invalid("pie values must have a positive total"));
    }
    let plot = Plot::new(frame);
    let (width, height) = (f64::from(frame.width), f64::from(frame.height));
    let radius = (width * 0.3).min((plot.bottom - plot.top) / 2.0);
    let (cx, cy) = (width * 0.32, (plot.top + plot.bottom) / 2.0);
    let mut out = open(frame, palette);
    let mut angle = -std::f64::consts::FRAC_PI_2;
    for (i, value) in values.iter().enumerate().filter(|(_, v)| **v > 0.0) {
        let fill = palette.series[i % palette.series.len()];
        let sweep = value / total * std::f64::consts::TAU;
        if value / total >= 1.0 {
            out.push(format!(
                r#"<circle cx="{}" cy="{}" r="{}" fill="{fill}"/>"#,
                n(cx),
                n(cy),
                n(radius)
            ));
        } else {
            let end = angle + sweep;
            out.push(format!(
                r#"<path d="M{} {} L{} {} A{r} {r} 0 {} 1 {} {} Z" fill="{fill}"/>"#,
                n(cx),
                n(cy),
                n(cx + radius * angle.cos()),
                n(cy + radius * angle.sin()),
                u8::from(sweep > std::f64::consts::PI),
                n(cx + radius * end.cos()),
                n(cy + radius * end.sin()),
                r = n(radius)
            ));
        }
        angle += sweep;
    }
    let legend_x = width * 0.64;
    for (i, value) in values.iter().enumerate() {
        let name = labels.get(i).cloned().unwrap_or_else(|| i.to_string());
        let y = (plot.top + 8.0 + 22.0 * i as f64).min(height - 12.0);
        out.push(format!(
            r#"<rect x="{}" y="{}" width="12" height="12" fill="{}"/>"#,
            n(legend_x),
            n(y - 10.0),
            palette.series[i % palette.series.len()]
        ));
        out.push(text_el(
            legend_x + 18.0,
            y,
            "start",
            12,
            palette.text,
            &format!("{name} ({}%)", fmt((value / total * 1000.0).round() / 10.0)),
        ));
    }
    Ok(out)
}

pub fn chart_svg(spec: &ChartSpec, theme: Theme) -> Result<String, PresentError> {
    let palette = theme.palette();
    let mut lines = match spec {
        ChartSpec::Bar {
            frame,
            labels,
            values,
        } => bar_svg(frame, labels, values, &palette),
        ChartSpec::Line {
            frame,
            labels,
            values,
        } => line_svg(frame, labels, values, &palette),
        ChartSpec::Pie {
            frame,
            labels,
            values,
        } => pie_svg(frame, labels, values, &palette)?,
        ChartSpec::Scatter { frame, points } => scatter_svg(frame, points, &palette),
    };
    lines.push("</svg>".into());
    Ok(lines.join("\n"))
}

pub fn image_file_name(content: &[u8], format: ImageFormat) -> String {
    let digest = Sha256::digest(content);
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{FILE_PREFIX}{hex}.{}", format.extension())
}

pub fn image_markdown(alt: &str, path: &str) -> String {
    let alt = alt
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    let target = if path.contains([' ', '(', ')']) {
        format!("<{path}>")
    } else {
        path.to_string()
    };
    format!("![{alt}]({target})")
}

pub fn expired_images(
    files: &[(String, u64)],
    now_ms: u64,
    max_age_ms: u64,
    max_files: usize,
) -> Vec<String> {
    let ours: Vec<(String, u64)> = files
        .iter()
        .filter(|(name, _)| name.starts_with(FILE_PREFIX))
        .cloned()
        .collect();
    crate::trace::files_to_prune(&ours, now_ms, max_age_ms, max_files)
}

pub fn mermaid_page(script: &str, source: &str) -> String {
    let source = serde_json::to_string(source)
        .unwrap_or_default()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    format!(
        "<!doctype html><html><body><div id=\"out\"></div><script>{script}</script><script>\
mermaid.initialize({{startOnLoad:false,securityLevel:'strict'}});\
mermaid.render('present',{source}).then(function(r){{\
document.getElementById('out').innerHTML=r.svg;document.body.dataset.done='1';}})\
.catch(function(e){{document.body.dataset.error=String(e&&e.message||e);}});</script></body></html>"
    )
}
