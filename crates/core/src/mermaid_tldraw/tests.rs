use super::*;
use serde_json::{json, Value};

const FLOW25: &str = include_str!("fixtures/flow25.json");
const SEQ: &str = include_str!("fixtures/seq.json");
const STATE: &str = include_str!("fixtures/state.json");
const CLASS: &str = include_str!("fixtures/class.json");
const CLASS_GENERICS: &str = include_str!("fixtures/class-generics.json");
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
        .chain(
            plan.attach_ops
                .iter()
                .map(|op| serde_json::to_value(op).expect("attachment op json")),
        )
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
    let state = plan(&geometry(STATE), &compact);
    assert!(state.warnings.iter().any(|w| w.contains("tldraw may grow")));
    for id in ["class", "er"] {
        let mut warnings = Vec::new();
        check_multiline_growth(id, "title\n---\nattribute", 100, 30, &mut warnings);
        assert!(warnings.iter().any(|w| w.contains("tldraw may grow")));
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

#[test]
fn class_generics_decodes_entities_and_widens_narrow_boxes() {
    let compact = Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes: Routes::Bound,
    };
    let plan = plan(&geometry(CLASS_GENERICS), &compact);
    let ops = ops_json(&plan);

    for op in &ops {
        if let Some(text) = op.get("text").and_then(Value::as_str) {
            for entity in ["&lt;", "&gt;", "&amp;", "&quot;", "&#"] {
                assert!(
                    !text.contains(entity),
                    "undecoded entity '{entity}' in {}: {text}",
                    op["id"]
                );
            }
        }
    }

    let config_text = by_id(&ops, "t-c-Config")["text"].as_str().unwrap();
    assert!(
        config_text.contains("+Option<String> command"),
        "{config_text}"
    );
    assert!(
        config_text.contains("+Option<u64> timeout_secs"),
        "{config_text}"
    );
    assert!(config_text.contains("+Vec<T> items"), "{config_text}");
    assert!(
        config_text.contains("+request_timeout_secs() : Option<u64>"),
        "{config_text}"
    );

    for id in ["t-c-Config", "t-c-StartupFailure", "t-c-Transport"] {
        let shape = by_id(&ops, id);
        let text = shape["text"].as_str().unwrap();
        let w = shape["w"].as_i64().unwrap();
        let longest_word = text
            .split_whitespace()
            .map(|word| word.chars().count())
            .max()
            .unwrap_or(0);
        let required = (longest_word as f64 * CHAR_WIDTH + BOX_PADDING_X).ceil() as i64;
        assert!(
            w >= required,
            "{id} width {w} is narrower than longest word ({longest_word} chars -> min {required}px)"
        );
    }

    assert!(
        !plan.warnings.iter().any(|w| w.contains("overlap")),
        "unexpected overlap warning: {:?}",
        plan.warnings
    );
}

