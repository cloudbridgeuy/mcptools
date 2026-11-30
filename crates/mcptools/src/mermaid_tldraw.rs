use crate::prelude::*;
use mcptools_core::mermaid_tldraw::{batches, plan, Geometry, MermaidToTldrawOutput, Request};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const MERMAID_JS: &str = include_str!("../assets/mermaid-11.12.0/mermaid.min.js");
const GEOMETRY_JS: &str = include_str!("../assets/mermaid_geometry.js");
const RENDER_TIMEOUT_SECONDS: u64 = 30;
const APPLY_TOOL: &str = "tldraw_apply_ops";

fn chrome(error: impl std::fmt::Display) -> color_eyre::Report {
    eyre!("Chrome render failed: {error}")
}

pub fn op_limit() -> usize {
    let file = crate::config::optional()
        .ok()
        .flatten()
        .map(|config| config.mcp)
        .unwrap_or_default();
    mcptools_core::config::mermaid_op_limit(|name| std::env::var(name).ok(), &file)
}

pub fn extract(source: &str) -> Result<Geometry> {
    let deadline = Instant::now() + Duration::from_secs(RENDER_TIMEOUT_SECONDS);
    let browser = crate::md::browser::launch(deadline, RENDER_TIMEOUT_SECONDS)?;
    let tab = browser.new_tab().map_err(chrome)?;
    tab.set_default_timeout(Duration::from_secs(RENDER_TIMEOUT_SECONDS));
    tab.navigate_to("about:blank").map_err(chrome)?;
    tab.wait_until_navigated().map_err(chrome)?;
    tab.evaluate("document.body.innerHTML = '<div id=\"host\"></div>'", false)
        .map_err(chrome)?;
    tab.evaluate(MERMAID_JS, false).map_err(chrome)?;
    tab.evaluate(GEOMETRY_JS, false).map_err(chrome)?;
    let call = format!(
        "mermaidGeometry({}).then(JSON.stringify)",
        serde_json::to_string(source)?
    );
    let result = tab.evaluate(&call, true).map_err(chrome)?;
    let raw = result
        .value
        .as_ref()
        .and_then(Value::as_str)
        .ok_or_else(|| eyre!("Mermaid geometry returned no value"))?;
    let _ = tab.close(true);
    serde_json::from_str(raw).map_err(|error| eyre!("Invalid Mermaid geometry: {error}"))
}

fn batch_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn apply_failed(result: &Value) -> Option<String> {
    let text = result["content"][0]["text"].as_str();
    if result["isError"].as_bool() == Some(true) {
        return Some(text.unwrap_or("tldraw_apply_ops failed").to_string());
    }
    let receipt: Value = serde_json::from_str(text?).ok()?;
    let errors = receipt["errors"].as_array()?;
    (!errors.is_empty()).then(|| receipt["errors"].to_string())
}

