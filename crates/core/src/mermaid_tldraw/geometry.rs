use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Geometry {
    Flowchart(FlowGeometry),
    Sequence(SequenceGeometry),
    State(StateGeometry),
    Class(ClassGeometry),
    Er(ErGeometry),
}

#[derive(Debug, Clone, Deserialize)]
pub struct FlowGeometry {
    #[serde(default)]
    pub missing: Vec<String>,
    pub nodes: Vec<FlowNode>,
    pub groups: Vec<FlowGroup>,
    pub edges: Vec<FlowEdge>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FlowNode {
    pub id: String,
    pub text: String,
    pub shape: String,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FlowGroup {
    pub id: String,
    pub title: String,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    pub stroke: String,
    pub points: Vec<Point>,
    #[serde(rename = "labelAt", default)]
    pub label_at: Option<Point>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SequenceGeometry {
    #[serde(default)]
    pub missing: Vec<String>,
    pub participants: Vec<Participant>,
    pub messages: Vec<Message>,
    pub notes: Vec<Note>,
    pub activations: Vec<Bounds>,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Participant {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub actor: String,
    pub heads: Vec<Bounds>,
    pub lifeline: Vec<Point>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    pub dashed: bool,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Frame {
    pub id: String,
    pub title: String,
    #[serde(flatten)]
    pub bounds: Bounds,
    pub sections: Vec<FrameSection>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FrameSection {
    pub y: f64,
    pub title: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StateGeometry {
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    pub nodes: Vec<StateNode>,
    pub groups: Vec<FlowGroup>,
    pub edges: Vec<StateEdge>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StateNode {
    pub id: String,
    pub kind: String,
    pub text: String,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StateEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    #[serde(default)]
    pub note: bool,
    pub points: Vec<Point>,
    #[serde(rename = "labelAt", default)]
    pub label_at: Option<Point>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClassGeometry {
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    pub classes: Vec<ClassNode>,
    pub notes: Vec<Note>,
    pub namespaces: Vec<FlowGroup>,
    pub relations: Vec<ClassRelation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClassNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub annotations: Vec<String>,
    #[serde(default)]
    pub attributes: Vec<String>,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassRelation {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    #[serde(default)]
    pub start_arrow: String,
    #[serde(default)]
    pub end_arrow: String,
    #[serde(default)]
    pub start_card: String,
    #[serde(default)]
    pub end_card: String,
    #[serde(default)]
    pub dashed: bool,
    #[serde(default)]
    pub note: bool,
    pub points: Vec<Point>,
    #[serde(default)]
    pub label_at: Option<Point>,
    #[serde(default)]
    pub start_card_at: Option<Point>,
    #[serde(default)]
    pub end_card_at: Option<Point>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErGeometry {
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
    pub entities: Vec<ErEntity>,
    pub relationships: Vec<ErRelationship>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErEntity {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub attributes: Vec<ErAttribute>,
    #[serde(flatten)]
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErAttribute {
    #[serde(rename = "type", default)]
    pub attr_type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub comment: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErRelationship {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    #[serde(default)]
    pub from_card: String,
    #[serde(default)]
    pub to_card: String,
    #[serde(default = "default_true")]
    pub identifying: bool,
    pub points: Vec<Point>,
    #[serde(default)]
    pub label_at: Option<Point>,
}

fn default_true() -> bool {
    true
}
