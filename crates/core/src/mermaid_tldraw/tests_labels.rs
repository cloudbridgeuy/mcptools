use super::*;
use serde_json::{json, Value};

fn options(routes: Routes) -> Options {
    Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes,
    }
}

fn plan_for(value: Value, routes: Routes) -> Plan {
    let geometry: Geometry = serde_json::from_value(value).expect("geometry");
    plan(&geometry, &options(routes))
}

fn follows_arrow(plan: &Plan, edge: &str) -> bool {
    let subject = format!("shape:t-e-{edge}");
    plan.attach_ops.iter().any(|op| op.subject == subject)
}

fn standalone_label(plan: &Plan, edge: &str) -> bool {
    let id = format!("t-et-{edge}");
    plan.ops.iter().any(|op| op.id() == id)
}

fn edge_warnings<'a>(plan: &'a Plan, edge: &str) -> Vec<&'a String> {
    let needle = format!("edge {edge} ");
    plan.warnings
        .iter()
        .filter(|warning| warning.contains(&needle))
        .collect()
}

fn assert_follows_or_warns_once(plan: &Plan, edge: &str) {
    if follows_arrow(plan, edge) {
        assert!(!standalone_label(plan, edge), "{edge} labelled twice");
        return;
    }
    assert!(standalone_label(plan, edge), "{edge} lost its label");
    let warnings = edge_warnings(plan, edge);
    assert_eq!(
        warnings.len(),
        1,
        "{edge} needs one warning, got {warnings:?}"
    );
    assert!(
        warnings[0].contains("will not follow"),
        "warning must say the label stays behind: {}",
        warnings[0]
    );
}

fn nodes() -> Value {
    json!([
        {"id":"A","text":"A","shape":"square","x":0,"y":0,"w":100,"h":60},
        {"id":"B","text":"B","shape":"square","x":400,"y":0,"w":100,"h":60}
    ])
}

#[test]
fn parallel_pair_labels_follow_or_warn_once_per_edge() {
    let value = json!({
        "kind":"flowchart","nodes":nodes(),"groups":[],
        "edges":[
            {"id":"up","from":"A","to":"B","label":"first","stroke":"normal","type":"arrow_point","points":[{"x":100,"y":20},{"x":250,"y":0},{"x":400,"y":20}]},
            {"id":"down","from":"A","to":"B","label":"second","stroke":"normal","type":"arrow_point","points":[{"x":100,"y":40},{"x":250,"y":60},{"x":400,"y":40}]}
        ]
    });
    for routes in [Routes::Bound, Routes::Path] {
        let plan = plan_for(value.clone(), routes);
        assert_follows_or_warns_once(&plan, "up");
        assert_follows_or_warns_once(&plan, "down");
    }
}

#[test]
fn self_loop_label_follows_or_warns_once() {
    let value = json!({
        "kind":"flowchart","nodes":nodes(),"groups":[],
        "edges":[
            {"id":"loop","from":"A","to":"A","label":"retry","stroke":"normal","type":"arrow_point","points":[{"x":100,"y":20},{"x":140,"y":20},{"x":140,"y":40},{"x":100,"y":40}]}
        ]
    });
    for routes in [Routes::Bound, Routes::Path] {
        let plan = plan_for(value.clone(), routes);
        assert_follows_or_warns_once(&plan, "loop");
    }
}

#[test]
fn crowded_edge_label_follows_or_warns_once() {
    let value = json!({
        "kind":"flowchart",
        "nodes":[
            {"id":"A","text":"A","shape":"square","x":0,"y":0,"w":100,"h":60},
            {"id":"B","text":"B","shape":"square","x":120,"y":0,"w":100,"h":60}
        ],
        "groups":[],
        "edges":[
            {"id":"tight","from":"A","to":"B","label":"a very long label for a short arrow","stroke":"normal","type":"arrow_point","points":[{"x":100,"y":30},{"x":120,"y":30}]}
        ]
    });
    let plan = plan_for(value, Routes::Bound);
    assert_follows_or_warns_once(&plan, "tight");
}

#[test]
fn edge_label_that_fits_attaches_without_warning() {
    let value = json!({
        "kind":"flowchart","nodes":nodes(),"groups":[],
        "edges":[
            {"id":"roomy","from":"A","to":"B","label":"ok","stroke":"normal","type":"arrow_point","points":[{"x":100,"y":30},{"x":400,"y":30}]}
        ]
    });
    let plan = plan_for(value, Routes::Bound);
    assert!(follows_arrow(&plan, "roomy"));
    assert!(edge_warnings(&plan, "roomy").is_empty());
}
