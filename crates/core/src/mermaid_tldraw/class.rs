use std::collections::HashMap;

use super::shaping::clean_route;
use super::{
    arrow_between_points, board_point, board_route, bound_route, dashed_if, decode_html_entities,
    fit_multiline_shapes, group_frame_ops, pair_key, path, route_label, routed_arrow_ops,
    shape_bounds, widen_narrow_boxes, ClassGeometry, ClassNode, ClassRelation, Color, Connect,
    Dash, Endpoint, Geo, Layout, Op, Point, Routes, Verb,
};

#[derive(Clone, Copy)]
enum Anchor {
    Class,
    Note,
    Namespace,
}

impl Anchor {
    fn kind(self) -> &'static str {
        match self {
            Anchor::Class => "c",
            Anchor::Note => "note",
            Anchor::Namespace => "g",
        }
    }
}

fn format_class_body(cls: &ClassNode) -> String {
    let mut header: Vec<String> = cls
        .annotations
        .iter()
        .map(|ann| format!("«{}»", decode_html_entities(ann)))
        .collect();
    header.push(decode_html_entities(&cls.name));
    let mut sections = vec![header.join("\n")];
    if !cls.attributes.is_empty() {
        let attrs: Vec<String> = cls
            .attributes
            .iter()
            .map(|a| decode_html_entities(a))
            .collect();
        sections.push(attrs.join("\n"));
    }
    if !cls.methods.is_empty() {
        let methods: Vec<String> = cls
            .methods
            .iter()
            .map(|m| decode_html_entities(m))
            .collect();
        sections.push(methods.join("\n"));
    }
    sections.join("\n---\n")
}

fn uml_label(kind: &str, label: &str) -> String {
    if label.is_empty() || label.eq_ignore_ascii_case(kind) {
        format!("«{kind}»")
    } else {
        format!("«{kind}» {label}")
    }
}

fn normalize_arrow<'a>(arrow: &'a str, rel_id: &str, warnings: &mut Vec<String>) -> &'a str {
    match arrow {
        "" | "none" => "none",
        "extension" | "composition" | "aggregation" | "dependency" | "lollipop" => arrow,
        other => {
            warnings.push(format!(
                "relation {rel_id} has unsupported arrow '{other}'; drawn as plain arrow"
            ));
            "dependency"
        }
    }
}

enum RelationKind {
    Undirected,
    Directed { reverse: bool },
    Bidirectional,
}

fn classify_relation(rel: &ClassRelation, warnings: &mut Vec<String>) -> (RelationKind, String) {
    let start = normalize_arrow(&rel.start_arrow, &rel.id, warnings);
    let end = normalize_arrow(&rel.end_arrow, &rel.id, warnings);
    let decoded_label = decode_html_entities(&rel.label);
    match (start, end) {
        ("none", "none") => (RelationKind::Undirected, decoded_label),
        ("extension", "none") => (
            RelationKind::Directed { reverse: true },
            uml_label(
                if rel.dashed { "implements" } else { "extends" },
                &decoded_label,
            ),
        ),
        ("none", "extension") => (
            RelationKind::Directed { reverse: false },
            uml_label(
                if rel.dashed { "implements" } else { "extends" },
                &decoded_label,
            ),
        ),
        ("composition", "none") => (
            RelationKind::Directed { reverse: false },
            uml_label("composition", &decoded_label),
        ),
        ("none", "composition") => (
            RelationKind::Directed { reverse: true },
            uml_label("composition", &decoded_label),
        ),
        ("aggregation", "none") => (
            RelationKind::Directed { reverse: false },
            uml_label("aggregation", &decoded_label),
        ),
        ("none", "aggregation") => (
            RelationKind::Directed { reverse: true },
            uml_label("aggregation", &decoded_label),
        ),
        ("dependency", "none") => (RelationKind::Directed { reverse: true }, decoded_label),
        ("none", "dependency") => (RelationKind::Directed { reverse: false }, decoded_label),
        ("lollipop", "none") => (
            RelationKind::Directed { reverse: true },
            uml_label("interface", &decoded_label),
        ),
        ("none", "lollipop") => (
            RelationKind::Directed { reverse: false },
            uml_label("interface", &decoded_label),
        ),
        (a, b) => {
            let tag = match (a, b) {
                ("extension", _) | (_, "extension") => Some("extends"),
                ("composition", _) | (_, "composition") => Some("composition"),
                ("aggregation", _) | (_, "aggregation") => Some("aggregation"),
                _ => None,
            };
            let text = match tag {
                Some(kind) => uml_label(kind, &decoded_label),
                None => decoded_label,
            };
            (RelationKind::Bidirectional, text)
        }
    }
}

