mod class;
mod er;
mod flow;
mod geometry;
mod ops;
mod sequence;
mod shaping;
mod state;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_labels;

pub use geometry::*;
pub use ops::*;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const DEFAULT_OP_LIMIT: usize = 200;
pub const SCREENSHOT_SHAPE_LIMIT: usize = 200;
pub const MAX_SOURCE_BYTES: usize = 100_000;
pub const MAX_SCALE: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Routes {
    #[default]
    Bound,
    Path,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub prefix: String,
    pub scale: f64,
    pub origin: Point,
    pub routes: Routes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Extent {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub attach_ops: Vec<ArrowLabel>,
    pub shape_ids: Vec<String>,
    pub bounds: Extent,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
pub struct Origin {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MermaidToTldrawArgs {
    pub board_id: String,
    pub source: String,
    pub origin: Option<Origin>,
    pub scale: Option<f64>,
    pub routes: Option<Routes>,
    pub prefix: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MermaidToTldrawOutput {
    pub batch_ids: Vec<String>,
    pub ops: usize,
    pub shape_ids: Vec<String>,
    pub bounds: Extent,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub board_id: String,
    pub source: String,
    pub options: Options,
}

const CHAR_WIDTH: f64 = 10.5;
const WORD_CHAR_WIDTH: f64 = 11.0;
const LINE_HEIGHT: i64 = 24;
const BOX_PADDING_X: f64 = 40.0;
const BOX_PADDING_Y: i64 = 32;
const MAX_ORIGIN: f64 = 10_000_000.0;
const MAX_PREFIX_CHARS: usize = 32;

pub(crate) fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some((decoded, next_i)) = decode_entity_at(input, i) {
                out.push(decoded);
                i = next_i;
                continue;
            }
        }
        let ch = input[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_entity_at(input: &str, start: usize) -> Option<(char, usize)> {
    let rest = &input[start + 1..];
    let end = rest.as_bytes().iter().take(16).position(|&b| b == b';')?;
    let entity = &rest[..end];
    if entity.is_empty() || entity.contains('&') {
        return None;
    }
    let ch = match entity {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "laquo" => '«',
        "raquo" => '»',
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            let hex = &entity[2..];
            if hex.is_empty() {
                return None;
            }
            let code = u32::from_str_radix(hex, 16).ok()?;
            if code == 0 {
                return None;
            }
            char::from_u32(code)?
        }
        _ if entity.starts_with('#') => {
            let dec = &entity[1..];
            if dec.is_empty() {
                return None;
            }
            let code = dec.parse::<u32>().ok()?;
            if code == 0 {
                return None;
            }
            char::from_u32(code)?
        }
        _ => return None,
    };
    Some((ch, start + 1 + end + 1))
}

pub(crate) fn min_box_width(text: &str) -> i64 {
    let longest_word = text
        .split_whitespace()
        .map(|word| word.chars().count())
        .max()
        .unwrap_or(0);
    if longest_word == 0 {
        return 0;
    }
    (longest_word as f64 * WORD_CHAR_WIDTH + BOX_PADDING_X).ceil() as i64
}

#[derive(Clone, Copy)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn widen_narrow_boxes(ops: &mut [Op], warnings: &mut Vec<String>) {
    let mut tracked: Vec<(usize, Rect, bool)> = Vec::new();
    for (idx, op) in ops.iter_mut().enumerate() {
        let Op::Shape(shape) = op else {
            continue;
        };
        let orig = Rect {
            x: shape.at.x,
            y: shape.at.y,
            w: shape.w,
            h: shape.h,
        };
        let mut widened = false;
        if let Some(ref text) = shape.text {
            let min_w = min_box_width(text);
            if min_w > shape.w {
                let delta = min_w - shape.w;
                shape.at.x -= delta / 2;
                shape.w = min_w;
                widened = true;
            }
        }
        tracked.push((idx, orig, widened));
    }

    for i in 0..tracked.len() {
        let (idx_a, orig_a, widened_a) = tracked[i];
        let Op::Shape(ref shape_a) = ops[idx_a] else {
            continue;
        };
        let curr_a = Rect {
            x: shape_a.at.x,
            y: shape_a.at.y,
            w: shape_a.w,
            h: shape_a.h,
        };
        for &(idx_b, orig_b, widened_b) in tracked.iter().skip(i + 1) {
            if !widened_a && !widened_b {
                continue;
            }
            let Op::Shape(ref shape_b) = ops[idx_b] else {
                continue;
            };
            let curr_b = Rect {
                x: shape_b.at.x,
                y: shape_b.at.y,
                w: shape_b.w,
                h: shape_b.h,
            };
            if !rects_overlap(orig_a, orig_b) && rects_overlap(curr_a, curr_b) {
                let (widened_id, other_id) = if widened_a {
                    (&shape_a.id, &shape_b.id)
                } else {
                    (&shape_b.id, &shape_a.id)
                };
                warnings.push(format!(
                    "widening shape '{widened_id}' overlaps '{other_id}'"
                ));
            }
        }
    }
}

fn check_multiline_growth_ops(ops: &[Op], warnings: &mut Vec<String>) {
    for op in ops {
        if let Op::Shape(shape) = op {
            if let Some(ref text) = shape.text {
                check_multiline_growth(&shape.id, text, shape.w, shape.h, warnings);
            }
        }
    }
}

pub(crate) fn round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

pub(crate) fn text_width(text: &str) -> f64 {
    CHAR_WIDTH
        * text
            .split('\n')
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0) as f64
}

pub(crate) fn text_height(text: &str) -> i64 {
    LINE_HEIGHT * (text.matches('\n').count() as i64 + 1)
}

pub(crate) fn estimated_box_height(text: &str, box_w: i64) -> i64 {
    let inner_w = (box_w as f64 - BOX_PADDING_X).max(CHAR_WIDTH);
    let chars_per_line = (inner_w / CHAR_WIDTH).floor().max(1.0) as usize;
    let lines: usize = text
        .split('\n')
        .map(|line| line.chars().count().max(1).div_ceil(chars_per_line))
        .sum();
    lines as i64 * LINE_HEIGHT + BOX_PADDING_Y
}

pub(crate) fn check_multiline_growth(
    shape_id: &str,
    text: &str,
    w: i64,
    h: i64,
    warnings: &mut Vec<String>,
) {
    if !text.contains('\n') {
        return;
    }
    let needed = estimated_box_height(text, w);
    if needed > h {
        warnings.push(format!(
            "shape '{shape_id}' multi-line text (~{needed}px) exceeds box height ({h}px); tldraw may grow it"
        ));
    }
}

fn fit_multiline_shapes(ops: &mut [Op]) {
    for op in ops {
        let Op::Shape(shape) = op else { continue };
        let Some(text) = &shape.text else { continue };
        if !text.contains('\n') {
            continue;
        }
        let capacity = ((shape.w as f64 - BOX_PADDING_X) / WORD_CHAR_WIDTH)
            .floor()
            .max(1.0) as usize;
        let lines: usize = text
            .split('\n')
            .map(|line| {
                let mut lines = 1;
                let mut used = 0;
                for word in line.split_whitespace() {
                    let len = word.chars().count();
                    if used > 0 && used + 1 + len > capacity {
                        lines += 1;
                        used = 0;
                    }
                    used += usize::from(used > 0) + len;
                }
                lines.max(line.chars().count().max(1).div_ceil(capacity))
            })
            .sum();
        shape.h = shape.h.max(lines as i64 * LINE_HEIGHT + BOX_PADDING_Y);
    }
}

fn shape_bounds(ops: &[Op], id: &str) -> Option<Rect> {
    ops.iter().find_map(|op| match op {
        Op::Shape(s) if s.id == id => Some(Rect {
            x: s.at.x,
            y: s.at.y,
            w: s.w,
            h: s.h,
        }),
        _ => None,
    })
}

fn bound_route(a: Rect, b: Rect) -> Vec<Point> {
    let center = |r: Rect| Point {
        x: r.x as f64 + r.w as f64 / 2.0,
        y: r.y as f64 + r.h as f64 / 2.0,
    };
    let (a_center, b_center) = (center(a), center(b));
    let clip = |r: Rect, from: Point, to: Point| {
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let t = (r.w as f64 / 2.0 / dx.abs())
            .min(r.h as f64 / 2.0 / dy.abs())
            .min(1.0);
        Point {
            x: from.x + dx * t,
            y: from.y + dy * t,
        }
    };
    if a_center == b_center {
        return vec![a_center, b_center];
    }
    vec![clip(a, a_center, b_center), clip(b, b_center, a_center)]
}

fn route_label(
    id: String,
    text: &str,
    route: &[Point],
    preferred: Option<Point>,
    endpoint: Option<bool>,
    obstacles: &[Op],
    endpoint_bounds: &[Rect],
) -> Op {
    route_label_in_frame(
        id,
        text,
        route,
        preferred,
        endpoint,
        LabelPlacement {
            obstacles,
            endpoint_bounds,
            frame: None,
            flow: false,
            sibling_routes: &[],
            routed_parallel: false,
        },
    )
}

struct LabelPlacement<'a> {
    obstacles: &'a [Op],
    endpoint_bounds: &'a [Rect],
    frame: Option<Rect>,
    flow: bool,
    sibling_routes: &'a [Vec<Point>],
    routed_parallel: bool,
}

