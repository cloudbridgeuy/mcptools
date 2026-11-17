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
}
