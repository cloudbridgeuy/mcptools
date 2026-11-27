use std::collections::HashMap;

use super::shaping::{clean_route, longest_segment_midpoint};
use super::{
    arrow_between_points, centered_label, dashed_if, decode_html_entities, endpoint_card_center,
    group_frame_ops, pair_key, path, routed_arrow_ops, ClassGeometry, ClassNode, ClassRelation,
    Color, Connect, Dash, Endpoint, Geo, Layout, Op, Point, Routes, Verb,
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
                        let center = rel
                            .label_at
                            .unwrap_or_else(|| longest_segment_midpoint(&route));
                        ops.push(centered_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            center,
                            layout,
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
                        let center = rel
                            .label_at
                            .unwrap_or_else(|| longest_segment_midpoint(&route));
                        ops.push(centered_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            center,
                            layout,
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
                let parallel = pair_sizes
                    .get(&pair_key(&rel.from, &rel.to))
                    .copied()
                    .unwrap_or(0)
                    > 1;
                if (layout.options.routes == Routes::Path || parallel || self_loop)
                    && oriented.len() > 2
                {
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
                    if !display_label.is_empty() && !route.is_empty() {
                        let center = rel
                            .label_at
                            .unwrap_or_else(|| longest_segment_midpoint(&route));
                        ops.push(centered_label(
                            layout.id("et", &rel.id),
                            &display_label,
                            center,
                            layout,
                        ));
                    }
                }
            }
        }

        if !rel.start_card.is_empty() && route.len() >= 2 {
            let start_card = decode_html_entities(&rel.start_card);
            let center = rel
                .start_card_at
                .unwrap_or_else(|| endpoint_card_center(&route, true));
            ops.push(centered_label(
                layout.id("cs", &rel.id),
                &start_card,
                center,
                layout,
            ));
        }
        if !rel.end_card.is_empty() && route.len() >= 2 {
            let end_card = decode_html_entities(&rel.end_card);
            let center = rel
                .end_card_at
                .unwrap_or_else(|| endpoint_card_center(&route, false));
            ops.push(centered_label(
                layout.id("ce", &rel.id),
                &end_card,
                center,
                layout,
            ));
        }
    }

    (ops, warnings)
}
