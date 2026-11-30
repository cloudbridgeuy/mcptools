use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Board {
    pub x: i64,
    pub y: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Add,
    Path,
    Connect,
    Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Shape,
    Label,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    S,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Geo {
    Rectangle,
    Ellipse,
    Diamond,
    Hexagon,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Grey,
    Orange,
    Violet,
    Blue,
    Yellow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Dash {
    Dashed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shape {
    pub op: Verb,
    pub kind: Kind,
    pub geo: Geo,
    pub id: String,
    pub at: Board,
    pub w: i64,
    pub h: i64,
    pub size: Size,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Label {
    pub op: Verb,
    pub kind: Kind,
    pub id: String,
    pub text: String,
    pub at: Board,
    pub size: Size,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathOp {
    pub op: Verb,
    pub id: String,
    pub points: Vec<Board>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Endpoint {
    Shape(String),
    Point { point: Board },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Connect {
    pub op: Verb,
    pub id: String,
    pub from: Endpoint,
    pub to: Endpoint,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArrowLabel {
    pub(super) op: Verb,
    pub subject: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Op {
    Shape(Shape),
    Label(Label),
    Path(PathOp),
    Connect(Connect),
}

impl Op {
    pub fn id(&self) -> &str {
        match self {
            Op::Shape(op) => &op.id,
            Op::Label(op) => &op.id,
            Op::Path(op) => &op.id,
            Op::Connect(op) => &op.id,
        }
    }
}
