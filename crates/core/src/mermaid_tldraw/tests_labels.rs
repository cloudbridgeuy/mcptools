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

fn state_nodes() -> Value {
    json!([
        {"id":"A","kind":"state","text":"A","x":0,"y":0,"w":100,"h":60},
        {"id":"B","kind":"state","text":"B","x":400,"y":0,"w":100,"h":60}
    ])
}

fn state_edge(id: &str, from: &str, to: &str, label: &str, points: Value) -> Value {
    json!({"id":id,"from":from,"to":to,"label":label,"note":false,"points":points,"labelAt":null})
}

fn state_plan(edges: Vec<Value>, routes: Routes) -> Plan {
    plan_for(
        json!({"kind":"state","missing":[],"skipped":[],"nodes":state_nodes(),"groups":[],"edges":edges}),
        routes,
    )
}

fn assert_state_standalone_warns_once(plan: &Plan, edge: &str, reason: &str) {
    assert!(standalone_label(plan, edge), "{edge} lost its label");
    let warnings = edge_warnings(plan, edge);
    assert_eq!(warnings.len(), 1, "{edge} needs one warning: {warnings:?}");
    assert!(
        warnings[0].contains("will not follow box drags"),
        "{}",
        warnings[0]
    );
    assert!(warnings[0].contains(reason), "{}", warnings[0]);
}

#[test]
fn state_self_loop_label_warns_once() {
    let plan = state_plan(
        vec![state_edge(
            "loop",
            "A",
            "A",
            "retry",
            json!([{"x":100,"y":20},{"x":140,"y":20},{"x":140,"y":40},{"x":100,"y":40}]),
        )],
        Routes::Bound,
    );
    assert_state_standalone_warns_once(&plan, "loop", "self-loop");
}

#[test]
fn state_parallel_labels_warn_once_each() {
    let plan = state_plan(
        vec![
            state_edge(
                "up",
                "A",
                "B",
                "first",
                json!([{"x":100,"y":20},{"x":250,"y":0},{"x":400,"y":20}]),
            ),
            state_edge(
                "down",
                "B",
                "A",
                "second",
                json!([{"x":400,"y":40},{"x":250,"y":60},{"x":100,"y":40}]),
            ),
        ],
        Routes::Bound,
    );
    assert_state_standalone_warns_once(&plan, "up", "parallel");
    assert_state_standalone_warns_once(&plan, "down", "parallel");
}

#[test]
fn state_path_mode_label_warns_once() {
    let plan = state_plan(
        vec![state_edge(
            "solo",
            "A",
            "B",
            "go",
            json!([{"x":100,"y":30},{"x":250,"y":10},{"x":400,"y":30}]),
        )],
        Routes::Path,
    );
    assert_state_standalone_warns_once(&plan, "solo", "routes=path");
}

#[test]
fn state_attached_label_does_not_warn() {
    let plan = state_plan(
        vec![state_edge(
            "solo",
            "A",
            "B",
            "go",
            json!([{"x":100,"y":30},{"x":250,"y":10},{"x":400,"y":30}]),
        )],
        Routes::Bound,
    );
    assert!(!standalone_label(&plan, "solo"));
    assert!(edge_warnings(&plan, "solo").is_empty());
}

#[test]
fn state_unlabelled_routed_edge_does_not_claim_standalone_label() {
    let plan = state_plan(
        vec![state_edge(
            "solo",
            "A",
            "B",
            "",
            json!([{"x":100,"y":30},{"x":250,"y":10},{"x":400,"y":30}]),
        )],
        Routes::Path,
    );
    assert!(edge_warnings(&plan, "solo")
        .iter()
        .all(|w| !w.contains("will not follow")));
}

fn er_plan(rels: Vec<Value>, routes: Routes) -> Plan {
    plan_for(
        json!({"kind":"er","missing":[],"skipped":[],
            "entities":[
                {"id":"A","name":"A","alias":"","attributes":[],"x":0,"y":0,"w":100,"h":60},
                {"id":"B","name":"B","alias":"","attributes":[],"x":400,"y":0,"w":100,"h":60}
            ],
            "relationships":rels}),
        routes,
    )
}

fn er_rel(id: &str, from: &str, to: &str, label: &str, points: Value) -> Value {
    json!({"id":id,"from":from,"to":to,"label":label,"fromCard":"only_one","toCard":"zero_or_more","identifying":true,"points":points,"labelAt":null})
}

fn rel_warnings<'a>(plan: &'a Plan, rel: &str) -> Vec<&'a String> {
    let needle = format!("relationship {rel} ");
    plan.warnings
        .iter()
        .filter(|w| w.contains(&needle))
        .collect()
}

fn assert_er_standalone_warns_once(plan: &Plan, rel: &str, reason: &str) {
    assert!(standalone_label(plan, rel), "{rel} lost its label");
    let warnings = rel_warnings(plan, rel);
    assert_eq!(warnings.len(), 1, "{rel} needs one warning: {warnings:?}");
    assert!(
        warnings[0].contains("will not follow box drags"),
        "{}",
        warnings[0]
    );
    assert!(warnings[0].contains(reason), "{}", warnings[0]);
}

#[test]
fn er_self_loop_label_warns_once() {
    let plan = er_plan(
        vec![er_rel(
            "loop",
            "A",
            "A",
            "manages",
            json!([{"x":100,"y":20},{"x":140,"y":20},{"x":140,"y":40},{"x":100,"y":40}]),
        )],
        Routes::Bound,
    );
    assert_er_standalone_warns_once(&plan, "loop", "self-loop");
}

#[test]
fn er_parallel_labels_warn_once_each() {
    let plan = er_plan(
        vec![
            er_rel(
                "up",
                "A",
                "B",
                "first",
                json!([{"x":100,"y":20},{"x":250,"y":0},{"x":400,"y":20}]),
            ),
            er_rel(
                "down",
                "A",
                "B",
                "second",
                json!([{"x":100,"y":40},{"x":250,"y":60},{"x":400,"y":40}]),
            ),
        ],
        Routes::Bound,
    );
    assert_er_standalone_warns_once(&plan, "up", "parallel");
    assert_er_standalone_warns_once(&plan, "down", "parallel");
}

#[test]
fn er_path_mode_label_warns_once() {
    let plan = er_plan(
        vec![er_rel(
            "solo",
            "A",
            "B",
            "has",
            json!([{"x":100,"y":30},{"x":250,"y":10},{"x":400,"y":30}]),
        )],
        Routes::Path,
    );
    assert_er_standalone_warns_once(&plan, "solo", "routes=path");
}

#[test]
fn er_attached_label_does_not_warn() {
    let plan = er_plan(
        vec![er_rel(
            "solo",
            "A",
            "B",
            "has",
            json!([{"x":100,"y":30},{"x":250,"y":10},{"x":400,"y":30}]),
        )],
        Routes::Bound,
    );
    assert!(!standalone_label(&plan, "solo"));
    assert!(rel_warnings(&plan, "solo").is_empty());
}
