use std::collections::HashMap;

use super::shaping::clean_route;
use super::{
    decode_html_entities, group_frame_ops, pair_key, path, routed_arrow_ops,
    standalone_label_warning, Bounds, Color, Connect, Dash, Endpoint, Geo, Layout, Op, Routes,
    StandaloneReason, StateGeometry, Verb,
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

pub(super) fn map(state: &StateGeometry, layout: &Layout) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut warnings: Vec<String> = state
        .skipped
        .iter()
        .map(|item| format!("skipped unsupported state feature: {item}"))
        .collect();
    let mut anchors: HashMap<&str, Anchor> = HashMap::new();

    for group in &state.groups {
        anchors.insert(group.id.as_str(), Anchor::Group);
        ops.extend(group_frame_ops(group, layout));
    }

    for node in &state.nodes {
        let shape_id = layout.id("n", &node.id);
        match node.kind.as_str() {
            "start" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                ops.push(layout.shape(shape_id, Geo::Ellipse, node.bounds, None, None, None));
            }
            "end" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                ops.push(layout.shape(shape_id, Geo::Ellipse, node.bounds, None, None, None));
                let inner = Bounds {
                    x: node.bounds.x + node.bounds.w * 0.25,
                    y: node.bounds.y + node.bounds.h * 0.25,
                    w: node.bounds.w * 0.5,
                    h: node.bounds.h * 0.5,
                };
                ops.push(layout.shape(
                    layout.id("ne", &node.id),
                    Geo::Ellipse,
                    inner,
                    None,
                    None,
                    None,
                ));
            }
            "choice" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                ops.push(layout.shape(shape_id, Geo::Diamond, node.bounds, None, None, None));
            }
            "fork" | "join" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                ops.push(layout.shape(
                    shape_id,
                    Geo::Rectangle,
                    node.bounds,
                    None,
                    Some(Color::Grey),
                    None,
                ));
            }
            "note" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                let text = (!node.text.is_empty()).then(|| decode_html_entities(&node.text));
                ops.push(layout.shape(
                    shape_id,
                    Geo::Rectangle,
                    node.bounds,
                    text,
                    Some(Color::Yellow),
                    None,
                ));
            }
            "state" => {
                anchors.insert(node.id.as_str(), Anchor::Node);
                let text = (!node.text.is_empty()).then(|| decode_html_entities(&node.text));
                ops.push(layout.shape(shape_id, Geo::Rectangle, node.bounds, text, None, None));
            }
            other => {
                warnings.push(format!(
                    "state '{}' has unsupported kind '{other}'; skipped",
                    node.id
                ));
            }
        }
    }

    let mut pair_sizes: HashMap<(&str, &str), usize> = HashMap::new();
    for edge in &state.edges {
        if !edge.note {
            *pair_sizes
                .entry(pair_key(&edge.from, &edge.to))
                .or_default() += 1;
        }
    }

    for edge in &state.edges {
        let (Some(from), Some(to)) = (
            anchors.get(edge.from.as_str()),
            anchors.get(edge.to.as_str()),
        ) else {
            warnings.push(format!(
                "edge {} references an unknown state; skipped",
                edge.id
            ));
            continue;
        };
        let route = clean_route(&edge.points);
        if edge.note {
            if route.len() >= 2 {
                ops.push(path(
                    layout.id("e", &edge.id),
                    route.iter().map(|p| layout.at(*p)).collect(),
                    Some(Dash::Dashed),
                    Some(Color::Grey),
                ));
            } else {
                warnings.push(format!("note edge {} has no route; skipped", edge.id));
            }
            continue;
        }
        let edge_label = decode_html_entities(&edge.label);
        let self_loop = edge.from == edge.to;
        let parallel = pair_sizes
            .get(&pair_key(&edge.from, &edge.to))
            .copied()
            .unwrap_or(0)
            > 1;
        if (layout.options.routes == Routes::Path || parallel || self_loop) && route.len() > 2 {
            if !edge_label.is_empty() {
                warnings.push(standalone_label_warning(
                    "edge",
                    &edge.id,
                    if self_loop {
                        StandaloneReason::SelfLoop
                    } else if parallel {
                        StandaloneReason::Parallel
                    } else {
                        StandaloneReason::PathMode
                    },
                ));
            } else if self_loop {
                warnings.push(format!("edge {} is a self-loop; drawn as path", edge.id));
            }
            ops.extend(routed_arrow_ops(
                &edge.id,
                &edge_label,
                edge.label_at,
                &route,
                layout,
                None,
            ));
            continue;
        }
        ops.push(Op::Connect(Connect {
            op: Verb::Connect,
            id: layout.id("e", &edge.id),
            from: Endpoint::Shape(layout.id(from.kind(), &edge.from)),
            to: Endpoint::Shape(layout.id(to.kind(), &edge.to)),
            text: (!edge_label.is_empty()).then_some(edge_label),
            dash: None,
        }));
    }

    (ops, warnings)
}
