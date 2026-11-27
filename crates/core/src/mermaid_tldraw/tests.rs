use super::*;
use serde_json::{json, Value};

const FLOW25: &str = include_str!("fixtures/flow25.json");
const SEQ: &str = include_str!("fixtures/seq.json");
const STATE: &str = include_str!("fixtures/state.json");
const CLASS: &str = include_str!("fixtures/class.json");
const ER: &str = include_str!("fixtures/er.json");
const FLOW25_BOUND: &str = include_str!("fixtures/flow25-bound.golden.json");
const FLOW25_PATH: &str = include_str!("fixtures/flow25-path.golden.json");
const SEQ_BOUND: &str = include_str!("fixtures/seq-bound.golden.json");
const STATE_BOUND: &str = include_str!("fixtures/state-bound.golden.json");
const CLASS_BOUND: &str = include_str!("fixtures/class-bound.golden.json");
const ER_BOUND: &str = include_str!("fixtures/er-bound.golden.json");

fn geometry(raw: &str) -> Geometry {
    serde_json::from_str(raw).expect("fixture geometry")
}

fn options(routes: Routes) -> Options {
    Options {
        prefix: "t".into(),
        scale: 1.5,
        origin: Point { x: 100.0, y: 50.0 },
        routes,
    }
}

fn ops_json(plan: &Plan) -> Vec<Value> {
    plan.ops
        .iter()
        .map(|op| serde_json::to_value(op).expect("op json"))
        .collect()
}

fn golden(raw: &str) -> (Vec<Value>, Vec<String>) {
    let value: Value = serde_json::from_str(raw).expect("golden json");
    let ops = value["ops"].as_array().expect("golden ops").clone();
    let warnings = value["warnings"]
        .as_array()
        .expect("golden warnings")
        .iter()
        .map(|w| w.as_str().expect("warning text").to_string())
        .collect();
    (ops, warnings)
}

fn assert_golden(plan: &Plan, raw: &str) {
    let (ops, warnings) = golden(raw);
    let actual = ops_json(plan);
    assert_eq!(actual.len(), ops.len(), "op count");
    for (index, (actual, expected)) in actual.iter().zip(&ops).enumerate() {
        assert_eq!(actual, expected, "op {index}");
    }
    assert_eq!(plan.warnings, warnings);
}

fn by_id<'a>(ops: &'a [Value], id: &str) -> &'a Value {
    ops.iter()
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("missing op {id}"))
}

#[test]
fn flow25_bound_matches_golden_ops() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Bound));
    assert_golden(&plan, FLOW25_BOUND);
}

#[test]
fn flow25_path_matches_golden_ops() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Path));
    assert_golden(&plan, FLOW25_PATH);
}

#[test]
fn sequence_matches_golden_ops() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    assert_golden(&plan, SEQ_BOUND);
}

#[test]
fn parallel_bound_edges_are_routed_so_both_labels_survive() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let first = by_id(&ops, "t-et-L_kind_render_0");
    let second = by_id(&ops, "t-et-L_kind_render_2");
    assert_eq!(first["text"], "flowchart");
    assert_eq!(second["text"], "sequence");
    assert_ne!(first["at"], second["at"]);
    assert_eq!(by_id(&ops, "t-r-L_kind_render_0")["op"], "path");
    assert_eq!(by_id(&ops, "t-r-L_kind_render_2")["op"], "path");
}

#[test]
fn antiparallel_bound_edges_are_routed_with_one_label() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Bound));
    let ops = ops_json(&plan);
    assert_eq!(by_id(&ops, "t-et-L_board_ask_0")["text"], "no");
    assert!(ops.iter().all(|op| op["id"] != "t-et-L_ask_board_0"));
    assert_eq!(by_id(&ops, "t-r-L_ask_board_0")["dash"], "dashed");
}

