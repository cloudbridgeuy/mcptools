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