fn route_label_in_frame(
    id: String,
    text: &str,
    route: &[Point],
    preferred: Option<Point>,
    endpoint: Option<bool>,
    placement: LabelPlacement<'_>,
) -> Op {
    let segments: Vec<_> = route
        .windows(2)
        .filter_map(|pair| {
            let dx = pair[1].x - pair[0].x;
            let dy = pair[1].y - pair[0].y;
            let length = dx.hypot(dy);
            (length > 0.0).then_some((pair[0], dx, dy, length))
        })
        .collect();
    if segments.is_empty() {
        return label(
            id,
            text,
            Board {
                x: round(route[0].x),
                y: round(route[0].y),
            },
        );
    }
    let selected = if let Some(start) = endpoint {
        if start {
            segments[0]
        } else {
            segments[segments.len() - 1]
        }
    } else if let Some(p) = preferred {
        *segments
            .iter()
            .min_by(|a, b| {
                let distance = |(origin, dx, dy, len): &(Point, f64, f64, f64)| {
                    let t = (((p.x - origin.x) * dx + (p.y - origin.y) * dy) / (len * len))
                        .clamp(0.0, 1.0);
                    (p.x - origin.x - dx * t).hypot(p.y - origin.y - dy * t)
                };
                distance(a).total_cmp(&distance(b))
            })
            .expect("nonempty segments")
    } else {
        *segments
            .iter()
            .max_by(|a, b| a.3.total_cmp(&b.3))
            .expect("nonempty segments")
    };
    let (origin, dx, dy, length) = selected;
    let t = match endpoint {
        Some(true) => (32.0 / length).min(0.5),
        Some(false) => 1.0 - (32.0 / length).min(0.5),
        None => preferred
            .map(|p| {
                (((p.x - origin.x) * dx + (p.y - origin.y) * dy) / (length * length))
                    .clamp(0.0, 1.0)
            })
            .unwrap_or(0.5),
    };
    let (nx, ny) = if placement.routed_parallel {
        if dx.abs() >= dy.abs() {
            (0.0, dx.signum())
        } else {
            (-dy.signum(), 0.0)
        }
    } else {
        (-dy / length, dx / length)
    };
    let (w, h) = (
        text_width(text) / CHAR_WIDTH * WORD_CHAR_WIDTH,
        text_height(text) as f64,
    );
    let offset = (nx.abs() * w + ny.abs() * h) / 2.0;
    let candidate = |position: f64, sign: f64, gap: f64, extra: f64| Point {
        x: origin.x + dx * position + sign * nx * (offset + gap + extra),
        y: origin.y + dy * position + sign * ny * (offset + gap + extra),
    };
    let sibling_segments: Vec<_> = placement
        .sibling_routes
        .iter()
        .flat_map(|route| {
            route.windows(2).map(|pair| {
                let dx = pair[1].x - pair[0].x;
                let dy = pair[1].y - pair[0].y;
                (pair[0], dx, dy, dx.hypot(dy))
            })
        })
        .collect();
    let collisions = |p: Point| {
        let segment_hits = segments
            .iter()
            .chain(&sibling_segments)
            .filter(|(a, dx, dy, _)| {
                let (min_x, max_x, min_y, max_y) = (
                    p.x - w / 2.0 - 2.0,
                    p.x + w / 2.0 + 2.0,
                    p.y - h / 2.0 - 2.0,
                    p.y + h / 2.0 + 2.0,
                );
                let mut lo: f64 = 0.0;
                let mut hi: f64 = 1.0;
                for (origin, delta, min, max) in
                    [(a.x, *dx, min_x, max_x), (a.y, *dy, min_y, max_y)]
                {
                    if delta.abs() < f64::EPSILON {
                        if origin < min || origin > max {
                            return false;
                        }
                    } else {
                        let t1 = (min - origin) / delta;
                        let t2 = (max - origin) / delta;
                        lo = lo.max(t1.min(t2));
                        hi = hi.min(t1.max(t2));
                    }
                }
                lo <= hi
            })
            .count();
        let left = p.x - w / 2.0 - 4.0;
        let right = p.x + w / 2.0 + 4.0;
        let top = p.y - h / 2.0 - 4.0;
        let bottom = p.y + h / 2.0 + 4.0;
        let label_hits = placement
            .obstacles
            .iter()
            .filter(|op| match op {
                Op::Label(label) => {
                    let x = label.at.x as f64;
                    let y = label.at.y as f64;
                    let width = text_width(&label.text) / CHAR_WIDTH * WORD_CHAR_WIDTH;
                    left < x + width
                        && x < right
                        && top < y + text_height(&label.text) as f64
                        && y < bottom
                }
                _ => false,
            })
            .count();
        let box_hits = placement
            .endpoint_bounds
            .iter()
            .filter(|r| {
                left < (r.x + r.w) as f64
                    && (r.x as f64) < right
                    && top < (r.y + r.h) as f64
                    && (r.y as f64) < bottom
            })
            .count();
        let outside = placement.frame.is_some_and(|r| {
            p.x - w / 2.0 < r.x as f64
                || p.x + w / 2.0 > (r.x + r.w) as f64
                || p.y - h / 2.0 < r.y as f64
                || p.y + h / 2.0 > (r.y + r.h) as f64
        });
        (usize::from(outside), segment_hits + label_hits, box_hits)
    };
    let gap = if endpoint.is_some() || placement.flow {
        16.0
    } else {
        8.0
    };
    let mut center = candidate(t, 1.0, gap, 0.0);
    let mut best = collisions(center);
    'search: for position in [t, 0.5]
        .into_iter()
        .take(if placement.flow { 2 } else { 1 })
    {
        for step in 0..=if placement.flow { 8 } else { 100 } {
            let extra = step as f64 * 8.0;
            for gap in [gap, 8.0, 4.0]
                .into_iter()
                .take(if placement.routed_parallel { 3 } else { 1 })
            {
                let (left, right) = (
                    candidate(position, 1.0, gap, extra),
                    candidate(position, -1.0, gap, extra),
                );
                let (left_hits, right_hits) = (collisions(left), collisions(right));
                let (next, hits) = if right_hits < left_hits {
                    (right, right_hits)
                } else {
                    (left, left_hits)
                };
                if !placement.flow || hits < best {
                    center = next;
                    best = hits;
                }
                if (!placement.flow && (left_hits.1 == 0 || right_hits.1 == 0))
                    || (placement.flow && best == (0, 0, 0))
                {
                    break 'search;
                }
            }
        }
    }
    label(
        id,
        text,
        Board {
            x: round(center.x - w / 2.0),
            y: round(center.y - h / 2.0),
        },
    )
}