#[test]
fn class_state_and_er_decode_html_entities_in_all_labels() {
    let compact = Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes: Routes::Bound,
    };

    let class_geo: Geometry = serde_json::from_value(json!({
        "kind": "class",
        "missing": [],
        "skipped": [],
        "classes": [
            {
                "id": "Box",
                "name": "Box&lt;T&gt;",
                "annotations": ["generic &amp; &#39;a"],
                "attributes": ["+Option&lt;String&gt; val", "+&quot;raw&quot; &amp;lt;tag&#x3E;"],
                "methods": ["+get() : Vec&lt;T&gt;"],
                "x": 0, "y": 0, "w": 300, "h": 160
            },
            {
                "id": "Item",
                "name": "Item",
                "annotations": [],
                "attributes": [],
                "methods": [],
                "x": 400, "y": 0, "w": 160, "h": 80
            }
        ],
        "notes": [
            {"id": "n0", "text": "A &lt; B &amp; &#x27;ok&#39;", "x": 0, "y": 240, "w": 240, "h": 50}
        ],
        "namespaces": [
            {"id": "ns0", "title": "core &amp; types", "x": -20, "y": -20, "w": 620, "h": 340}
        ],
        "relations": [
            {
                "id": "r1", "from": "Box", "to": "Item",
                "label": "holds &lt;T&gt; &amp; more",
                "startArrow": "none", "endArrow": "dependency",
                "startCard": "&#60;1", "endCard": "0..*",
                "dashed": false, "note": false,
                "points": [{"x": 300, "y": 40}, {"x": 400, "y": 40}],
                "labelAt": null, "startCardAt": null, "endCardAt": null
            }
        ]
    }))
    .unwrap();
    let cp = plan(&class_geo, &compact);
    let cops = ops_json(&cp);
    let box_text = by_id(&cops, "t-c-Box")["text"].as_str().unwrap();
    assert!(box_text.contains("«generic & 'a»"), "{box_text}");
    assert!(box_text.contains("Box<T>"), "{box_text}");
    assert!(box_text.contains("+Option<String> val"), "{box_text}");
    assert!(box_text.contains("+\"raw\" &lt;tag>"), "{box_text}");
    assert!(box_text.contains("+get() : Vec<T>"), "{box_text}");
    assert_eq!(by_id(&cops, "t-note-n0")["text"], "A < B & 'ok'");
    assert_eq!(by_id(&cops, "t-gt-ns0")["text"], "core & types");
    assert_eq!(by_id(&cops, "t-et-r1")["text"], "holds <T> & more");
    assert_eq!(by_id(&cops, "t-cs-r1")["text"], "<1");

    let state_geo: Geometry = serde_json::from_value(json!({
        "kind": "state",
        "missing": [],
        "skipped": [],
        "nodes": [
            {"id": "S1", "kind": "state", "text": "x &lt; 10 &amp; y &gt; 0", "x": 0, "y": 0, "w": 220, "h": 60},
            {"id": "S2", "kind": "state", "text": "Done", "x": 320, "y": 0, "w": 120, "h": 60},
            {"id": "N1", "kind": "note", "text": "&quot;check&quot; &#39;ok&#x27;", "x": 0, "y": 120, "w": 200, "h": 50}
        ],
        "groups": [
            {"id": "G1", "title": "Group &amp; Co", "x": -10, "y": -10, "w": 500, "h": 200}
        ],
        "edges": [
            {"id": "e1", "from": "S1", "to": "S2", "label": "a &lt; b &amp; c", "note": false, "points": [{"x": 220, "y": 30}, {"x": 320, "y": 30}], "labelAt": null}
        ]
    }))
    .unwrap();
    let sp = plan(&state_geo, &compact);
    let sops = ops_json(&sp);
    assert_eq!(by_id(&sops, "t-n-S1")["text"], "x < 10 & y > 0");
    assert_eq!(by_id(&sops, "t-n-N1")["text"], "\"check\" 'ok'");
    assert_eq!(by_id(&sops, "t-gt-G1")["text"], "Group & Co");
    assert_eq!(by_id(&sops, "t-e-e1")["text"], "a < b & c");

    let er_geo: Geometry = serde_json::from_value(json!({
        "kind": "er",
        "missing": [],
        "skipped": [],
        "entities": [
            {
                "id": "E1",
                "name": "USER",
                "alias": "User &amp; Admin",
                "attributes": [
                    {"type": "Vec&lt;u8&gt;", "name": "data", "keys": ["PK"], "comment": "len &gt; 0 &amp; &#39;valid&#39;"}
                ],
                "x": 0, "y": 0, "w": 300, "h": 120
            },
            {
                "id": "E2",
                "name": "LOG&lt;v1&gt;",
                "alias": "",
                "attributes": [],
                "x": 400, "y": 0, "w": 160, "h": 80
            }
        ],
        "relationships": [
            {
                "id": "rel1", "from": "E1", "to": "E2",
                "label": "writes &amp; reads",
                "fromCard": "only_one", "toCard": "zero_or_more",
                "identifying": true,
                "points": [{"x": 300, "y": 40}, {"x": 400, "y": 40}],
                "labelAt": null
            }
        ]
    }))
    .unwrap();
    let ep = plan(&er_geo, &compact);
    let eops = ops_json(&ep);
    let e1_text = by_id(&eops, "t-en-E1")["text"].as_str().unwrap();
    assert!(e1_text.starts_with("User & Admin\n---\n"), "{e1_text}");
    assert!(
        e1_text.contains("Vec<u8> data PK \"len > 0 & 'valid'\""),
        "{e1_text}"
    );
    assert_eq!(by_id(&eops, "t-en-E2")["text"], "LOG<v1>");
    assert_eq!(by_id(&eops, "t-e-rel1")["text"], "writes & reads");
}