#[test]
fn single_bound_edge_stays_bound_between_shapes() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let edge = by_id(&ops, "t-e-L_start_auth_0");
    assert_eq!(edge["from"], "t-n-start");
    assert_eq!(edge["to"], "t-n-auth");
}

#[test]
fn only_geos_tldraw_accepts_are_emitted() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Path));
    let accepted = ["rectangle", "ellipse", "diamond", "hexagon", "cloud"];
    for op in ops_json(&plan) {
        if let Some(geo) = op.get("geo") {
            assert!(accepted.contains(&geo.as_str().expect("geo name")), "{geo}");
        }
        assert!(op.get("bend").is_none() && op.get("labelPosition").is_none());
    }
}

#[test]
fn sequence_message_labels_are_standalone_labels_above_their_arrows() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    let ops = ops_json(&plan);
    for index in [0, 1, 3, 4, 5, 6, 7, 8, 9] {
        let arrow = by_id(&ops, &format!("t-m-i{index}"));
        let label = by_id(&ops, &format!("t-mt-i{index}"));
        assert!(arrow.get("text").is_none(), "arrow i{index} carries text");
        let arrow_y = arrow["from"]["point"]["y"].as_i64().expect("arrow y");
        let label_y = label["at"]["y"].as_i64().expect("label y");
        assert!(label_y < arrow_y, "label i{index} sits above arrow");
    }
}

#[test]
fn sequence_loop_frame_messages_keep_labels_above_frame_fill() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let frame = ops
        .iter()
        .position(|op| op["id"] == "t-f-f0")
        .expect("frame");
    for id in ["t-mt-i5", "t-mt-i6"] {
        let position = ops.iter().position(|op| op["id"] == id).expect("label");
        assert!(position > frame);
        assert!(
            ["get_cluster_screenshot", "image"].contains(&ops[position]["text"].as_str().unwrap())
        );
    }
}

#[test]
fn sequence_self_message_is_a_three_leg_loop_with_arrow() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let path = by_id(&ops, "t-m-i2");
    assert_eq!(path["points"].as_array().unwrap().len(), 3);
    let arrow = by_id(&ops, "t-ma-i2");
    assert_eq!(arrow["from"]["point"]["y"], arrow["to"]["point"]["y"]);
    assert_eq!(by_id(&ops, "t-mt-i2")["text"], "render in Chrome");
}

#[test]
fn sequence_lifelines_skip_activation_bars() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let bar = by_id(&ops, "t-a-0");
    let bar_top = bar["at"]["y"].as_i64().unwrap();
    let bar_bottom = bar_top + bar["h"].as_i64().unwrap();
    for op in ops
        .iter()
        .filter(|op| op["id"].as_str().unwrap().starts_with("t-l-G-"))
    {
        let points = op["points"].as_array().unwrap();
        let (from, to) = (
            points[0]["y"].as_i64().unwrap(),
            points[1]["y"].as_i64().unwrap(),
        );
        assert!(to <= bar_top || from >= bar_bottom, "{op}");
    }
}

#[test]
fn sequence_frame_title_clears_lifelines_and_activation_bars() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let title = by_id(&ops, "t-ft-f0");
    let x = title["at"]["x"].as_i64().unwrap();
    for id in ["t-a-0", "t-a-1"] {
        let bar = by_id(&ops, id);
        let left = bar["at"]["x"].as_i64().unwrap();
        let right = left + bar["w"].as_i64().unwrap();
        assert!(x >= right || x + 280 <= left, "title overlaps {id}");
    }
}

#[test]
fn shape_ids_cover_every_op_once() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Path));
    let ids: Vec<&str> = plan.ops.iter().map(Op::id).collect();
    assert_eq!(
        plan.shape_ids
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ids
    );
    let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn bounds_follow_origin_and_enclose_nodes() {
    let moved = plan(&geometry(FLOW25), &options(Routes::Bound));
    let mut at_zero = options(Routes::Bound);
    at_zero.origin = Point { x: 0.0, y: 0.0 };
    let base = plan(&geometry(FLOW25), &at_zero);
    assert_eq!(moved.bounds.x - base.bounds.x, 100);
    assert_eq!(moved.bounds.y - base.bounds.y, 50);
    assert_eq!(
        (moved.bounds.w, moved.bounds.h),
        (base.bounds.w, base.bounds.h)
    );
    assert!(moved.bounds.w > 0 && moved.bounds.h > 0);
}