fn board_route(route: &[Point], layout: &Layout) -> Vec<Point> {
    route
        .iter()
        .map(|p| {
            let p = layout.at(*p);
            Point {
                x: p.x as f64,
                y: p.y as f64,
            }
        })
        .collect()
}

fn board_point(point: Point, layout: &Layout) -> Point {
    let p = layout.at(point);
    Point {
        x: p.x as f64,
        y: p.y as f64,
    }
}

pub(crate) fn pair_key<'a>(from: &'a str, to: &'a str) -> (&'a str, &'a str) {
    if from <= to {
        (from, to)
    } else {
        (to, from)
    }
}

pub(crate) fn group_frame_ops(group: &FlowGroup, layout: &Layout) -> [Op; 2] {
    let title = decode_html_entities(&group.title);
    [
        layout.shape(
            layout.id("g", &group.id),
            Geo::Rectangle,
            group.bounds,
            None,
            Some(Color::Grey),
            Some(Dash::Dashed),
        ),
        label(
            layout.id("gt", &group.id),
            &title,
            layout.at(Point {
                x: group.bounds.x + 8.0,
                y: group.bounds.y + 4.0,
            }),
        ),
    ]
}

pub(crate) enum StandaloneReason {
    SelfLoop,
    Parallel,
    PathMode,
}