#[test]
fn widening_narrow_boxes_warns_when_overlapping_neighbour() {
    let compact = Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes: Routes::Bound,
    };
    let crowded: Geometry = serde_json::from_value(json!({
        "kind": "class",
        "missing": [],
        "skipped": [],
        "classes": [
            {
                "id": "StartupFailure",
                "name": "StartupFailure",
                "annotations": ["enumeration"],
                "attributes": ["Connect"],
                "methods": [],
                "x": 0, "y": 0, "w": 100, "h": 140
            },
            {
                "id": "Transport",
                "name": "Transport",
                "annotations": ["enumeration"],
                "attributes": ["Stdio"],
                "methods": [],
                "x": 120, "y": 0, "w": 100, "h": 140
            }
        ],
        "notes": [],
        "namespaces": [],
        "relations": []
    }))
    .unwrap();
    let plan = plan(&crowded, &compact);
    let ops = ops_json(&plan);
    assert!(by_id(&ops, "t-c-StartupFailure")["w"].as_i64().unwrap() >= 187);
    assert!(by_id(&ops, "t-c-Transport")["w"].as_i64().unwrap() >= 177);
    assert!(
        plan.warnings.iter().any(|w| w.contains("overlap")
            && w.contains("t-c-StartupFailure")
            && w.contains("t-c-Transport")),
        "expected overlap warning, got {:?}",
        plan.warnings
    );
}

#[test]
fn decode_html_entities_handles_named_numeric_edge_cases_and_utf8() {
    assert_eq!(
        decode_html_entities("Option&lt;String&gt;"),
        "Option<String>"
    );
    assert_eq!(
        decode_html_entities("&quot;a&quot; &amp; &#39;b&#x27; &apos;c&apos;"),
        "\"a\" & 'b' 'c'"
    );
    assert_eq!(decode_html_entities("&#60;&#x3E;&#X3c;"), "<><");
    assert_eq!(decode_html_entities("&amp;lt;"), "&lt;");
    assert_eq!(decode_html_entities("a & b && &lt;c"), "a & b && <c");
    assert_eq!(
        decode_html_entities("&unknown; &#0; &#; &#x; &#99999999;"),
        "&unknown; &#0; &#; &#x; &#99999999;"
    );
    assert_eq!(decode_html_entities("&nbsp;&laquo;enum&raquo;"), " «enum»");
    assert_eq!(
        decode_html_entities("«&éééééééééééééé»"),
        "«&éééééééééééééé»"
    );
}

fn gateway_class_geometry() -> Geometry {
    serde_json::from_value(json!({
        "kind": "class", "missing": [], "skipped": [], "notes": [], "relations": [],
        "namespaces": [{"id": "config", "title": "config", "x": 0, "y": 0, "w": 220, "h": 200}],
        "classes": [{"id": "Upstream", "name": "Upstream", "annotations": [],
            "attributes": ["+String prefix", "+Option<String> command", "+Option<String> url", "+Option<String> auth", "+Vec<String> scopes", "+BTreeSet readOnly", "+BTreeSet spend", "+Option<u64> timeout_secs"],
            "methods": [], "x": 20, "y": 30, "w": 180, "h": 150}]
    })).expect("gateway geometry")
}