#[test]
fn approximated_shapes_are_reported_as_warnings() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Bound));
    assert!(plan.warnings.iter().any(|w| w.contains("cylinder")));
}

#[test]
fn large_plans_warn_about_screenshots() {
    let mut nodes = Vec::new();
    for index in 0..210 {
        nodes.push(json!({"id": format!("n{index}"), "text": "x", "shape": "square", "x": index * 10, "y": 0, "w": 8, "h": 8}));
    }
    let big: Geometry = serde_json::from_value(
        json!({"kind": "flowchart", "nodes": nodes, "groups": [], "edges": []}),
    )
    .unwrap();
    let plan = plan(&big, &options(Routes::Bound));
    assert!(
        plan.warnings.iter().any(|w| w.contains("screenshot")),
        "{:?}",
        plan.warnings
    );
}

#[test]
fn extraction_gaps_become_warnings() {
    let value = json!({"kind": "flowchart", "missing": ["path#L_x_y_0"], "nodes": [], "groups": [], "edges": []});
    let geometry: Geometry = serde_json::from_value(value).unwrap();
    let plan = plan(&geometry, &options(Routes::Bound));
    assert!(plan.warnings.iter().any(|w| w.contains("path#L_x_y_0")));
}

#[test]
fn batches_split_at_the_limit_and_keep_order() {
    let plan = plan(&geometry(FLOW25), &options(Routes::Path));
    let chunks = batches(&plan.ops, 20);
    assert_eq!(chunks.len(), plan.ops.len().div_ceil(20));
    assert!(chunks.iter().all(|chunk| chunk.len() <= 20));
    let flat: Vec<&Op> = chunks.iter().flat_map(|chunk| chunk.iter()).collect();
    assert_eq!(flat, plan.ops.iter().collect::<Vec<_>>());
}

#[test]
fn batches_under_the_limit_stay_whole() {
    let plan = plan(&geometry(SEQ), &options(Routes::Bound));
    assert_eq!(batches(&plan.ops, DEFAULT_OP_LIMIT).len(), 1);
}

fn args(value: Value) -> Result<MermaidToTldrawArgs, serde_json::Error> {
    serde_json::from_value(value)
}

#[test]
fn validate_defaults_to_bound_and_a_source_derived_prefix() {
    let one =
        validate(args(json!({"boardId": "b", "source": "flowchart TD\nA-->B"})).unwrap()).unwrap();
    let two =
        validate(args(json!({"boardId": "b", "source": "flowchart TD\nA-->B"})).unwrap()).unwrap();
    let other =
        validate(args(json!({"boardId": "b", "source": "flowchart TD\nA-->C"})).unwrap()).unwrap();
    assert_eq!(one.options.routes, Routes::Bound);
    assert_eq!(one.options.scale, 1.0);
    assert_eq!(one.options.prefix, two.options.prefix);
    assert_ne!(one.options.prefix, other.options.prefix);
    assert!(!one.options.prefix.is_empty());
}

#[test]
fn validate_rejects_bad_input() {
    let bad = [
        json!({"boardId": "", "source": "x"}),
        json!({"boardId": "b", "source": "  "}),
        json!({"boardId": "b", "source": "x", "scale": 0}),
        json!({"boardId": "b", "source": "x", "scale": 50}),
        json!({"boardId": "b", "source": "x", "scale": -1}),
        json!({"boardId": "b", "source": "x", "prefix": "bad prefix"}),
        json!({"boardId": "b", "source": "x", "prefix": ""}),
        json!({"boardId": "b", "source": "x", "origin": {"x": 1e300, "y": 0}}),
    ];
    for value in bad {
        let parsed = args(value.clone()).unwrap();
        assert!(validate(parsed).is_err(), "{value}");
    }
}