pub(crate) fn standalone_label_warning(noun: &str, id: &str, reason: StandaloneReason) -> String {
    match reason {
        StandaloneReason::SelfLoop => format!(
            "{noun} {id} is a self-loop; drawn as path; its label is standalone and will not follow box drags (a bound self-loop arrow has zero length in tldraw, so the loop is drawn as an unbound path)"
        ),
        StandaloneReason::Parallel => format!(
            "{noun} {id} runs parallel to another {noun}; its label is standalone and will not follow box drags (tldraw connect rejects bend and curve, so bound parallel arrows overlap and the {noun} is drawn as an unbound path)"
        ),
        StandaloneReason::PathMode => format!(
            "{noun} {id} label is standalone and will not follow box drags (routes=path draws unbound paths)"
        ),
    }
}

pub(crate) fn routed_arrow_ops(
    edge_id: &str,
    edge_label: &str,
    label_at: Option<Point>,
    route: &[Point],
    layout: &Layout,
    dash: Option<Dash>,
) -> Vec<Op> {
    let boards: Vec<_> = route.iter().map(|point| layout.at(*point)).collect();
    let (elbow, tip) = (boards[boards.len() - 2], boards[boards.len() - 1]);
    let mut ops = vec![
        path(
            layout.id("r", edge_id),
            boards[..boards.len() - 1].to_vec(),
            dash,
            None,
        ),
        arrow_between_points(layout.id("e", edge_id), elbow, tip, dash),
    ];
    if !edge_label.is_empty() {
        let route = board_route(route, layout);
        ops.push(route_label(
            layout.id("et", edge_id),
            edge_label,
            &route,
            label_at.map(|p| board_point(p, layout)),
            None,
            &[],
            &[],
        ));
    }
    ops
}

