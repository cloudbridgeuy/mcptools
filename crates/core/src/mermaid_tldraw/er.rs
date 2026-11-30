use std::collections::{HashMap, HashSet};

use super::shaping::clean_route;
use super::{
    board_point, board_route, bound_route, dashed_if, decode_html_entities, fit_multiline_shapes,
    pair_key, path, route_label, shape_bounds, standalone_label_warning, widen_narrow_boxes,
    Connect, Endpoint, ErEntity, ErGeometry, Geo, Layout, Op, Routes, StandaloneReason, Verb,
};

fn format_entity_body(entity: &ErEntity) -> String {
    let title = decode_html_entities(if entity.alias.is_empty() {
        entity.name.as_str()
    } else {
        entity.alias.as_str()
    });
    if entity.attributes.is_empty() {
        return title;
    }
    let rows: Vec<String> = entity
        .attributes
        .iter()
        .map(|attr| {
            let mut parts: Vec<String> = Vec::new();
            if !attr.attr_type.is_empty() {
                parts.push(decode_html_entities(&attr.attr_type));
            }
            if !attr.name.is_empty() {
                parts.push(decode_html_entities(&attr.name));
            }
            if !attr.keys.is_empty() {
                let keys: Vec<String> = attr.keys.iter().map(|k| decode_html_entities(k)).collect();
                parts.push(keys.join(","));
            }
            if !attr.comment.is_empty() {
                parts.push(format!("\"{}\"", decode_html_entities(&attr.comment)));
            }
            parts.join(" ")
        })
        .collect();
    format!("{title}\n---\n{}", rows.join("\n"))
}

fn cardinality_label<'a>(card: &'a str, rel_id: &str, warnings: &mut Vec<String>) -> &'a str {
    match card {
        "" => "",
        "only_one" => "1",
        "zero_or_one" => "0..1",
        "one_or_more" => "1..*",
        "zero_or_more" => "0..*",
        "md_parent" => {
            warnings.push(format!(
                "relationship {rel_id} uses md_parent cardinality; drawn as 'parent'"
            ));
            "parent"
        }
        other => {
            warnings.push(format!(
                "relationship {rel_id} has unknown cardinality '{other}'"
            ));
            other
        }
    }
}

pub(super) fn map(er: &ErGeometry, layout: &Layout) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut warnings: Vec<String> = er
        .skipped
        .iter()
        .map(|item| format!("skipped unsupported ER feature: {item}"))
        .collect();
    let mut entities: HashSet<&str> = HashSet::new();

    for entity in &er.entities {
        entities.insert(entity.id.as_str());
        let shape_id = layout.id("en", &entity.id);
        let body = format_entity_body(entity);
        ops.push(layout.shape(
            shape_id,
            Geo::Rectangle,
            entity.bounds,
            Some(body),
            None,
            None,
        ));
    }

    widen_narrow_boxes(&mut ops, &mut warnings);
    fit_multiline_shapes(&mut ops);

    let mut pair_sizes: HashMap<(&str, &str), usize> = HashMap::new();
    for rel in &er.relationships {
        *pair_sizes.entry(pair_key(&rel.from, &rel.to)).or_default() += 1;
    }

    for rel in &er.relationships {
        if !entities.contains(rel.from.as_str()) || !entities.contains(rel.to.as_str()) {
            warnings.push(format!(
                "relationship {} references an unknown entity; skipped",
                rel.id
            ));
            continue;
        }
        let relation_start = ops.len();
        let route = clean_route(&rel.points);
        let dash = dashed_if(!rel.identifying);
        let self_loop = rel.from == rel.to;
        let parallel = pair_sizes
            .get(&pair_key(&rel.from, &rel.to))
            .copied()
            .unwrap_or(0)
            > 1;
        let rel_label = decode_html_entities(&rel.label);
        let routed =
            (layout.options.routes == Routes::Path || parallel || self_loop) && route.len() > 2;
        let endpoints = (
            shape_bounds(&ops, &layout.id("en", &rel.from)),
            shape_bounds(&ops, &layout.id("en", &rel.to)),
        );
        let endpoint_bounds: Vec<_> = if routed {
            Vec::new()
        } else {
            [endpoints.0, endpoints.1].into_iter().flatten().collect()
        };
        let actual_route = match (routed, endpoints) {
            (false, (Some(a), Some(b))) => bound_route(a, b),
            _ => board_route(&route, layout),
        };
        if routed {
            if !rel_label.is_empty() {
                warnings.push(standalone_label_warning(
                    "relationship",
                    &rel.id,
                    if self_loop {
                        StandaloneReason::SelfLoop
                    } else if parallel {
                        StandaloneReason::Parallel
                    } else {
                        StandaloneReason::PathMode
                    },
                ));
            } else if self_loop {
                warnings.push(format!(
                    "relationship {} is a self-loop; drawn as path",
                    rel.id
                ));
            }
            ops.push(path(
                layout.id("r", &rel.id),
                route.iter().map(|p| layout.at(*p)).collect(),
                dash,
                None,
            ));
            if !rel_label.is_empty() {
                ops.push(route_label(
                    layout.id("et", &rel.id),
                    &rel_label,
                    &actual_route,
                    rel.label_at.map(|p| board_point(p, layout)),
                    None,
                    &[],
                    &endpoint_bounds,
                ));
            }
        } else {
            ops.push(Op::Connect(Connect {
                op: Verb::Connect,
                id: layout.id("e", &rel.id),
                from: Endpoint::Shape(layout.id("en", &rel.from)),
                to: Endpoint::Shape(layout.id("en", &rel.to)),
                text: (!rel_label.is_empty()).then_some(rel_label),
                dash,
            }));
        }

        let from_card =
            decode_html_entities(cardinality_label(&rel.from_card, &rel.id, &mut warnings));
        let to_card = decode_html_entities(cardinality_label(&rel.to_card, &rel.id, &mut warnings));
        if actual_route.len() >= 2 {
            if !from_card.is_empty() {
                ops.push(route_label(
                    layout.id("cs", &rel.id),
                    &from_card,
                    &actual_route,
                    None,
                    Some(true),
                    &ops[relation_start..],
                    &endpoint_bounds,
                ));
            }
            if !to_card.is_empty() {
                ops.push(route_label(
                    layout.id("ce", &rel.id),
                    &to_card,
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