#[test]
fn validate_rejects_unknown_fields_and_routes() {
    assert!(args(json!({"boardId": "b", "source": "x", "routes": "curved"})).is_err());
    assert!(args(json!({"boardId": "b", "source": "x", "extra": 1})).is_err());
}

#[test]
fn validate_accepts_origin_scale_routes_and_prefix() {
    let request = validate(
        args(json!({"boardId": "b", "source": "x", "origin": {"x": 10, "y": 20}, "scale": 1.5, "routes": "path", "prefix": "my-diagram"})).unwrap(),
    )
    .unwrap();
    assert_eq!(request.options.routes, Routes::Path);
    assert_eq!(request.options.scale, 1.5);
    assert_eq!(request.options.origin, Point { x: 10.0, y: 20.0 });
    assert_eq!(request.options.prefix, "my-diagram");
}

#[test]
fn state_matches_golden_ops() {
    let plan = plan(&geometry(STATE), &options(Routes::Bound));
    assert_golden(&plan, STATE_BOUND);
}

#[test]
fn class_matches_golden_ops() {
    let plan = plan(&geometry(CLASS), &options(Routes::Bound));
    assert_golden(&plan, CLASS_BOUND);
}

#[test]
fn er_matches_golden_ops() {
    let plan = plan(&geometry(ER), &options(Routes::Bound));
    assert_golden(&plan, ER_BOUND);
}

#[test]
fn state_covers_start_end_choice_fork_join_composite_and_note() {
    let plan = plan(&geometry(STATE), &options(Routes::Bound));
    let ops = ops_json(&plan);
    assert_eq!(by_id(&ops, "t-n-root_start")["geo"], "ellipse");
    assert_eq!(by_id(&ops, "t-n-root_end")["geo"], "ellipse");
    assert_eq!(by_id(&ops, "t-ne-root_end")["geo"], "ellipse");
    assert_eq!(by_id(&ops, "t-n-Check")["geo"], "diamond");
    assert_eq!(by_id(&ops, "t-n-Split")["geo"], "rectangle");
    assert_eq!(by_id(&ops, "t-n-Join")["geo"], "rectangle");
    assert_eq!(by_id(&ops, "t-g-Active")["dash"], "dashed");
    assert_eq!(by_id(&ops, "t-gt-Active")["text"], "Active");
    let note = by_id(&ops, "t-n-Idle----note-15");
    assert_eq!(note["color"], "yellow");
    assert!(note["text"].as_str().unwrap().contains("Accepts new jobs"));
    // Antiparallel Running <-> Paused transitions are routed so both labels survive
    assert_eq!(by_id(&ops, "t-et-edge7")["text"], "pause");
    assert_eq!(by_id(&ops, "t-et-edge8")["text"], "resume");
}