pub(crate) struct Layout<'a> {
    pub options: &'a Options,
}

impl Layout<'_> {
    pub fn at(&self, point: Point) -> Board {
        Board {
            x: round(self.options.origin.x + point.x * self.options.scale),
            y: round(self.options.origin.y + point.y * self.options.scale),
        }
    }

    pub fn size(&self, value: f64) -> i64 {
        round(value * self.options.scale)
    }

    pub fn id(&self, kind: &str, key: &str) -> String {
        format!("{}-{kind}-{key}", self.options.prefix)
    }

    pub fn shape(
        &self,
        id: String,
        geo: Geo,
        bounds: Bounds,
        text: Option<String>,
        color: Option<Color>,
        dash: Option<Dash>,
    ) -> Op {
        Op::Shape(Shape {
            op: Verb::Add,
            kind: Kind::Shape,
            geo,
            id,
            at: self.at(Point {
                x: bounds.x,
                y: bounds.y,
            }),
            w: self.size(bounds.w),
            h: self.size(bounds.h),
            size: Size::S,
            text,
            color,
            dash,
        })
    }
}

pub(crate) fn label(id: String, text: &str, at: Board) -> Op {
    Op::Label(Label {
        op: Verb::Add,
        kind: Kind::Label,
        id,
        text: text.to_string(),
        at,
        size: Size::S,
    })
}

pub(crate) fn path(id: String, points: Vec<Board>, dash: Option<Dash>, color: Option<Color>) -> Op {
    Op::Path(PathOp {
        op: Verb::Path,
        id,
        points,
        dash,
        color,
    })
}

pub(crate) fn arrow_between_points(id: String, from: Board, to: Board, dash: Option<Dash>) -> Op {
    Op::Connect(Connect {
        op: Verb::Connect,
        id,
        from: Endpoint::Point { point: from },
        to: Endpoint::Point { point: to },
        text: None,
        dash,
    })
}

pub(crate) fn dashed_if(on: bool) -> Option<Dash> {
    on.then_some(Dash::Dashed)
}

pub fn default_prefix(source: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(source.as_bytes());
    let hex: String = digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("mmd-{hex}")
}