fn compact_options(routes: Routes) -> Options {
    Options {
        prefix: "t".into(),
        scale: 1.0,
        origin: Point { x: 0.0, y: 0.0 },
        routes,
    }
}

fn required_text_height(text: &str, width: i64) -> i64 {
    let chars = ((width - 40).max(11) / 11) as usize;
    let lines: usize = text
        .lines()
        .map(|line| line.chars().count().max(1).div_ceil(chars))
        .sum();
    lines as i64 * 24 + 32
}

#[test]
fn gateway_class_fits_all_wrapped_text_and_dividers() {
    let plan = plan(&gateway_class_geometry(), &compact_options(Routes::Bound));
    let shape = plan
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Shape(shape) if shape.id == "t-c-Upstream" => Some(shape),
            _ => None,
        })
        .expect("Upstream shape");
    let needed = required_text_height(shape.text.as_deref().expect("class text"), shape.w);
    assert!(
        shape.h >= needed,
        "class height {} < required {needed}",
        shape.h
    );
}

#[test]
fn gateway_namespace_contains_grown_class() {
    let plan = plan(&gateway_class_geometry(), &compact_options(Routes::Bound));
    let shape = |id: &str| {
        plan.ops
            .iter()
            .find_map(|op| match op {
                Op::Shape(shape) if shape.id == id => Some(shape),
                _ => None,
            })
            .expect("shape")
    };
    let class = shape("t-c-Upstream");
    let frame = shape("t-g-config");
    let needed =
        required_text_height(class.text.as_deref().expect("class text"), class.w).max(class.h);
    assert!(
        frame.at.x <= class.at.x
            && frame.at.y <= class.at.y
            && frame.at.x + frame.w >= class.at.x + class.w
            && frame.at.y + frame.h >= class.at.y + needed,
        "frame {frame:?} does not contain class at required height {needed}"
    );
}

fn label_clears_segment(label: &Label, a: Board, b: Board) -> bool {
    let left = label.at.x as f64;
    let top = label.at.y as f64;
    let right = left + label.text.chars().count() as f64 * 11.0;
    let bottom = top + 24.0;
    let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
    let dx = bx - ax;
    let dy = by - ay;
    let mut near: f64 = 0.0;
    let mut far: f64 = 1.0;
    for (p, q) in [
        (-dx, ax - left),
        (dx, right - ax),
        (-dy, ay - top),
        (dy, bottom - ay),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return true;
            }
        } else if p < 0.0 {
            near = near.max(q / p);
        } else {
            far = far.min(q / p);
        }
    }
    near > far
}

fn assert_label_clears_route(plan: &Plan, label_id: &str, segments: &[(Board, Board)]) {
    let label = plan
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Label(label) if label.id == label_id => Some(label),
            _ => None,
        })
        .expect("relation label");
    for &(a, b) in segments {
        assert!(
            label_clears_segment(label, a, b),
            "label {label_id} {label:?} intersects segment {a:?} to {b:?}"
        );
    }
}

fn routed_segments(plan: &Plan) -> Vec<(Board, Board)> {
    let path = plan
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Path(path) if path.id == "t-r-r" => Some(path),
            _ => None,
        })
        .expect("route");
    let mut segments: Vec<_> = path
        .points
        .windows(2)
        .map(|points| (points[0], points[1]))
        .collect();
    if let Some(Op::Connect(Connect {
        from: Endpoint::Point { point: a },
        to: Endpoint::Point { point: b },
        ..
    })) = plan.ops.iter().find(|op| op.id() == "t-e-r")
    {
        segments.push((*a, *b));
        let dx = (b.x - a.x) as f64;
        let dy = (b.y - a.y) as f64;
        let len = dx.hypot(dy);
        if len > 0.0 {
            let ux = dx / len;
            let uy = dy / len;
            for side in [-1.0, 1.0] {
                segments.push((
                    *b,
                    Board {
                        x: (b.x as f64 - 12.0 * ux + side * 8.0 * uy).round() as i64,
                        y: (b.y as f64 - 12.0 * uy - side * 8.0 * ux).round() as i64,
                    },
                ));
            }
        }
    }
    segments
}