#[test]
fn class_renders_stacked_text_uml_relations_and_cardinalities() {
    let plan = plan(&geometry(CLASS), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let repo = by_id(&ops, "t-c-Repository")["text"].as_str().unwrap();
    assert!(repo.starts_with("«interface»\nRepository\n---\n"));
    let order = by_id(&ops, "t-c-Order")["text"].as_str().unwrap();
    assert!(order.contains("+string id") && order.contains("+submit() : bool"));
    // Inheritance points subclass -> superclass with standalone label
    let ext = by_id(&ops, "t-e-id_BaseRepo_SqlOrderRepo_1");
    assert_eq!(ext["from"], "t-c-SqlOrderRepo");
    assert_eq!(ext["to"], "t-c-BaseRepo");
    assert!(ext.get("text").is_none());
    assert_eq!(
        by_id(&ops, "t-et-id_BaseRepo_SqlOrderRepo_1")["text"],
        "«extends»"
    );
    // Realization is dashed and points implementor -> interface
    let impl_edge = by_id(&ops, "t-e-id_Repository_SqlOrderRepo_2");
    assert_eq!(impl_edge["from"], "t-c-SqlOrderRepo");
    assert_eq!(impl_edge["to"], "t-c-Repository");
    assert_eq!(impl_edge["dash"], "dashed");
    assert!(impl_edge.get("text").is_none());
    assert_eq!(
        by_id(&ops, "t-et-id_Repository_SqlOrderRepo_2")["text"],
        "«implements»"
    );
    // Composition and aggregation markers + cardinalities
    assert_eq!(
        by_id(&ops, "t-et-id_Order_LineItem_3")["text"],
        "«composition» contains"
    );
    assert_eq!(by_id(&ops, "t-cs-id_Order_LineItem_3")["text"], "1");
    assert_eq!(by_id(&ops, "t-ce-id_Order_LineItem_3")["text"], "1..*");
    assert_eq!(
        by_id(&ops, "t-et-id_LineItem_Money_4")["text"],
        "«aggregation» priced in"
    );
    assert_eq!(by_id(&ops, "t-cs-id_LineItem_Money_4")["text"], "0..*");
    assert_eq!(by_id(&ops, "t-ce-id_LineItem_Money_4")["text"], "1");
    // Plain undirected link draws as path without arrowhead
    assert_eq!(by_id(&ops, "t-r-id_Order_Money_7")["op"], "path");
    assert_eq!(by_id(&ops, "t-et-id_Order_Money_7")["text"], "currency");
}

#[test]
fn er_renders_entity_attributes_cardinalities_and_identifying_style() {
    let plan = plan(&geometry(ER), &options(Routes::Bound));
    let ops = ops_json(&plan);
    let customer = by_id(&ops, "t-en-entity-CUSTOMER-0")["text"]
        .as_str()
        .unwrap();
    assert!(customer.starts_with("Client Account\n---\n"));
    assert!(customer.contains("uuid id PK \"primary key\""));
    assert_eq!(by_id(&ops, "t-en-entity-INVOICE-5")["text"], "INVOICE");
    let places = by_id(&ops, "t-e-id_entity-CUSTOMER-0_entity-ORDER-1_0");
    assert!(places.get("dash").is_none());
    assert_eq!(places["text"], "places");
    assert_eq!(
        by_id(&ops, "t-cs-id_entity-CUSTOMER-0_entity-ORDER-1_0")["text"],
        "1"
    );
    assert_eq!(
        by_id(&ops, "t-ce-id_entity-CUSTOMER-0_entity-ORDER-1_0")["text"],
        "0..*"
    );
    let ships = by_id(&ops, "t-e-id_entity-CUSTOMER-0_entity-ADDRESS-4_3");
    assert_eq!(ships["dash"], "dashed");
    assert_eq!(
        by_id(&ops, "t-cs-id_entity-CUSTOMER-0_entity-ADDRESS-4_3")["text"],
        "0..*"
    );
    assert_eq!(
        by_id(&ops, "t-ce-id_entity-CUSTOMER-0_entity-ADDRESS-4_3")["text"],
        "0..1"
    );
}

#[test]
fn only_geos_tldraw_accepts_are_emitted_for_state_class_and_er() {
    let accepted = ["rectangle", "ellipse", "diamond", "hexagon", "cloud"];
    for raw in [STATE, CLASS, ER] {
        for routes in [Routes::Bound, Routes::Path] {
            let plan = plan(&geometry(raw), &options(routes));
            let ids: std::collections::BTreeSet<&str> = plan.ops.iter().map(Op::id).collect();
            assert_eq!(ids.len(), plan.ops.len(), "unique op ids");
            for op in ops_json(&plan) {
                if let Some(geo) = op.get("geo") {
                    assert!(accepted.contains(&geo.as_str().expect("geo name")), "{geo}");
                }
                assert!(op.get("bend").is_none() && op.get("labelPosition").is_none());
            }
        }
    }
}

#[test]
fn multiline_boxes_warn_when_tldraw_may_grow_shape() {
    let compact = Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes: Routes::Bound,
    };
    for raw in [STATE, CLASS, ER] {
        let plan = plan(&geometry(raw), &compact);
        assert!(
            plan.warnings.iter().any(|w| w.contains("tldraw may grow")),
            "expected multi-line grow warning, got {:?}",
            plan.warnings
        );
    }
}

