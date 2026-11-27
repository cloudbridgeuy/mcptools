use std::collections::{HashMap, HashSet};

use super::shaping::{clean_route, longest_segment_midpoint};
use super::{
    centered_label, dashed_if, decode_html_entities, endpoint_card_center, pair_key, path, Connect,
    Endpoint, ErEntity, ErGeometry, Geo, Layout, Op, Routes, Verb,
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
        let route = clean_route(&rel.points);
        let dash = dashed_if(!rel.identifying);
        let self_loop = rel.from == rel.to;
        let parallel = pair_sizes
            .get(&pair_key(&rel.from, &rel.to))
            .copied()
            .unwrap_or(0)
            > 1;
        let rel_label = decode_html_entities(&rel.label);
        if (layout.options.routes == Routes::Path || parallel || self_loop) && route.len() > 2 {
            if self_loop {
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
                let center = rel
                    .label_at
                    .unwrap_or_else(|| longest_segment_midpoint(&route));
                ops.push(centered_label(
                    layout.id("et", &rel.id),
                    &rel_label,
                    center,
                    layout,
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
        if !from_card.is_empty() && route.len() >= 2 {
            ops.push(centered_label(
                layout.id("cs", &rel.id),
                &from_card,
                endpoint_card_center(&route, true),
                layout,
            ));
        }
        if !to_card.is_empty() && route.len() >= 2 {
            ops.push(centered_label(
                layout.id("ce", &rel.id),
                &to_card,
                endpoint_card_center(&route, false),
                layout,
            ));
        }
    }

    (ops, warnings)
}