#[test]
fn routed_class_labels_clear_path_and_arrow() {
    let geo: Geometry = serde_json::from_value(json!({
        "kind": "class", "classes": [
            {"id":"A", "name":"A", "x":0, "y":0, "w":80, "h":60},
            {"id":"B", "name":"B", "x":240, "y":100, "w":80, "h":60}],
        "notes": [], "namespaces": [], "relations": [{"id":"r", "from":"A", "to":"B", "label":"uses", "endArrow":"dependency", "endCard":"0..*", "points":[{"x":80,"y":30},{"x":200,"y":30},{"x":200,"y":130},{"x":240,"y":130}], "labelAt":{"x":140,"y":30}, "endCardAt":{"x":230,"y":130}}]
    })).expect("class geometry");
    let plan = plan(&geo, &compact_options(Routes::Path));
    let segments = routed_segments(&plan);
    assert_label_clears_route(&plan, "t-et-r", &segments);
    assert_label_clears_route(&plan, "t-ce-r", &segments);
}

#[test]
fn routed_er_labels_clear_path() {
    let geo: Geometry = serde_json::from_value(json!({
        "kind":"er", "entities":[{"id":"A","name":"A","x":0,"y":0,"w":80,"h":60},{"id":"B","name":"B","x":240,"y":100,"w":80,"h":60}],
        "relationships":[{"id":"r","from":"A","to":"B","label":"contains","fromCard":"zero_or_more","toCard":"only_one","points":[{"x":80,"y":30},{"x":200,"y":30},{"x":200,"y":130},{"x":240,"y":130}],"labelAt":{"x":140,"y":30}}]
    })).expect("ER geometry");
    let plan = plan(&geo, &compact_options(Routes::Path));
    let segments = routed_segments(&plan);
    for id in ["t-et-r", "t-cs-r", "t-ce-r"] {
        assert_label_clears_route(&plan, id, &segments);
    }
}

#[test]
fn routed_state_label_clears_path_and_arrow() {
    let geo: Geometry = serde_json::from_value(json!({
        "kind":"state", "groups":[], "nodes":[{"id":"A","kind":"state","text":"A","x":0,"y":0,"w":80,"h":60},{"id":"B","kind":"state","text":"B","x":240,"y":100,"w":80,"h":60}],
        "edges":[{"id":"r","from":"A","to":"B","label":"transition","points":[{"x":80,"y":30},{"x":200,"y":30},{"x":200,"y":130},{"x":240,"y":130}],"labelAt":{"x":140,"y":30}}]
    })).expect("state geometry");
    let plan = plan(&geo, &compact_options(Routes::Path));
    assert_label_clears_route(&plan, "t-et-r", &routed_segments(&plan));
}

#[test]
fn short_bound_composition_labels_do_not_overlap() {
    let geo: Geometry = serde_json::from_value(json!({
        "kind": "class", "classes": [
            {"id":"A", "name":"A", "x":0, "y":0, "w":80, "h":60},
            {"id":"B", "name":"B", "x":140, "y":0, "w":80, "h":60}],
        "notes": [], "namespaces": [], "relations": [{"id":"r", "from":"A", "to":"B", "label":"", "startArrow":"composition", "endCard":"0..*", "points":[{"x":80,"y":30},{"x":140,"y":30}]}]
    })).expect("class geometry");
    let plan = plan(&geo, &compact_options(Routes::Bound));
    let label = |id: &str| {
        plan.ops
            .iter()
            .find_map(|op| match op {
                Op::Label(label) if label.id == id => Some(label),
                _ => None,
            })
            .expect("relation label")
    };
    let composition = label("t-et-r");
    let card = label("t-ce-r");
    let width = |label: &Label| label.text.chars().count() as i64 * 11;
    assert!(
        composition.at.x + width(composition) <= card.at.x
            || card.at.x + width(card) <= composition.at.x
            || composition.at.y + 24 <= card.at.y
            || card.at.y + 24 <= composition.at.y,
        "composition {composition:?} overlaps cardinality {card:?}"
    );
    assert_label_clears_route(
        &plan,
        "t-ce-r",
        &[(Board { x: 40, y: 30 }, Board { x: 180, y: 30 })],
    );
}

