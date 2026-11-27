use std::collections::HashMap;

use super::shaping::{clean_route, longest_segment_midpoint};
use super::{
    arrow_between_points, dashed_if, label, path, round, text_height, text_width, Color, Connect,
    Dash, Endpoint, FlowEdge, FlowGeometry, Geo, Layout, Op, Point, Routes, Verb,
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

pub(super) fn map(flow: &FlowGeometry, layout: &Layout) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut warnings = Vec::new();
    let mut anchors: HashMap<&str, Anchor> = flow
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), Anchor::Node))
        .collect();
    anchors.extend(flow.groups.iter().map(|g| (g.id.as_str(), Anchor::Group)));
    for group in &flow.groups {
        ops.push(layout.shape(
            layout.id("g", &group.id),
            Geo::Rectangle,
            group.bounds,
            None,
            Some(Color::Grey),
            Some(Dash::Dashed),
        ));
        ops.push(label(
            layout.id("gt", &group.id),
            &group.title,
            layout.at(Point {
                x: group.bounds.x + 8.0,
                y: group.bounds.y + 4.0,
            }),
        ));
    }
    let mut approximated: Vec<(&str, Geo)> = Vec::new();
    for node in &flow.nodes {
        let (geo, fit) = geo_for(&node.shape);
        if matches!(fit, Fit::Approximate)
            && !approximated.iter().any(|(shape, _)| *shape == node.shape)
        {
            approximated.push((&node.shape, geo));
        }
        let text = (!node.text.is_empty()).then(|| node.text.clone());
        ops.push(layout.shape(layout.id("n", &node.id), geo, node.bounds, text, None, None));
    }
    warnings.extend(
        approximated
            .iter()
            .map(|(shape, geo)| format!("shape '{shape}' drawn as {}", geo_name(*geo))),
    );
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
        let dash = dashed_if(edge.stroke == "dotted");
        let route = clean_route(&edge.points);
        let self_loop = edge.from == edge.to;
        let parallel = pair_sizes[&pair_key(edge)] > 1;
        if (layout.options.routes == Routes::Path || parallel || self_loop) && route.len() > 2 {
            if self_loop {
                warnings.push(format!("edge {} is a self-loop; drawn as path", edge.id));
            }
            ops.extend(routed_edge(edge, &route, layout, dash));
            continue;
        }
        ops.push(Op::Connect(Connect {
            op: Verb::Connect,
            id: layout.id("e", &edge.id),
            from: Endpoint::Shape(layout.id(from.kind(), &edge.from)),
            to: Endpoint::Shape(layout.id(to.kind(), &edge.to)),
            text: (!edge.label.is_empty()).then(|| edge.label.clone()),
            dash,
        }));
    }
    (ops, warnings)
}

fn routed_edge(edge: &FlowEdge, route: &[Point], layout: &Layout, dash: Option<Dash>) -> Vec<Op> {
    let boards: Vec<_> = route.iter().map(|point| layout.at(*point)).collect();
    let (elbow, tip) = (boards[boards.len() - 2], boards[boards.len() - 1]);
    let mut ops = vec![
        path(
            layout.id("r", &edge.id),
            boards[..boards.len() - 1].to_vec(),
            dash,
            None,
        ),
        arrow_between_points(layout.id("e", &edge.id), elbow, tip, dash),
    ];
    if !edge.label.is_empty() {
        let middle = layout.at(edge
            .label_at
            .unwrap_or_else(|| longest_segment_midpoint(route)));
        ops.push(label(
            layout.id("et", &edge.id),
            &edge.label,
            super::Board {
                x: round(middle.x as f64 - text_width(&edge.label) / 2.0),
                y: round(middle.y as f64 - text_height(&edge.label) as f64 / 2.0),
            },
        ));
    }
    ops
}

fn pair_key(edge: &FlowEdge) -> (&str, &str) {
    if edge.from <= edge.to {
        (&edge.from, &edge.to)
    } else {
        (&edge.to, &edge.from)
    }
}
