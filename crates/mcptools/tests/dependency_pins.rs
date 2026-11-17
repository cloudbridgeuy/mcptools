use serde_json::json;

fn validator() -> jsonschema::Validator {
    jsonschema::draft202012::new(&json!({
        "type": "object",
        "properties": {
            "count": {"type": "integer", "minimum": 1},
            "name": {"type": "string"}
        },
        "required": ["name"],
        "additionalProperties": false
    }))
    .unwrap()
}

#[test]
fn jsonschema_accepts_valid_instance() {
    assert!(validator().is_valid(&json!({"name": "a", "count": 2})));
}

#[test]
fn jsonschema_rejects_invalid_instances() {
    let validator = validator();
    assert!(!validator.is_valid(&json!({"count": 2})));
    assert!(!validator.is_valid(&json!({"name": "a", "count": 0})));
    assert!(!validator.is_valid(&json!({"name": "a", "extra": true})));
    assert!(!validator.is_valid(&json!({"name": 1})));
}

#[test]
fn jsonschema_reports_error_paths_and_messages() {
    let errors: Vec<(String, String)> = validator()
        .iter_errors(&json!({"name": "a", "count": 0}))
        .map(|error| (error.instance_path().to_string(), error.to_string()))
        .collect();
    assert_eq!(
        errors,
        vec![(
            "/count".to_string(),
            "0 is less than the minimum of 1".to_string()
        )]
    );
}