#[test]
fn parallel_flow_labels_clear_both_routes_inside_frame() {
    let geometry: Geometry = serde_json::from_value(json!({
        "kind":"flowchart",
        "nodes":[{"id":"A","text":"Input","shape":"square","x":141,"y":663,"w":122,"h":68},{"id":"B","text":"Output","shape":"square","x":474,"y":663,"w":137,"h":68}],
        "groups":[{"id":"G","title":"Route inside a subgraph","x":110,"y":610,"w":532,"h":173}],
        "edges":[
            {"id":"upper","from":"A","to":"B","label":"Validate payload","stroke":"normal","type":"arrow_point","points":[{"x":263,"y":686},{"x":331,"y":676},{"x":366,"y":674},{"x":400,"y":676},{"x":469,"y":685}],"labelAt":{"x":366,"y":674}},
            {"id":"lower","from":"A","to":"B","label":"Retry","stroke":"dotted","type":"arrow_point","points":[{"x":263,"y":706},{"x":331,"y":716},{"x":366,"y":718},{"x":400,"y":717},{"x":469,"y":708}],"labelAt":{"x":366,"y":718}}
        ]
    })).unwrap();
    for routes in [Routes::Path, Routes::Bound] {
        let plan = plan(&geometry, &compact_options(routes));
        let mut segments = Vec::new();
        for id in ["upper", "lower"] {
            let path = plan
                .ops
                .iter()
                .find_map(|op| match op {
                    Op::Path(path) if path.id == format!("t-r-{id}") => Some(path),
                    _ => None,
                })
                .expect("route");
            segments.extend(path.points.windows(2).map(|p| (p[0], p[1])));
            let arrow = plan
                .ops
                .iter()
                .find_map(|op| match op {
                    Op::Connect(arrow) if arrow.id == format!("t-e-{id}") => Some(arrow),
                    _ => None,
                })
                .expect("arrow");
            let (Endpoint::Point { point: from }, Endpoint::Point { point: to }) =
                (&arrow.from, &arrow.to)
            else {
                panic!("routed arrow");
            };
            segments.push((*from, *to));
        }
        assert_label_clears_route(&plan, "t-et-upper", &segments);
        let label = plan
            .ops
            .iter()
            .find_map(|op| match op {
                Op::Label(label) if label.id == "t-et-upper" => Some(label),
                _ => None,
            })
            .expect("label");
        assert!(
            label.at.y >= 639 && label.at.y + 24 < 674,
            "label {label:?} is not beside the upper route"
        );
    }
}

#[test]
fn bound_flow_edge_label_is_attached_in_a_follow_up_batch() {
    let mut fixture: Value =
        serde_json::from_str(include_str!("fixtures/flow-entities.json")).unwrap();
    fixture["edges"][0]["label"] = json!("Continue");
    fixture["groups"][0]["title"] = json!("Group");
    let geometry: Geometry = serde_json::from_value(fixture).unwrap();
    let plan = plan(&geometry, &compact_options(Routes::Bound));
    let ops = ops_json(&plan);
    let arrow = by_id(&ops, "t-e-e");
    assert_eq!(arrow["from"], "t-n-A");
    assert_eq!(arrow["to"], "t-n-B");
    assert!(arrow.get("text").is_none());
    assert_eq!(plan.attach_ops.len(), 1);
    assert_eq!(
        serde_json::to_value(&plan.attach_ops[0]).unwrap(),
        json!({"op": "place", "subject": "shape:t-e-e", "text": "Continue"})
    );
    assert!(ops.iter().all(|op| op["id"] != "t-et-e"));
}

