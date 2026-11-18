use super::status::StatusSprint;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SPRINT_SCHEMA: &str = "com.pyxis.greenhopper.jira:gh-sprint";

#[derive(Debug, Clone, PartialEq)]
pub struct FieldMeta {
    pub id: String,
    pub name: String,
    pub custom: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CustomField {
    pub id: String,
    pub name: String,
    #[schemars(schema_with = "rendered_value_schema")]
    pub value: Value,
}

fn rendered_value_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let scalar = serde_json::json!([
        {"type": "string"},
        {"type": "number"},
        {"type": "boolean"},
        {
            "type": "object",
            "properties": {
                "displayName": {"type": "string"},
                "accountId": {"type": "string"}
            }
        }
    ]);
    let mut any_of = scalar.as_array().cloned().unwrap_or_default();
    any_of.push(serde_json::json!({"type": "array", "items": {"anyOf": scalar}}));
    schemars::json_schema!({"anyOf": any_of})
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IssueTypeRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AllowedValue {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateField {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: Option<String>,
    pub required: bool,
    pub allowed_values: Vec<AllowedValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FieldListOutput {
    pub project: String,
    pub issue_type: IssueTypeRef,
    pub fields: Vec<CreateField>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub fn parse_field_metadata(response: &Value) -> Vec<FieldMeta> {
    response
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| {
            let id = text(field, "id")?;
            Some(FieldMeta {
                id: id.to_string(),
                name: text(field, "name").unwrap_or(id).to_string(),
                custom: field
                    .pointer("/schema/custom")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

pub fn pick_sprint(value: &Value) -> Option<StatusSprint> {
    let sprints: Vec<StatusSprint> = value
        .as_array()?
        .iter()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .collect();
    sprints
        .iter()
        .filter(|sprint| sprint.state.eq_ignore_ascii_case("active"))
        .max_by_key(|sprint| sprint.id)
        .or_else(|| sprints.iter().max_by_key(|sprint| sprint.id))
        .cloned()
}

pub fn render_field_value(value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::String(text) => (!text.trim().is_empty()).then(|| value.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.clone()),
        Value::Array(items) => {
            let rendered: Vec<Value> = items.iter().filter_map(render_field_value).collect();
            (!rendered.is_empty()).then_some(Value::Array(rendered))
        }
        Value::Object(map) if map.is_empty() => None,
        Value::Object(_) => {
            if text(value, "type") == Some("doc") {
                return super::render_adf(value).map(Value::String);
            }
            if let Some(account_id) = text(value, "accountId") {
                return Some(serde_json::json!({
                    "displayName": text(value, "displayName").unwrap_or_default(),
                    "accountId": account_id,
                }));
            }
            if let Some(label) = text(value, "value").or_else(|| text(value, "name")) {
                return Some(Value::String(label.to_string()));
            }
            Some(Value::String(value.to_string()))
        }
    }
}

pub fn ticket_extras(
    fields: &Value,
    meta: &[FieldMeta],
) -> (Option<StatusSprint>, Vec<CustomField>) {
    let sprint_id = meta
        .iter()
        .find(|field| field.custom.as_deref() == Some(SPRINT_SCHEMA))
        .map(|field| field.id.as_str());
    let sprint = sprint_id
        .and_then(|id| fields.get(id))
        .and_then(pick_sprint);
    let mut custom: Vec<CustomField> = fields
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, _)| id.starts_with("customfield_") && Some(id.as_str()) != sprint_id)
        .filter_map(|(id, value)| {
            let name = meta
                .iter()
                .find(|field| &field.id == id)
                .map_or(id.as_str(), |field| field.name.as_str());
            Some(CustomField {
                id: id.clone(),
                name: name.to_string(),
                value: render_field_value(value)?,
            })
        })
        .collect();
    custom.sort_by(|a, b| a.id.cmp(&b.id));
    (sprint, custom)
}

pub fn parse_issue_type(items: &[Value], name: &str) -> Result<IssueTypeRef, String> {
    let types: Vec<IssueTypeRef> = items
        .iter()
        .filter_map(|item| {
            Some(IssueTypeRef {
                id: text(item, "id")?.to_string(),
                name: text(item, "name")?.to_string(),
            })
        })
        .collect();
    types
        .iter()
        .find(|found| found.name.eq_ignore_ascii_case(name.trim()))
        .cloned()
        .ok_or_else(|| {
            let available: Vec<&str> = types.iter().map(|t| t.name.as_str()).collect();
            format!(
                "Issue type '{name}' not found; available: {}",
                available.join(", ")
            )
        })
}

fn allowed_value(item: &Value) -> Option<AllowedValue> {
    let name = text(item, "value").or_else(|| text(item, "name"))?;
    let id = match item.get("id") {
        Some(Value::String(id)) => Some(id.clone()),
        Some(Value::Number(id)) => Some(id.to_string()),
        _ => None,
    };
    Some(AllowedValue {
        id,
        name: name.to_string(),
    })
}

pub fn parse_create_fields(items: &[Value]) -> Vec<CreateField> {
    items
        .iter()
        .filter_map(|item| {
            let id = text(item, "fieldId").or_else(|| text(item, "key"))?;
            Some(CreateField {
                id: id.to_string(),
                name: text(item, "name").unwrap_or(id).to_string(),
                field_type: item
                    .pointer("/schema/type")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                required: item
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                allowed_values: item
                    .get("allowedValues")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(allowed_value)
                    .collect(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenKind {
    Create,
    Edit,
}

impl ScreenKind {
    fn label(self) -> &'static str {
        match self {
            ScreenKind::Create => "create",
            ScreenKind::Edit => "edit",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenField {
    pub id: String,
    pub name: String,
    pub schema_type: Option<String>,
    pub items_type: Option<String>,
    pub custom: Option<String>,
    pub allowed_values: Vec<AllowedValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Coerced {
    Value(Value),
    Users { queries: Vec<String>, many: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedField {
    pub id: String,
    pub name: String,
    pub coerced: Coerced,
}

const CUSTOM_PREFIX: &str = "customfield_";
const TEXTAREA_SUFFIX: &str = ":textarea";

fn screen_field(id: &str, item: &Value) -> ScreenField {
    let schema_text = |key: &str| {
        item.pointer(&format!("/schema/{key}"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    ScreenField {
        id: id.to_string(),
        name: text(item, "name").unwrap_or(id).to_string(),
        schema_type: schema_text("type"),
        items_type: schema_text("items"),
        custom: schema_text("custom"),
        allowed_values: item
            .get("allowedValues")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(allowed_value)
            .collect(),
    }
}

pub fn parse_screen_fields(items: &[Value]) -> Vec<ScreenField> {
    items
        .iter()
        .filter_map(|item| {
            let id = text(item, "fieldId").or_else(|| text(item, "key"))?;
            Some(screen_field(id, item))
        })
        .collect()
}

pub fn parse_edit_fields(response: &Value) -> Vec<ScreenField> {
    response
        .get("fields")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, item)| screen_field(id, item))
        .collect()
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn off_screen(key: &str, kind: ScreenKind) -> String {
    format!("Custom field '{key}' is not on the {} screen", kind.label())
}

fn find_screen_field<'a>(
    key: &str,
    screen: &'a [ScreenField],
    meta: &[FieldMeta],
    kind: ScreenKind,
) -> Result<&'a ScreenField, String> {
    let customs = || screen.iter().filter(|f| f.id.starts_with(CUSTOM_PREFIX));
    if key.starts_with(CUSTOM_PREFIX) {
        return customs()
            .find(|f| f.id == key)
            .ok_or_else(|| off_screen(key, kind));
    }
    let matches: Vec<&ScreenField> = customs().filter(|f| same_name(&f.name, key)).collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => {
            let known = meta
                .iter()
                .any(|f| f.id.starts_with(CUSTOM_PREFIX) && same_name(&f.name, key));
            Err(if known {
                off_screen(key, kind)
            } else {
                format!("Custom field '{key}' not found; use a field name or customfield_NNNNN id")
            })
        }
        many => {
            let ids: Vec<&str> = many.iter().map(|f| f.id.as_str()).collect();
            Err(format!(
                "Custom field name '{key}' is ambiguous; use one of the ids: {}",
                ids.join(", ")
            ))
        }
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn parts(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(raw) => Some(
            raw.split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect(),
        ),
        Value::Array(items) => items.iter().map(scalar_text).collect(),
        other => scalar_text(other).map(|one| vec![one]),
    }
}

fn pick_option(field: &ScreenField, raw: &str) -> Result<Value, String> {
    field
        .allowed_values
        .iter()
        .find(|allowed| same_name(&allowed.name, raw) || allowed.id.as_deref() == Some(raw.trim()))
        .map(|allowed| serde_json::json!({ "value": allowed.name }))
        .ok_or_else(|| {
            let names: Vec<&str> = field
                .allowed_values
                .iter()
                .map(|allowed| allowed.name.as_str())
                .collect();
            format!(
                "Field '{}': '{raw}' is not an allowed value; allowed: {}",
                field.name,
                names.join(", ")
            )
        })
}

fn single_text(field: &ScreenField, value: &Value) -> Result<String, String> {
    scalar_text(value)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| {
            format!(
                "Field '{}': expected a single text value, got {value}",
                field.name
            )
        })
}

fn many_text(field: &ScreenField, value: &Value) -> Result<Vec<String>, String> {
    parts(value)
        .filter(|items| !items.is_empty())
        .ok_or_else(|| {
            format!(
                "Field '{}': expected a list of values, got {value}",
                field.name
            )
        })
}

fn coerce_number(field: &ScreenField, value: &Value) -> Result<Value, String> {
    let raw = single_text(field, value)?;
    let number = raw
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("Field '{}': '{raw}' is not a number", field.name))?;
    Ok(match value {
        Value::Number(_) => value.clone(),
        _ => serde_json::json!(number),
    })
}

fn coerce_date(field: &ScreenField, value: &Value) -> Result<Value, String> {
    let raw = single_text(field, value)?;
    let valid = raw.len() == 10 && chrono::NaiveDate::parse_from_str(&raw, "%Y-%m-%d").is_ok();
    if valid {
        Ok(Value::String(raw))
    } else {
        Err(format!(
            "Field '{}': '{raw}' is not a date in YYYY-MM-DD format",
            field.name
        ))
    }
}

fn coerce_string(field: &ScreenField, value: &Value) -> Result<Value, String> {
    let raw = single_text(field, value)?;
    let rich = field
        .custom
        .as_deref()
        .is_some_and(|custom| custom.ends_with(TEXTAREA_SUFFIX));
    Ok(if rich {
        super::markdown_to_adf(&raw)
    } else {
        Value::String(raw)
    })
}

fn coerce_array(field: &ScreenField, value: &Value) -> Result<Coerced, String> {
    match field.items_type.as_deref() {
        Some("option") => {
            let picked: Result<Vec<Value>, String> = many_text(field, value)?
                .iter()
                .map(|raw| pick_option(field, raw))
                .collect();
            Ok(Coerced::Value(Value::Array(picked?)))
        }
        Some("user") => Ok(Coerced::Users {
            queries: many_text(field, value)?,
            many: true,
        }),
        Some("string") => Ok(Coerced::Value(serde_json::json!(many_text(field, value)?))),
        other => Err(format!(
            "Field '{}': unsupported field type array of {}",
            field.name,
            other.unwrap_or("unknown")
        )),
    }
}

fn coerce(field: &ScreenField, value: &Value) -> Result<Coerced, String> {
    match field.schema_type.as_deref().unwrap_or("unknown") {
        "option" => Ok(Coerced::Value(pick_option(
            field,
            &single_text(field, value)?,
        )?)),
        "user" => Ok(Coerced::Users {
            queries: vec![single_text(field, value)?],
            many: false,
        }),
        "number" => coerce_number(field, value).map(Coerced::Value),
        "date" => coerce_date(field, value).map(Coerced::Value),
        "string" => coerce_string(field, value).map(Coerced::Value),
        "array" => coerce_array(field, value),
        other => Err(format!(
            "Field '{}': unsupported field type '{other}'",
            field.name
        )),
    }
}

pub fn resolve_custom_fields(
    inputs: &[(String, Value)],
    screen: &[ScreenField],
    meta: &[FieldMeta],
    kind: ScreenKind,
) -> Result<Vec<ResolvedField>, String> {
    let mut resolved: Vec<ResolvedField> = Vec::new();
    for (key, value) in inputs {
        let field = find_screen_field(key, screen, meta, kind)?;
        if resolved.iter().any(|done| done.id == field.id) {
            return Err(format!(
                "Custom field '{}' ({}) was given twice",
                field.name, field.id
            ));
        }
        resolved.push(ResolvedField {
            id: field.id.clone(),
            name: field.name.clone(),
            coerced: coerce(field, value)?,
        });
    }
    Ok(resolved)
}

impl ResolvedField {
    pub fn user_queries(&self) -> &[String] {
        match &self.coerced {
            Coerced::Users { queries, .. } => queries,
            Coerced::Value(_) => &[],
        }
    }

    pub fn finish(&self, account_ids: &[String]) -> Value {
        match &self.coerced {
            Coerced::Value(value) => value.clone(),
            Coerced::Users { many: false, .. } => {
                serde_json::json!({ "accountId": account_ids.first() })
            }
            Coerced::Users { many: true, .. } => account_ids
                .iter()
                .map(|id| serde_json::json!({ "accountId": id }))
                .collect(),
        }
    }
}

pub fn parse_custom_field_arg(arg: &str) -> Result<(String, Value), String> {
    match arg.split_once('=') {
        Some((name, value)) if !name.trim().is_empty() => {
            Ok((name.trim().to_string(), Value::String(value.to_string())))
        }
        _ => Err(format!(
            "Invalid --custom-field '{arg}'; expected Name=value"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta() -> Vec<FieldMeta> {
        parse_field_metadata(&json!([
            {"id":"summary","name":"Summary","custom":false,"schema":{"type":"string","system":"summary"}},
            {"id":"customfield_10020","name":"Sprint","custom":true,"schema":{"type":"array","items":"json","custom":"com.pyxis.greenhopper.jira:gh-sprint","customId":10020}},
            {"id":"customfield_10016","name":"Story point estimate","custom":true,"schema":{"type":"number","custom":"com.atlassian.jira.plugin.system.customfieldtypes:float"}},
            {"id":"customfield_10030","name":"Team","custom":true}
        ]))
    }

    #[test]
    fn metadata_maps_names_and_schema_custom() {
        let meta = meta();
        assert_eq!(meta.len(), 4);
        assert_eq!(meta[0].custom, None);
        assert_eq!(meta[1].id, "customfield_10020");
        assert_eq!(meta[1].name, "Sprint");
        assert_eq!(meta[1].custom.as_deref(), Some(SPRINT_SCHEMA));
        assert_eq!(meta[3].custom, None);
    }

    #[test]
    fn sprint_prefers_active() {
        let value = json!([
            {"id":5,"name":"S5","state":"closed"},
            {"id":4,"name":"S4","state":"active"},
            {"id":9,"name":"S9","state":"future"}
        ]);
        let sprint = pick_sprint(&value).unwrap();
        assert_eq!(
            (sprint.id, sprint.name.as_str(), sprint.state.as_str()),
            (4, "S4", "active")
        );
    }

    #[test]
    fn sprint_falls_back_to_highest_id() {
        let value = json!([
            {"id":5,"name":"S5","state":"closed"},
            {"id":7,"name":"S7","state":"closed"},
            {"id":6,"name":"S6","state":"closed"}
        ]);
        assert_eq!(pick_sprint(&value).unwrap().id, 7);
    }

    #[test]
    fn sprint_none_for_null_or_empty() {
        assert!(pick_sprint(&json!(null)).is_none());
        assert!(pick_sprint(&json!([])).is_none());
    }

    #[test]
    fn sprint_detected_by_schema_not_by_id() {
        let meta = parse_field_metadata(&json!([
            {"id":"customfield_20001","name":"Iteration","custom":true,"schema":{"type":"array","custom":"com.pyxis.greenhopper.jira:gh-sprint"}},
            {"id":"customfield_10020","name":"Sprint","custom":true,"schema":{"type":"string"}}
        ]));
        let fields = json!({
            "customfield_20001":[{"id":3,"name":"S3","state":"active"}],
            "customfield_10020":"not a sprint"
        });
        let (sprint, custom) = ticket_extras(&fields, &meta);
        assert_eq!(sprint.unwrap().id, 3);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].id, "customfield_10020");
    }

    #[test]
    fn no_sprint_field_means_no_sprint() {
        let meta = parse_field_metadata(&json!([
            {"id":"customfield_10016","name":"Points","custom":true,"schema":{"type":"number"}}
        ]));
        let (sprint, custom) = ticket_extras(&json!({"customfield_10016":3}), &meta);
        assert!(sprint.is_none());
        assert_eq!(custom.len(), 1);
    }

    #[test]
    fn empty_values_are_omitted() {
        let fields = json!({
            "summary":"x",
            "customfield_10001":null,
            "customfield_10002":[],
            "customfield_10003":"",
            "customfield_10004":"   ",
            "customfield_10005":0,
            "customfield_10006":false,
            "customfield_10007":{"type":"doc","version":1,"content":[]}
        });
        let (_, custom) = ticket_extras(&fields, &[]);
        let ids: Vec<_> = custom.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["customfield_10005", "customfield_10006"]);
    }

    #[test]
    fn only_customfield_ids_are_custom_and_names_map() {
        let fields = json!({
            "summary":"x","labels":["a"],
            "customfield_10016":5,
            "customfield_99999":"orphan"
        });
        let (_, custom) = ticket_extras(&fields, &meta());
        assert_eq!(
            custom,
            vec![
                CustomField {
                    id: "customfield_10016".into(),
                    name: "Story point estimate".into(),
                    value: json!(5)
                },
                CustomField {
                    id: "customfield_99999".into(),
                    name: "customfield_99999".into(),
                    value: json!("orphan")
                },
            ]
        );
    }

    #[test]
    fn renders_scalars_as_is() {
        assert_eq!(render_field_value(&json!(3.5)), Some(json!(3.5)));
        assert_eq!(render_field_value(&json!("text")), Some(json!("text")));
        assert_eq!(render_field_value(&json!(true)), Some(json!(true)));
    }

    #[test]
    fn renders_option_objects() {
        assert_eq!(
            render_field_value(&json!({"id":"1","value":"Red"})),
            Some(json!("Red"))
        );
        assert_eq!(
            render_field_value(&json!({"id":"2","name":"Blue"})),
            Some(json!("Blue"))
        );
    }

    #[test]
    fn unknown_objects_render_as_json_text() {
        assert_eq!(
            render_field_value(&json!({"x":1})),
            Some(json!("{\"x\":1}"))
        );
        assert_eq!(render_field_value(&json!({})), None);
    }

    #[test]
    fn renders_user_objects() {
        let user = json!({"accountId":"a1","displayName":"Ann","emailAddress":"a@x.io"});
        assert_eq!(
            render_field_value(&user),
            Some(json!({"displayName":"Ann","accountId":"a1"}))
        );
    }

    #[test]
    fn renders_arrays_of_rendered_items() {
        let value = json!([{"value":"A"},{"value":"B"},null,""]);
        assert_eq!(render_field_value(&value), Some(json!(["A", "B"])));
    }

    #[test]
    fn renders_adf_as_markdown_text() {
        let adf = json!({"type":"doc","version":1,"content":[
            {"type":"paragraph","content":[{"type":"text","text":"Hello rich"}]}
        ]});
        assert_eq!(render_field_value(&adf), Some(json!("Hello rich")));
    }

    #[test]
    fn issue_type_resolves_by_name_case_insensitive() {
        let items = vec![
            json!({"id":"10001","name":"Task"}),
            json!({"id":"10002","name":"Bug"}),
        ];
        let found = parse_issue_type(&items, "bug").unwrap();
        assert_eq!(
            found,
            IssueTypeRef {
                id: "10002".into(),
                name: "Bug".into()
            }
        );
        let err = parse_issue_type(&items, "Epic").unwrap_err();
        assert!(err.contains("Epic") && err.contains("Task") && err.contains("Bug"));
    }

    #[test]
    fn createmeta_fields_parse_required_type_and_allowed_values() {
        let items = vec![
            json!({"fieldId":"summary","name":"Summary","required":true,"schema":{"type":"string","system":"summary"}}),
            json!({"fieldId":"priority","name":"Priority","required":false,"schema":{"type":"priority"},
                "allowedValues":[{"id":"1","name":"High"},{"id":"2","name":"Low"}]}),
            json!({"fieldId":"customfield_10040","name":"Flavor","required":false,"schema":{"type":"option"},
                "allowedValues":[{"id":"11","value":"Sweet"}]}),
            json!({"fieldId":"customfield_10041","name":"Loose","required":false}),
        ];
        let fields = parse_create_fields(&items);
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].id, "summary");
        assert!(fields[0].required);
        assert_eq!(fields[0].field_type.as_deref(), Some("string"));
        assert!(fields[0].allowed_values.is_empty());
        assert!(!fields[1].required);
        assert_eq!(
            fields[1].allowed_values,
            vec![
                AllowedValue {
                    id: Some("1".into()),
                    name: "High".into()
                },
                AllowedValue {
                    id: Some("2".into()),
                    name: "Low".into()
                },
            ]
        );
        assert_eq!(fields[2].allowed_values[0].name, "Sweet");
        assert_eq!(fields[3].field_type, None);
    }

    fn screen() -> Vec<ScreenField> {
        parse_screen_fields(&[
            json!({"fieldId":"summary","name":"Summary","schema":{"type":"string","system":"summary"}}),
            json!({"fieldId":"customfield_10040","name":"Flavor","schema":{"type":"option","custom":"x:select"},"allowedValues":[{"id":"11","value":"Sweet"},{"id":"12","value":"Sour"}]}),
            json!({"fieldId":"customfield_10041","name":"Toppings","schema":{"type":"array","items":"option","custom":"x:multiselect"},"allowedValues":[{"id":"21","value":"Nuts"},{"id":"22","value":"Fruit"}]}),
            json!({"fieldId":"customfield_10042","name":"Owner","schema":{"type":"user","custom":"x:userpicker"}}),
            json!({"fieldId":"customfield_10043","name":"Reviewers","schema":{"type":"array","items":"user","custom":"x:multiuserpicker"}}),
            json!({"fieldId":"customfield_10016","name":"Story point estimate","schema":{"type":"number","custom":"x:float"}}),
            json!({"fieldId":"customfield_10044","name":"Go live","schema":{"type":"date","custom":"x:datepicker"}}),
            json!({"fieldId":"customfield_10045","name":"Short note","schema":{"type":"string","custom":"com.atlassian.jira.plugin.system.customfieldtypes:textfield"}}),
            json!({"fieldId":"customfield_10046","name":"Long note","schema":{"type":"string","custom":"com.atlassian.jira.plugin.system.customfieldtypes:textarea"}}),
            json!({"fieldId":"customfield_10047","name":"Tags","schema":{"type":"array","items":"string","custom":"x:labels"}}),
            json!({"fieldId":"customfield_10050","name":"Twin","schema":{"type":"string"}}),
            json!({"fieldId":"customfield_10051","name":"twin","schema":{"type":"string"}}),
            json!({"fieldId":"customfield_10052","name":"Blob","schema":{"type":"any","custom":"x:weird"}}),
        ])
    }

    fn input(name: &str, value: Value) -> Vec<(String, Value)> {
        vec![(name.to_string(), value)]
    }

    fn resolve_one(name: &str, value: Value) -> Result<ResolvedField, String> {
        resolve_custom_fields(&input(name, value), &screen(), &meta(), ScreenKind::Create)
            .map(|mut fields| fields.remove(0))
    }

    fn value_of(name: &str, value: Value) -> Value {
        let field = resolve_one(name, value).unwrap();
        match &field.coerced {
            Coerced::Value(value) => value.clone(),
            Coerced::Users { .. } => field.finish(&["acc-1".into(), "acc-2".into()]),
        }
    }

    fn err_of(name: &str, value: Value) -> String {
        resolve_one(name, value).unwrap_err()
    }

    #[test]
    fn resolves_name_case_insensitively_to_id_with_option_value() {
        let field = resolve_one("flavor", json!("sweet")).unwrap();
        assert_eq!(field.id, "customfield_10040");
        assert_eq!(field.coerced, Coerced::Value(json!({"value":"Sweet"})));
    }

    #[test]
    fn option_accepts_allowed_id() {
        assert_eq!(value_of("Flavor", json!("12")), json!({"value":"Sour"}));
    }

    #[test]
    fn option_outside_allowed_values_names_field_and_choices() {
        let error = err_of("Flavor", json!("Bitter"));
        assert!(error.contains("Flavor") && error.contains("Bitter"));
        assert!(error.contains("Sweet") && error.contains("Sour"));
    }

    #[test]
    fn multi_select_from_array_and_comma_string() {
        let expected = json!([{"value":"Nuts"},{"value":"Fruit"}]);
        assert_eq!(value_of("Toppings", json!(["Nuts", "fruit"])), expected);
        assert_eq!(value_of("Toppings", json!("Nuts, Fruit")), expected);
    }

    #[test]
    fn multi_select_rejects_unknown_member() {
        let error = err_of("Toppings", json!(["Nuts", "Gravel"]));
        assert!(error.contains("Toppings") && error.contains("Gravel"));
    }

    #[test]
    fn user_defers_lookup_then_finishes_with_account_id() {
        let field = resolve_one("Owner", json!("ann@x.io")).unwrap();
        assert_eq!(
            field.coerced,
            Coerced::Users {
                queries: vec!["ann@x.io".into()],
                many: false
            }
        );
        assert_eq!(
            field.finish(&["acc-1".into()]),
            json!({"accountId":"acc-1"})
        );
    }

    #[test]
    fn multi_user_finishes_with_account_id_array() {
        let field = resolve_one("Reviewers", json!(["Ann", "Bob"])).unwrap();
        assert_eq!(
            field.coerced,
            Coerced::Users {
                queries: vec!["Ann".into(), "Bob".into()],
                many: true
            }
        );
        assert_eq!(
            field.finish(&["a1".into(), "b2".into()]),
            json!([{"accountId":"a1"},{"accountId":"b2"}])
        );
    }

    #[test]
    fn number_from_json_and_string() {
        assert_eq!(value_of("Story point estimate", json!(5)), json!(5));
        assert_eq!(value_of("Story point estimate", json!("3.5")), json!(3.5));
        let error = err_of("Story point estimate", json!("lots"));
        assert!(error.contains("Story point estimate") && error.contains("lots"));
    }

    #[test]
    fn date_requires_iso_day() {
        assert_eq!(
            value_of("Go live", json!("2026-12-31")),
            json!("2026-12-31")
        );
        for bad in ["2026-13-01", "12/31/2026", "tomorrow"] {
            let error = err_of("Go live", json!(bad));
            assert!(
                error.contains("Go live") && error.contains("YYYY-MM-DD"),
                "{error}"
            );
        }
    }

    #[test]
    fn plain_string_as_is_and_textarea_becomes_adf() {
        assert_eq!(value_of("Short note", json!("hello")), json!("hello"));
        let adf = value_of("Long note", json!("hello"));
        assert_eq!(adf["type"], "doc");
        assert_eq!(adf["content"][0]["content"][0]["text"], "hello");
    }

    #[test]
    fn string_array_splits_on_commas() {
        assert_eq!(value_of("Tags", json!("a, b")), json!(["a", "b"]));
        assert_eq!(value_of("Tags", json!(["a"])), json!(["a"]));
    }

    #[test]
    fn unsupported_type_names_field() {
        let error = err_of("Blob", json!("x"));
        assert!(error.contains("Blob") && error.contains("any"));
    }

    #[test]
    fn unknown_name_fails_naming_field() {
        let error = err_of("Nonexistent", json!("x"));
        assert!(error.contains("Nonexistent"));
        assert!(
            error.to_lowercase().contains("not found") || error.to_lowercase().contains("unknown")
        );
    }

    #[test]
    fn ambiguous_name_fails_listing_ids() {
        let error = err_of("Twin", json!("x"));
        assert!(error.contains("Twin") && error.to_lowercase().contains("ambiguous"));
        assert!(error.contains("customfield_10050") && error.contains("customfield_10051"));
    }

    #[test]
    fn field_known_but_not_on_screen_names_screen() {
        let error = err_of("Team", json!("x"));
        assert!(
            error.contains("Team") && error.contains("create screen"),
            "{error}"
        );
        let inputs = input("Team", json!("x"));
        let edit =
            resolve_custom_fields(&inputs, &screen(), &meta(), ScreenKind::Edit).unwrap_err();
        assert!(edit.contains("edit screen"), "{edit}");
    }

    #[test]
    fn id_off_screen_fails() {
        let error = err_of("customfield_10030", json!("x"));
        assert!(error.contains("customfield_10030") && error.contains("create screen"));
    }

    #[test]
    fn id_skips_name_lookup_but_keeps_type_check() {
        let inputs = input("customfield_10016", json!(7));
        let fields = resolve_custom_fields(&inputs, &screen(), &[], ScreenKind::Create).unwrap();
        assert_eq!(fields[0].coerced, Coerced::Value(json!(7)));
        let bad = input("customfield_10016", json!("x"));
        let error = resolve_custom_fields(&bad, &screen(), &[], ScreenKind::Create).unwrap_err();
        assert!(error.contains("Story point estimate"));
    }

    #[test]
    fn system_fields_are_not_custom_fields() {
        let error = err_of("Summary", json!("x"));
        assert!(error.contains("Summary"));
    }

    #[test]
    fn duplicate_target_field_fails() {
        let inputs = vec![
            ("Flavor".to_string(), json!("Sweet")),
            ("customfield_10040".to_string(), json!("Sour")),
        ];
        let error =
            resolve_custom_fields(&inputs, &screen(), &meta(), ScreenKind::Create).unwrap_err();
        assert!(
            error.contains("Flavor") && error.contains("twice"),
            "{error}"
        );
    }

    #[test]
    fn one_bad_field_fails_the_whole_batch() {
        let inputs = vec![
            ("Flavor".to_string(), json!("Sweet")),
            ("Go live".to_string(), json!("nope")),
        ];
        let error =
            resolve_custom_fields(&inputs, &screen(), &meta(), ScreenKind::Create).unwrap_err();
        assert!(error.contains("Go live"));
    }

    #[test]
    fn editmeta_map_parses_to_screen_fields() {
        let response = json!({"fields":{
            "customfield_10040":{"name":"Flavor","schema":{"type":"option","custom":"x:select"},
                "allowedValues":[{"id":"11","value":"Sweet"}]},
            "summary":{"name":"Summary","schema":{"type":"string"}}
        }});
        let mut fields = parse_edit_fields(&response);
        fields.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].id, "customfield_10040");
        assert_eq!(fields[0].schema_type.as_deref(), Some("option"));
        assert_eq!(fields[0].custom.as_deref(), Some("x:select"));
        assert_eq!(fields[0].allowed_values[0].name, "Sweet");
    }

    #[test]
    fn createmeta_items_parse_items_type() {
        let fields = screen();
        let toppings = fields.iter().find(|f| f.id == "customfield_10041").unwrap();
        assert_eq!(toppings.schema_type.as_deref(), Some("array"));
        assert_eq!(toppings.items_type.as_deref(), Some("option"));
        assert_eq!(toppings.allowed_values.len(), 2);
    }

    #[test]
    fn cli_arg_splits_on_first_equals() {
        assert_eq!(
            parse_custom_field_arg("Flavor=a=b").unwrap(),
            ("Flavor".to_string(), json!("a=b"))
        );
        assert!(parse_custom_field_arg("novalue").is_err());
        assert!(parse_custom_field_arg("=x").is_err());
    }
}