pub fn validate(args: MermaidToTldrawArgs) -> Result<Request, String> {
    if args.board_id.trim().is_empty() {
        return Err("boardId must not be empty".into());
    }
    if args.source.trim().is_empty() {
        return Err("source must not be empty".into());
    }
    if args.source.len() > MAX_SOURCE_BYTES {
        return Err(format!("source exceeds {MAX_SOURCE_BYTES} bytes"));
    }
    let scale = args.scale.unwrap_or(1.0);
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_SCALE {
        return Err(format!(
            "scale must be greater than 0 and at most {MAX_SCALE}"
        ));
    }
    let origin = args
        .origin
        .map_or(Point { x: 0.0, y: 0.0 }, |origin| Point {
            x: origin.x,
            y: origin.y,
        });
    if ![origin.x, origin.y]
        .iter()
        .all(|value| value.is_finite() && value.abs() <= MAX_ORIGIN)
    {
        return Err(format!("origin must be within +/-{MAX_ORIGIN}"));
    }
    let prefix = match args.prefix {
        Some(prefix) => prefix,
        None => default_prefix(&args.source),
    };
    if prefix.is_empty()
        || prefix.chars().count() > MAX_PREFIX_CHARS
        || !prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "prefix must be 1-{MAX_PREFIX_CHARS} characters of letters, digits, '-' or '_'"
        ));
    }
    Ok(Request {
        board_id: args.board_id,
        source: args.source,
        options: Options {
            prefix,
            scale,
            origin,
            routes: args.routes.unwrap_or_default(),
        },
    })
}

pub fn plan(geometry: &Geometry, options: &Options) -> Plan {
    let layout = Layout { options };
    let mut attach_ops = Vec::new();
    let (mut ops, mut warnings) = match geometry {
        Geometry::Flowchart(flow) => flow::map(flow, &layout, &mut attach_ops),
        Geometry::Sequence(sequence) => sequence::map(sequence, &layout),
        Geometry::State(state) => state::map(state, &layout),
        Geometry::Class(class) => class::map(class, &layout),
        Geometry::Er(er) => er::map(er, &layout),
    };
    widen_narrow_boxes(&mut ops, &mut warnings);
    if matches!(
        geometry,
        Geometry::State(_) | Geometry::Class(_) | Geometry::Er(_)
    ) {
        check_multiline_growth_ops(&ops, &mut warnings);
    }
    let missing = match geometry {
        Geometry::Flowchart(flow) => &flow.missing,
        Geometry::Sequence(sequence) => &sequence.missing,
        Geometry::State(state) => &state.missing,
        Geometry::Class(class) => &class.missing,
        Geometry::Er(er) => &er.missing,
    };
    let mut all: Vec<String> = missing
        .iter()
        .map(|selector| format!("extraction missing: {selector}"))
        .collect();
    all.append(&mut warnings);
    let mut shape_ids: Vec<String> = Vec::with_capacity(ops.len());
    for op in &ops {
        shape_ids.push(op.id().to_string());
    }
    if shape_ids.len() > SCREENSHOT_SHAPE_LIMIT {
        all.push(format!(
            "{} shapes: tldraw_get_cluster_screenshot fails above ~{SCREENSHOT_SHAPE_LIMIT} shapes; screenshot smaller clusters",
            shape_ids.len()
        ));
    }
    let bounds = extent(&ops);
    Plan {
        ops,
        attach_ops,
        shape_ids,
        bounds,
        warnings: all,
    }
}

fn extent(ops: &[Op]) -> Extent {
    let mut boxes: Vec<(i64, i64, i64, i64)> = Vec::new();
    for op in ops {
        match op {
            Op::Shape(shape) => boxes.push((
                shape.at.x,
                shape.at.y,
                shape.at.x + shape.w,
                shape.at.y + shape.h,
            )),
            Op::Label(label) => boxes.push((
                label.at.x,
                label.at.y,
                label.at.x + text_width(&label.text).ceil() as i64,
                label.at.y + text_height(&label.text),
            )),
            Op::Path(path) => {
                for point in &path.points {
                    boxes.push((point.x, point.y, point.x, point.y));
                }
            }
            Op::Connect(connect) => {
                for end in [&connect.from, &connect.to] {
                    if let Endpoint::Point { point } = end {
                        boxes.push((point.x, point.y, point.x, point.y));
                    }
                }
            }
        }
    }
    let Some(first) = boxes.first().copied() else {
        return Extent::default();
    };
    let (left, top, right, bottom) = boxes.iter().fold(first, |acc, b| {
        (
            acc.0.min(b.0),
            acc.1.min(b.1),
            acc.2.max(b.2),
            acc.3.max(b.3),
        )
    });
    Extent {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

pub fn batches<T>(ops: &[T], limit: usize) -> Vec<&[T]> {
    ops.chunks(limit.max(1)).collect()
}