#[test]
fn bound_flow_midpoint_outside_frame_uses_standalone_label() {
    let mut fixture: Value =
        serde_json::from_str(include_str!("fixtures/flow-entities.json")).unwrap();
    fixture["edges"][0]["label"] = json!("Continue");
    fixture["groups"][0]["title"] = json!("Group");
    fixture["groups"][0]["y"] = json!(14);
    let geometry: Geometry = serde_json::from_value(fixture).unwrap();
    let plan = plan(&geometry, &compact_options(Routes::Bound));
    let ops = ops_json(&plan);
    assert!(plan.attach_ops.is_empty());
    assert!(by_id(&ops, "t-e-e").get("text").is_none());
    let label = by_id(&ops, "t-et-e");
    let frame = by_id(&ops, "t-g-G");
    assert_eq!(label["text"], "Continue");
    let top = label["at"]["y"].as_i64().unwrap();
    let frame_top = frame["at"]["y"].as_i64().unwrap();
    assert!(top >= frame_top && top + 24 <= frame_top + frame["h"].as_i64().unwrap());
    assert_label_clears_route(
        &plan,
        "t-et-e",
        &[(Board { x: 135, y: 20 }, Board { x: 286, y: 20 })],
    );
}

#[test]
fn flow_remote_hint_label_stays_inside_frame() {
    let mut remote: Value =
        serde_json::from_str(include_str!("fixtures/flow-entities.json")).unwrap();
    remote["edges"][0]["labelAt"] = json!({"x": 10000, "y": 60});
    let geometry: Geometry = serde_json::from_value(remote).unwrap();
    let plan = plan(&geometry, &compact_options(Routes::Path));
    let ops = ops_json(&plan);
    let label = by_id(&ops, "t-et-e");
    let frame = by_id(&ops, "t-g-G");
    let left = label["at"]["x"].as_i64().unwrap();
    let top = label["at"]["y"].as_i64().unwrap();
    let right = left + label["text"].as_str().unwrap().chars().count() as i64 * 11;
    let bottom = top + 24;
    let frame_left = frame["at"]["x"].as_i64().unwrap();
    let frame_top = frame["at"]["y"].as_i64().unwrap();
    assert!(
        left >= frame_left
            && top >= frame_top
            && right <= frame_left + frame["w"].as_i64().unwrap()
            && bottom <= frame_top + frame["h"].as_i64().unwrap(),
        "label {label:?} leaves frame {frame:?}"
    );
}