pub async fn run(request: Request, limit: usize) -> Result<MermaidToTldrawOutput> {
    let source = request.source.clone();
    let geometry = tokio::task::spawn_blocking(move || extract(&source)).await??;
    let planned = plan(&geometry, &request.options);
    let run_id = format!("{}-{}", request.options.prefix, batch_id());
    let mut batch_ids = Vec::new();
    let create = batches(&planned.ops, limit)
        .into_iter()
        .map(|ops| json!(ops));
    let attach = batches(&planned.attach_ops, limit)
        .into_iter()
        .map(|ops| json!(ops));
    for (index, ops) in create.chain(attach).enumerate() {
        let id = batch_id();
        let arguments = json!({
            "boardId": request.board_id,
            "ops": ops,
            "runId": run_id,
            "batchKey": id,
        });
        let result = crate::gateway::call(APPLY_TOOL, Some(arguments)).await?;
        if let Some(message) = apply_failed(&result) {
            return Err(eyre!(
                "{APPLY_TOOL} rejected batch {index} after {} applied: {message}",
                batch_ids.len()
            ));
        }
        batch_ids.push(id);
    }
    Ok(MermaidToTldrawOutput {
        batch_ids,
        ops: planned.ops.len() + planned.attach_ops.len(),
        shape_ids: planned.shape_ids,
        bounds: planned.bounds,
        warnings: planned.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcptools_core::mermaid_tldraw::{Options, Point, Routes};

    #[test]
    fn partially_applied_batch_blocks_follow_up() {
        let result = json!({
            "content": [{"type": "text", "text": "{\"applied\":1,\"errors\":[\"missing shape\"]}"}],
        });
        assert_eq!(
            apply_failed(&result).as_deref(),
            Some("[\"missing shape\"]")
        );
    }

    #[test]
    fn real_chrome_mermaid_extract_state_class_and_er() {
        let samples = [
            (
                "state",
                "stateDiagram-v2\nstate C <<choice>>\n[*] --> A\nA --> C : check\nC --> [*]\n",
            ),
            (
                "class",
                "classDiagram\nclass Base {\n+id string\n}\nclass Sub {\n+run() void\n}\nBase <|-- Sub\n",
            ),
            (
                "er",
                "erDiagram\nUSER ||--o{ POST : writes\nUSER {\nuuid id PK\n}\nPOST {\nuuid id PK\n}\n",
            ),
        ];
        let options = Options {
            prefix: "rc".into(),
            scale: 1.5,
            origin: Point { x: 0.0, y: 0.0 },
            routes: Routes::Bound,
        };
        for (kind, source) in samples {
            let geometry = extract(source).unwrap_or_else(|e| panic!("{kind} extract failed: {e}"));
            let planned = plan(&geometry, &options);
            assert!(!planned.ops.is_empty(), "{kind} produced no ops");
            assert!(
                !planned
                    .warnings
                    .iter()
                    .any(|w| w.starts_with("extraction missing:")),
                "{kind} had missing extraction selectors: {:?}",
                planned.warnings
            );
        }
    }

    #[test]
    fn real_chrome_mermaid_class_decodes_generics_and_widens_enum_boxes() {
        let source = concat!(
            "classDiagram\n",
            "class Container~T~ {\n",
            "  +Option~String~ command\n",
            "  +Vec~T~ items\n",
            "}\n",
            "class StartupFailure {\n",
            "  <<enumeration>>\n",
            "  Connect\n",
            "  Discover\n",
            "}\n",
            "Container --> StartupFailure : emits & logs\n",
        );
        let options = Options {
            prefix: "rc".into(),
            scale: 1.0,
            origin: Point { x: 0.0, y: 0.0 },
            routes: Routes::Bound,
        };
        let geometry = extract(source).expect("class generics extract failed");
        let planned = plan(&geometry, &options);
        for op in &planned.ops {
            let value = serde_json::to_value(op).expect("op json");
            if let Some(text) = value.get("text").and_then(Value::as_str) {
                assert!(
                    !text.contains("&lt;") && !text.contains("&gt;") && !text.contains("&amp;"),
                    "undecoded entity in {}: {text}",
                    value["id"]
                );
            }
            if value["id"] == "rc-c-Container" {
                let text = value["text"].as_str().unwrap();
                assert!(text.contains("Container<T>"), "{text}");
                assert!(text.contains("+Option<String> command"), "{text}");
                assert!(text.contains("+Vec<T> items"), "{text}");
            }
            if value["id"] == "rc-c-StartupFailure" {
                assert!(
                    value["w"].as_i64().unwrap() >= 187,
                    "StartupFailure box too narrow: {}",
                    value["w"]
                );
            }
        }
    }

    #[test]
    fn real_chrome_flow_and_sequence_decode_entity_labels() {
        let options = Options {
            prefix: "rc".into(),
            scale: 1.0,
            origin: Point { x: 0.0, y: 0.0 },
            routes: Routes::Bound,
        };
        let flow = extract(concat!(
            "flowchart TD\n",
            "subgraph G[\"Group &lt;&gt;&amp;&#39;&quot;\"]\n",
            "A[\"Node &lt;&gt;&amp;&#39;&quot;\"]\n",
            "end\n",
            "A -->|\"Edge &lt;&gt;&amp;&#39;&quot;\"| B\n",
        ))
        .expect("flow extract");
        let planned = plan(&flow, &options);
        let ops: Vec<Value> = planned
            .ops
            .iter()
            .map(|op| serde_json::to_value(op).expect("op json"))
            .chain(
                planned
                    .attach_ops
                    .iter()
                    .map(|op| serde_json::to_value(op).expect("attachment op json")),
            )
            .collect();
        for expected in ["Group <>&'\"", "Node <>&'\"", "Edge <>&'\""] {
            assert!(
                ops.iter().any(|op| op["text"] == expected),
                "{expected}: {ops:?}"
            );
        }
        let sequence = extract(concat!(
            "sequenceDiagram\n",
            "participant P as Participant #60;#62;#38;#39;#34;\n",
            "actor A as Actor #60;#62;#38;#39;#34;\n",
            "P->>A: hello\n",
        ))
        .expect("sequence extract");
        let ops: Vec<Value> = plan(&sequence, &options)
            .ops
            .iter()
            .map(|op| serde_json::to_value(op).expect("op json"))
            .collect();
        for expected in ["Participant <>&'\"", "Actor <>&'\""] {
            assert!(
                ops.iter().any(|op| op["text"] == expected),
                "{expected}: {ops:?}"
            );
        }
    }

    #[test]
    fn real_chrome_gateway_classes_fit_their_text_and_frames() {
        let source = include_str!("../../core/src/mermaid_tldraw/fixtures/gateway.mmd");
        let geometry = extract(source).expect("gateway extract failed");
        let mcptools_core::mermaid_tldraw::Geometry::Class(class) = &geometry else {
            panic!("expected class geometry");
        };
        assert_eq!(class.classes.len(), 17);
        assert_eq!(class.namespaces.len(), 4);
        let upstream = class
            .classes
            .iter()
            .find(|node| node.id == "Upstream")
            .expect("Upstream");
        let config = class
            .namespaces
            .iter()
            .find(|group| group.id == "config")
            .expect("config");
        let b = upstream.bounds;
        let n = config.bounds;
        assert!(
            b.x >= n.x && b.y >= n.y && b.x + b.w <= n.x + n.w && b.y + b.h <= n.y + n.h,
            "Upstream not inside config extraction"
        );
        for routes in [Routes::Bound, Routes::Path] {
            let options = Options {
                prefix: "rc".into(),
                scale: 1.0,
                origin: Point { x: 0.0, y: 0.0 },
                routes,
            };
            let planned = plan(&geometry, &options);
            let shapes: Vec<_> = planned
                .ops
                .iter()
                .filter_map(|op| match op {
                    mcptools_core::mermaid_tldraw::Op::Shape(shape) => Some(shape),
                    _ => None,
                })
                .collect();
            for node in &class.classes {
                let shape = shapes
                    .iter()
                    .find(|shape| shape.id == format!("rc-c-{}", node.id))
                    .expect("class shape");
                let text = shape.text.as_deref().expect("class text");
                let chars = ((shape.w - 40).max(11) / 11) as usize;
                let lines: usize = text
                    .lines()
                    .map(|line| line.chars().count().max(1).div_ceil(chars))
                    .sum();
                let needed = lines as i64 * 24 + 32;
                assert!(
                    shape.h >= needed,
                    "{} height {} < required {needed}",
                    node.id,
                    shape.h
                );
                for namespace in &class.namespaces {
                    let n = namespace.bounds;
                    let b = node.bounds;
                    if b.x >= n.x && b.y >= n.y && b.x + b.w <= n.x + n.w && b.y + b.h <= n.y + n.h
                    {
                        let frame = shapes
                            .iter()
                            .find(|shape| shape.id == format!("rc-g-{}", namespace.id))
                            .expect("namespace frame");
                        assert!(
                            frame.at.x <= shape.at.x
                                && frame.at.y <= shape.at.y
                                && frame.at.x + frame.w >= shape.at.x + shape.w
                                && frame.at.y + frame.h >= shape.at.y + shape.h,
                            "{} outside {}",
                            node.id,
                            namespace.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn real_chrome_gateway_bound_label_tracks_its_rendered_edge() {
        use mcptools_core::mermaid_tldraw::{Geometry, Op};
        let geometry = extract(include_str!(
            "../../core/src/mermaid_tldraw/fixtures/gateway.mmd"
        ))
        .expect("gateway extract failed");
        let Geometry::Class(class) = &geometry else {
            panic!("expected class geometry");
        };
        let relation = class
            .relations
            .iter()
            .find(|relation| relation.label == "upstream index")
            .expect("upstream index relation");
        let planned = plan(
            &geometry,
            &Options {
                prefix: "rc".into(),
                scale: 1.0,
                origin: Point { x: 0.0, y: 0.0 },
                routes: Routes::Bound,
            },
        );
        let shape = |id: &str| {
            planned
                .ops
                .iter()
                .find_map(|op| match op {
                    Op::Shape(shape) if shape.id == format!("rc-c-{id}") => Some(shape),
                    _ => None,
                })
                .expect("relation endpoint")
        };
        let from = shape(&relation.from);
        let to = shape(&relation.to);
        let label = planned
            .ops
            .iter()
            .find_map(|op| match op {
                Op::Label(label) if label.id == format!("rc-et-{}", relation.id) => Some(label),
                _ => None,
            })
            .expect("relation label");
        let (ax, ay) = (
            from.at.x as f64 + from.w as f64 / 2.0,
            from.at.y as f64 + from.h as f64 / 2.0,
        );
        let (bx, by) = (
            to.at.x as f64 + to.w as f64 / 2.0,
            to.at.y as f64 + to.h as f64 / 2.0,
        );
        let (x, y) = (
            label.at.x as f64 + label.text.chars().count() as f64 * 5.5,
            label.at.y as f64 + 12.0,
        );
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let distance = (x - ax - t * dx).hypot(y - ay - t * dy);
        assert!(
            (12.0..=100.0).contains(&distance),
            "label is {distance}px from rendered edge"
        );
    }
}