pub(super) fn map(class: &ClassGeometry, layout: &Layout) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut warnings: Vec<String> = class
        .skipped
        .iter()
        .map(|item| format!("skipped unsupported class feature: {item}"))
        .collect();
    let mut anchors: HashMap<&str, Anchor> = HashMap::new();

    for ns in &class.namespaces {
        anchors.insert(ns.id.as_str(), Anchor::Namespace);
        ops.extend(group_frame_ops(ns, layout));
    }

    for cls in &class.classes {
        anchors.insert(cls.id.as_str(), Anchor::Class);
        let shape_id = layout.id("c", &cls.id);
        let body = format_class_body(cls);
        ops.push(layout.shape(shape_id, Geo::Rectangle, cls.bounds, Some(body), None, None));
    }

    for note in &class.notes {
        anchors.insert(note.id.as_str(), Anchor::Note);
        let shape_id = layout.id("note", &note.id);
        let text = (!note.text.is_empty()).then(|| decode_html_entities(&note.text));
        ops.push(layout.shape(
            shape_id,
            Geo::Rectangle,
            note.bounds,
            text,
            Some(Color::Yellow),
            None,
        ));
    }

    widen_narrow_boxes(&mut ops, &mut warnings);
    fit_multiline_shapes(&mut ops);
    for ns in &class.namespaces {
        let frame_id = layout.id("g", &ns.id);
        let Some(mut frame) = shape_bounds(&ops, &frame_id) else {
            continue;
        };
        let original_frame = frame;
        for cls in &class.classes {
            let c = cls.bounds;
            let n = ns.bounds;
            if c.x >= n.x && c.y >= n.y && c.x + c.w <= n.x + n.w && c.y + c.h <= n.y + n.h {
                if let Some(child) = shape_bounds(&ops, &layout.id("c", &cls.id)) {
                    let left = frame.x.min(child.x - 16);
                    let top = frame.y.min(child.y - 16);
                    let right = (frame.x + frame.w).max(child.x + child.w + 16);
                    let bottom = (frame.y + frame.h).max(child.y + child.h + 16);
                    frame = super::Rect {
                        x: left,
                        y: top,
                        w: right - left,
                        h: bottom - top,
                    };
                }
            }
        }
        for op in &mut ops {
            match op {
                Op::Shape(shape) if shape.id == frame_id => {
                    shape.at.x = frame.x;
                    shape.at.y = frame.y;
                    shape.w = frame.w;
                    shape.h = frame.h;
                }
                Op::Label(label) if label.id == layout.id("gt", &ns.id) => {
                    label.at.x += frame.x - original_frame.x;
                    label.at.y += frame.y - original_frame.y;
                }
                _ => {}
            }
        }
    }

    let mut pair_sizes: HashMap<(&str, &str), usize> = HashMap::new();
    for rel in &class.relations {
        if !rel.note {
            *pair_sizes.entry(pair_key(&rel.from, &rel.to)).or_default() += 1;
        }
    }

    for rel in &class.relations {
        let (Some(from_anchor), Some(to_anchor)) =
            (anchors.get(rel.from.as_str()), anchors.get(rel.to.as_str()))
        else {
            warnings.push(format!(
                "relation {} references an unknown class; skipped",
                rel.id
            ));
            continue;
        };
        let relation_start = ops.len();
        let route = clean_route(&rel.points);
        if rel.note {
            if route.len() >= 2 {
                ops.push(path(
                    layout.id("e", &rel.id),
                    route.iter().map(|p| layout.at(*p)).collect(),
                    Some(Dash::Dashed),
                    Some(Color::Grey),
                ));
            } else {
                warnings.push(format!("note edge {} has no route; skipped", rel.id));
            }
            continue;
        }

        let dash = dashed_if(rel.dashed);
        let (kind, display_label) = classify_relation(rel, &mut warnings);
        let routed = match kind {
            RelationKind::Directed { .. } => {
                (layout.options.routes == Routes::Path
                    || pair_sizes
                        .get(&pair_key(&rel.from, &rel.to))
                        .copied()
                        .unwrap_or(0)
                        > 1
                    || rel.from == rel.to)
                    && route.len() > 2
            }
            _ => true,
        };
        let endpoints = (
            shape_bounds(&ops, &layout.id(from_anchor.kind(), &rel.from)),
            shape_bounds(&ops, &layout.id(to_anchor.kind(), &rel.to)),
        );
        let endpoint_bounds: Vec<_> = if routed {
            Vec::new()
        } else {
            [
                (!matches!(from_anchor, Anchor::Namespace))
                    .then_some(endpoints.0)
                    .flatten(),
                (!matches!(to_anchor, Anchor::Namespace))
                    .then_some(endpoints.1)
                    .flatten(),
            ]
            .into_iter()
            .flatten()
            .collect()
        };
        let actual_route = match (routed, endpoints) {
            (false, (Some(a), Some(b))) => bound_route(a, b),
            _ => board_route(&route, layout),
        };
        match kind {
            RelationKind::Undirected => {
                if route.len() >= 2 {
                    ops.push(path(
                        layout.id("r", &rel.id),
                        route.iter().map(|p| layout.at(*p)).collect(),
                        dash,
                        None,
                    ));
                    if !display_label.is_empty() {
                        ops.push(route_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            &actual_route,
                            rel.label_at.map(|p| board_point(p, layout)),
                            None,
                            &[],
                            &endpoint_bounds,
                        ));
                    }
                } else {
                    warnings.push(format!("relation {} has no route; skipped", rel.id));
                }
            }
            RelationKind::Bidirectional => {
                if route.len() >= 2 {
                    let boards: Vec<_> = route.iter().map(|p| layout.at(*p)).collect();
                    if boards.len() > 2 {
                        ops.push(path(
                            layout.id("r", &rel.id),
                            boards[1..boards.len() - 1].to_vec(),
                            dash,
                            None,
                        ));
                    }
                    ops.push(arrow_between_points(
                        layout.id("es", &rel.id),
                        boards[1],
                        boards[0],
                        dash,
                    ));
                    ops.push(arrow_between_points(
                        layout.id("e", &rel.id),
                        boards[boards.len() - 2],
                        boards[boards.len() - 1],
                        dash,
                    ));
                    if !display_label.is_empty() {
                        ops.push(route_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            &actual_route,
                            rel.label_at.map(|p| board_point(p, layout)),
                            None,
                            &[],
                            &endpoint_bounds,
                        ));
                    }
                } else {
                    warnings.push(format!("relation {} has no route; skipped", rel.id));
                }
            }
            RelationKind::Directed { reverse } => {
                let (from_id, to_id) = if reverse {
                    (
                        layout.id(to_anchor.kind(), &rel.to),
                        layout.id(from_anchor.kind(), &rel.from),
                    )
                } else {
                    (
                        layout.id(from_anchor.kind(), &rel.from),
                        layout.id(to_anchor.kind(), &rel.to),
                    )
                };
                let oriented: Vec<Point> = if reverse {
                    route.iter().rev().copied().collect()
                } else {
                    route.clone()
                };
                let self_loop = rel.from == rel.to;
                if routed {
                    if self_loop {
                        warnings.push(format!("relation {} is a self-loop; drawn as path", rel.id));
                    }
                    ops.extend(routed_arrow_ops(
                        &rel.id,
                        &display_label,
                        rel.label_at,
                        &oriented,
                        layout,
                        dash,
                    ));
                } else {
                    ops.push(Op::Connect(Connect {
                        op: Verb::Connect,
                        id: layout.id("e", &rel.id),
                        from: Endpoint::Shape(from_id),
                        to: Endpoint::Shape(to_id),
                        text: None,
                        dash,
                    }));
                    if !display_label.is_empty() && actual_route.len() >= 2 {
                        ops.push(route_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            &actual_route,
                            None,
                            None,
                            &[],
                            &endpoint_bounds,
                        ));
                    }
                }
            }
        }

        if actual_route.len() >= 2 {
            if !rel.start_card.is_empty() {
                let text = decode_html_entities(&rel.start_card);
                ops.push(route_label(
                    layout.id("cs", &rel.id),
                    &text,
                    &actual_route,
                    None,
                    Some(true),
                    &ops[relation_start..],
                    &endpoint_bounds,
                ));
            }
            if !rel.end_card.is_empty() {
                let text = decode_html_entities(&rel.end_card);
                ops.push(route_label(
                    layout.id("ce", &rel.id),
                    &text,
                    &actual_route,
                    None,
                    Some(false),
                    &ops[relation_start..],
                    &endpoint_bounds,
                ));
            }
        }
    }

    (ops, warnings)
}