#[test]
fn flow_edge_labels_clear_and_stay_near_their_shaft_inside_frame() {
    let geometry = geometry(include_str!("fixtures/flow-entities.json"));
    let mut remote: Value =
        serde_json::from_str(include_str!("fixtures/flow-entities.json")).unwrap();
    remote["edges"][0]["labelAt"] = json!({"x": 10000, "y": 60});
    let remote: Geometry = serde_json::from_value(remote).unwrap();
    for (geometry, routes) in [
        (&geometry, Routes::Path),
        (&geometry, Routes::Bound),
        (&remote, Routes::Path),
    ] {
        let plan = plan(geometry, &compact_options(routes));
        let shape = |id: &str| {
            plan.ops
                .iter()
                .find_map(|op| match op {
                    Op::Shape(shape) if shape.id == id => Some(shape),
                    _ => None,
                })
                .expect("shape")
        };
        let arrow = plan
            .ops
            .iter()
            .find_map(|op| match op {
                Op::Connect(arrow) if arrow.id == "t-e-e" => Some(arrow),
                _ => None,
            })
            .expect("arrow");
        assert!(arrow.text.is_none());
        assert!(plan.attach_ops.is_empty());
        let segments = if routes == Routes::Bound {
            assert!(matches!(&arrow.from, Endpoint::Shape(id) if id == "t-n-A"));
            assert!(matches!(&arrow.to, Endpoint::Shape(id) if id == "t-n-B"));
            let bounds = |shape: &Shape| Rect {
                x: shape.at.x,
                y: shape.at.y,
                w: shape.w,
                h: shape.h,
            };
            let shaft = bound_route(bounds(shape("t-n-A")), bounds(shape("t-n-B")));
            vec![(
                Board {
                    x: round(shaft[0].x),
                    y: round(shaft[0].y),
                },
                Board {
                    x: round(shaft[1].x),
                    y: round(shaft[1].y),
                },
            )]
        } else {
            let path = plan
                .ops
                .iter()
                .find_map(|op| match op {
                    Op::Path(path) if path.id == "t-r-e" => Some(path),
                    _ => None,
                })
                .expect("route");
            let mut segments: Vec<_> = path.points.windows(2).map(|p| (p[0], p[1])).collect();
            let (Endpoint::Point { point: from }, Endpoint::Point { point: to }) =
                (&arrow.from, &arrow.to)
            else {
                panic!("routed arrow endpoints");
            };
            assert_eq!(path.points.last(), Some(from));
            segments.push((*from, *to));
            segments
        };
        let label = plan
            .ops
            .iter()
            .find_map(|op| match op {
                Op::Label(label) if label.id == "t-et-e" => Some(label),
                _ => None,
            })
            .expect("standalone edge label");
        assert_eq!(label.text, "LongLabel<>&'\"Value");
        assert_label_clears_route(&plan, "t-et-e", &segments);
        let (left, top) = (label.at.x, label.at.y);
        let (right, bottom) = (left + label.text.chars().count() as i64 * 11, top + 24);
        assert!(
            segments.iter().any(|(a, b)| {
                let dx = (a.x.min(b.x) - right).max(left - a.x.max(b.x)).max(0);
                let dy = (a.y.min(b.y) - bottom).max(top - a.y.max(b.y)).max(0);
                (dx as f64).hypot(dy as f64) <= 60.0
            }),
            "label is too far from the shaft"
        );
        let frame = shape("t-g-G");
        assert!(
            left >= frame.at.x
                && top >= frame.at.y
                && right <= frame.at.x + frame.w
                && bottom <= frame.at.y + frame.h,
            "label {label:?} leaves frame {frame:?}"
        );
    }
}

#[test]
fn flow_decodes_entities_for_bound_and_path_routes() {
    let geometry = geometry(include_str!("fixtures/flow-entities.json"));
    let expected = "LongLabel<>&'\"Value";
    for routes in [Routes::Bound, Routes::Path] {
        let plan = plan(&geometry, &compact_options(routes));
        let ops = ops_json(&plan);
        for id in ["t-n-A", "t-n-B", "t-gt-G"] {
            assert_eq!(by_id(&ops, id)["text"], expected, "{id}");
        }
        assert_eq!(by_id(&ops, "t-et-e")["text"], expected);
        for id in ["t-n-A", "t-n-B"] {
            assert_eq!(by_id(&ops, id)["w"], 249, "{id}");
        }
    }
}

#[test]
fn sequence_decodes_entities_in_heads_messages_notes_and_frames() {
    let geometry = geometry(include_str!("fixtures/sequence-entities.json"));
    let plan = plan(&geometry, &compact_options(Routes::Bound));
    let ops = ops_json(&plan);
    let expected = "LongLabel<>&'\"Value";
    for id in [
        "t-p-P-0",
        "t-p-P-1",
        "t-p-A-0",
        "t-p-A-1",
        "t-mt-normal",
        "t-mt-self",
        "t-note-n",
        "t-ft-loop",
        "t-ft-alt",
        "t-fst-alt-0",
        "t-ft-opt",
    ] {
        assert_eq!(by_id(&ops, id)["text"], expected, "{id}");
    }
    for id in ["t-p-P-0", "t-p-P-1", "t-p-A-0", "t-p-A-1", "t-note-n"] {
        assert_eq!(by_id(&ops, id)["w"], 249, "{id}");
    }
}
