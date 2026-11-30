use std::collections::HashMap;

use super::shaping::clean_route;
use super::{
    arrow_between_points, board_point, board_route, bound_route, dashed_if, decode_html_entities,
    group_frame_ops, path, rects_overlap, round, route_label_in_frame, shape_bounds, text_height,
    text_width, widen_narrow_boxes, ArrowLabel, Connect, Dash, Endpoint, FlowEdge, FlowGeometry,
    Geo, LabelPlacement, Layout, Op, Point, Rect, Routes, Verb,
};

#[derive(Clone, Copy)]
enum Anchor {
    Node,
    Group,
}

impl Anchor {
    fn kind(self) -> &'static str {
        match self {
            Anchor::Node => "n",
            Anchor::Group => "g",
        }
    }
}

fn geo_for(shape: &str) -> (Geo, Fit) {
    match shape {
        "circle" | "doublecircle" | "ellipse" => (Geo::Ellipse, Fit::Exact),
        "diamond" | "question" => (Geo::Diamond, Fit::Exact),
        "hexagon" => (Geo::Hexagon, Fit::Exact),
        "cloud" => (Geo::Cloud, Fit::Exact),
        "square" | "round" | "rect" | "rectangle" => (Geo::Rectangle, Fit::Exact),
        "stadium" => (Geo::Ellipse, Fit::Approximate),
        _ => (Geo::Rectangle, Fit::Approximate),
    }
}

enum Fit {
    Exact,
    Approximate,
}

fn geo_name(geo: Geo) -> &'static str {
    match geo {
        Geo::Ellipse => "ellipse",
        _ => "rectangle",
    }
}