#[test]
fn unknown_subfeatures_skip_with_warning_never_panic() {
    let state_unknown: Geometry = serde_json::from_value(json!({
        "kind": "state",
        "missing": ["path#edge99"],
        "skipped": ["state concurrency divider"],
        "nodes": [
            {"id": "A", "kind": "state", "text": "A", "x": 0, "y": 0, "w": 80, "h": 40},
            {"id": "X", "kind": "historyStar", "text": "H*", "x": 100, "y": 0, "w": 20, "h": 20}
        ],
        "groups": [],
        "edges": [
            {"id": "e1", "from": "A", "to": "X", "label": "go", "note": false, "points": [{"x": 80, "y": 20}, {"x": 100, "y": 20}], "labelAt": null}
        ]
    }))
    .unwrap();
    let sp = plan(&state_unknown, &options(Routes::Bound));
    assert!(sp.warnings.iter().any(|w| w.contains("path#edge99")));
    assert!(sp
        .warnings
        .iter()
        .any(|w| w.contains("concurrency divider")));
    assert!(sp.warnings.iter().any(|w| w.contains("historyStar")));
    assert!(sp.warnings.iter().any(|w| w.contains("e1")));

    let class_unknown: Geometry = serde_json::from_value(json!({
        "kind": "class",
        "missing": [],
        "skipped": ["class node shape genericBox"],
        "classes": [
            {"id": "A", "name": "A", "annotations": [], "attributes": [], "methods": [], "x": 0, "y": 0, "w": 100, "h": 60},
            {"id": "B", "name": "B", "annotations": [], "attributes": [], "methods": [], "x": 200, "y": 0, "w": 100, "h": 60}
        ],
        "notes": [],
        "namespaces": [],
        "relations": [
            {"id": "r1", "from": "A", "to": "B", "label": "uses", "startArrow": "none", "endArrow": "mystery", "startCard": "", "endCard": "", "dashed": false, "note": false, "points": [{"x": 100, "y": 30}, {"x": 200, "y": 30}], "labelAt": null, "startCardAt": null, "endCardAt": null}
        ]
    }))
    .unwrap();
    let cp = plan(&class_unknown, &options(Routes::Bound));
    assert!(cp.warnings.iter().any(|w| w.contains("genericBox")));
    assert!(cp.warnings.iter().any(|w| w.contains("mystery")));

    let er_unknown: Geometry = serde_json::from_value(json!({
        "kind": "er",
        "missing": [],
        "skipped": ["er node shape unknownGroup"],
        "entities": [
            {"id": "E1", "name": "E1", "alias": "", "attributes": [], "x": 0, "y": 0, "w": 100, "h": 60},
            {"id": "E2", "name": "E2", "alias": "", "attributes": [], "x": 200, "y": 0, "w": 100, "h": 60}
        ],
        "relationships": [
            {"id": "rel1", "from": "E1", "to": "E2", "label": "links", "fromCard": "weird_card", "toCard": "only_one", "identifying": true, "points": [{"x": 100, "y": 30}, {"x": 200, "y": 30}], "labelAt": null}
        ]
    }))
    .unwrap();
    let ep = plan(&er_unknown, &options(Routes::Bound));
    assert!(ep.warnings.iter().any(|w| w.contains("unknownGroup")));
    assert!(ep.warnings.iter().any(|w| w.contains("weird_card")));
}