pub(super) fn map(
    flow: &FlowGeometry,
    layout: &Layout,
    attach_ops: &mut Vec<ArrowLabel>,
) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut warnings = Vec::new();
    let mut anchors: HashMap<&str, Anchor> = flow
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), Anchor::Node))
        .collect();
    anchors.extend(flow.groups.iter().map(|g| (g.id.as_str(), Anchor::Group)));
    for group in &flow.groups {
        ops.extend(group_frame_ops(group, layout));
    }
    let mut approximated: Vec<(&str, Geo)> = Vec::new();
    for node in &flow.nodes {
        let (geo, fit) = geo_for(&node.shape);
        if matches!(fit, Fit::Approximate)
            && !approximated.iter().any(|(shape, _)| *shape == node.shape)
        {
            approximated.push((&node.shape, geo));
        }
        let text = (!node.text.is_empty()).then(|| decode_html_entities(&node.text));
        ops.push(layout.shape(layout.id("n", &node.id), geo, node.bounds, text, None, None));
    }
    warnings.extend(
        approximated
            .iter()
            .map(|(shape, geo)| format!("shape '{shape}' drawn as {}", geo_name(*geo))),
    );
    widen_narrow_boxes(&mut ops, &mut warnings);
    let mut pair_sizes: HashMap<(&str, &str), usize> = HashMap::new();
    for edge in &flow.edges {
        *pair_sizes.entry(pair_key(edge)).or_default() += 1;
    }
    for edge in &flow.edges {
        let (Some(from), Some(to)) = (
            anchors.get(edge.from.as_str()),
            anchors.get(edge.to.as_str()),
        ) else {
            warnings.push(format!(
                "edge {} references an unknown node; skipped",
                edge.id
            ));
            continue;
        };
        let text = decode_html_entities(&edge.label);
        let dash = dashed_if(edge.stroke == "dotted");
        let route = clean_route(&edge.points);
        let self_loop = edge.from == edge.to;
        let parallel = pair_sizes[&pair_key(edge)] > 1;
        let routed =
            (layout.options.routes == Routes::Path || parallel || self_loop) && route.len() > 2;
        let from_id = layout.id(from.kind(), &edge.from);
        let to_id = layout.id(to.kind(), &edge.to);
        if routed {
            if self_loop && text.is_empty() {
                warnings.push(format!("edge {} is a self-loop; drawn as path", edge.id));
            }
            ops.extend(routed_edge(edge, &route, layout, dash));
        } else {
            ops.push(Op::Connect(Connect {
                op: Verb::Connect,
                id: layout.id("e", &edge.id),
                from: Endpoint::Shape(from_id.clone()),
                to: Endpoint::Shape(to_id.clone()),
                text: None,
                dash,
            }));
        }
        if !text.is_empty() {
            let endpoints: Vec<_> = [shape_bounds(&ops, &from_id), shape_bounds(&ops, &to_id)]
                .into_iter()
                .flatten()
                .collect();
            let shaft = if routed {
                board_route(&route, layout)
            } else if endpoints.len() == 2 {
                bound_route(endpoints[0], endpoints[1])
            } else {
                continue;
            };
            let frame = flow
                .groups
                .iter()
                .filter_map(|group| {
                    let frame = shape_bounds(&ops, &layout.id("g", &group.id))?;
                    let contains = |p: Point| {
                        p.x >= frame.x as f64
                            && p.x <= (frame.x + frame.w) as f64
                            && p.y >= frame.y as f64
                            && p.y <= (frame.y + frame.h) as f64
                    };
                    (shaft.iter().copied().all(contains)
                        && endpoints.iter().all(|r| {
                            contains(Point {
                                x: r.x as f64 + r.w as f64 / 2.0,
                                y: r.y as f64 + r.h as f64 / 2.0,
                            })
                        }))
                    .then_some(frame)
                })
                .min_by_key(|frame| frame.w.saturating_mul(frame.h));
            if !routed
                && !parallel
                && arrow_label_fits(&text, shaft[0], shaft[1], frame, &endpoints, &ops)
            {
                attach_ops.push(ArrowLabel {
                    op: Verb::Place,
                    subject: format!("shape:{}", layout.id("e", &edge.id)),
                    text,
                });
                continue;
            }
            let sibling_routes: Vec<_> = if parallel {
                flow.edges
                    .iter()
                    .filter(|other| other.id != edge.id && pair_key(other) == pair_key(edge))
                    .filter_map(|other| {
                        let route = clean_route(&other.points);
                        if route.len() > 2 {
                            Some(board_route(&route, layout))
                        } else if endpoints.len() == 2 {
                            Some(bound_route(endpoints[0], endpoints[1]))
                        } else {
                            None
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };
            warnings.push(standalone_label_warning(
                edge,
                if self_loop {
                    StandaloneReason::SelfLoop
                } else if parallel {
                    StandaloneReason::Parallel
                } else if routed {
                    StandaloneReason::PathMode
                } else {
                    StandaloneReason::Crowded
                },
            ));
            ops.push(route_label_in_frame(
                layout.id("et", &edge.id),
                &text,
                &shaft,
                edge.label_at.map(|p| board_point(p, layout)),
                None,
                LabelPlacement {
                    obstacles: &ops,
                    endpoint_bounds: &endpoints,
                    frame,
                    flow: true,
                    sibling_routes: &sibling_routes,
                    routed_parallel: routed && parallel,
                },
            ));
        }
    }
    (ops, warnings)
}

enum StandaloneReason {
    SelfLoop,
    Parallel,
    PathMode,
    Crowded,
}

fn standalone_label_warning(edge: &FlowEdge, reason: StandaloneReason) -> String {
    let id = &edge.id;
    match reason {
        StandaloneReason::SelfLoop => format!(
            "edge {id} is a self-loop; drawn as path; its label is standalone and will not follow box drags (a bound self-loop arrow has zero length in tldraw, so the loop is drawn as an unbound path)"
        ),
        StandaloneReason::Parallel => format!(
            "edge {id} runs parallel to another edge; its label is standalone and will not follow box drags (tldraw connect rejects bend and curve, so bound parallel arrows overlap and the edge is drawn as an unbound path)"
        ),
        StandaloneReason::PathMode => format!(
            "edge {id} label is standalone and will not follow box drags (routes=path draws unbound paths)"
        ),
        StandaloneReason::Crowded => format!(
            "edge {id} label is standalone and will not follow box drags (no clear space at the arrow midpoint)"
        ),
    }
}

fn arrow_label_fits(
    text: &str,
    from: Point,
    to: Point,
    frame: Option<Rect>,
    endpoints: &[Rect],
    obstacles: &[Op],
) -> bool {
    let dx = (to.x - from.x).abs();
    let dy = (to.y - from.y).abs();
    let length = dx.hypot(dy);
    let w = text_width(text).ceil() as i64 + 8;
    let h = text_height(text) + 8;
    let shaft_clearance = 16.0;
    if length <= shaft_clearance
        || (w as f64 / dx).min(h as f64 / dy) > 1.0 - shaft_clearance / length
    {
        return false;
    }
    let label = Rect {
        x: round((from.x + to.x - w as f64) / 2.0),
        y: round((from.y + to.y - h as f64) / 2.0),
        w,
        h,
    };
    frame.is_none_or(|r| {
        label.x >= r.x && label.y >= r.y && label.x + w <= r.x + r.w && label.y + h <= r.y + r.h
    }) && !endpoints.iter().any(|r| rects_overlap(label, *r))
        && !obstacles.iter().any(|op| {
            let bounds = match op {
                Op::Shape(shape) if shape.dash.is_none() => Rect {
                    x: shape.at.x,
                    y: shape.at.y,
                    w: shape.w,
                    h: shape.h,
                },
                Op::Label(text) => Rect {
                    x: text.at.x,
                    y: text.at.y,
                    w: text_width(&text.text).ceil() as i64,
                    h: text_height(&text.text),
                },
                _ => return false,
            };
            rects_overlap(label, bounds)
        })
}

fn routed_edge(edge: &FlowEdge, route: &[Point], layout: &Layout, dash: Option<Dash>) -> Vec<Op> {
    let boards: Vec<_> = route.iter().map(|point| layout.at(*point)).collect();
    let (elbow, tip) = (boards[boards.len() - 2], boards[boards.len() - 1]);
    vec![
        path(
            layout.id("r", &edge.id),
            boards[..boards.len() - 1].to_vec(),
            dash,
            None,
        ),
        arrow_between_points(layout.id("e", &edge.id), elbow, tip, dash),
    ]
}

fn pair_key(edge: &FlowEdge) -> (&str, &str) {
    if edge.from <= edge.to {
        (&edge.from, &edge.to)
    } else {
        (&edge.to, &edge.from)
    }
}
