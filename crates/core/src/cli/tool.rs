use super::file::{Arity, CliArg, CliFile, CliFlag, Exposure, OutputMode, Positional, ValueKind};
use super::names::{Choice, CommandPath, ToolVersion};
use super::review::{ReviewedProfile, ValueForm};
use crate::gateway::{normalized, GatewayTool, ToolSource};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const JSON_OBJECT: &str = r#"^[ \t\r\n]*\{[ \t\r\n]*("([^"\\\u0000-\u001f]|\\["\\/bfnrtu])*"[ \t\r\n]*:([ \t\r\n{}\[\],:0-9.eE+-]|"([^"\\\u0000-\u001f]|\\["\\/bfnrtu])*"|true|false|null)*)?\}[ \t\r\n]*$"#;

#[derive(Debug, thiserror::Error)]
#[error("the tool name `{0}` is already in use")]
pub struct NameTaken(pub String);

#[derive(Default)]
pub struct CliCatalog {
    pub tools: Vec<GatewayTool>,
    pub aliases: BTreeMap<String, String>,
    pub disabled: BTreeSet<String>,
}

impl CliCatalog {
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.disabled.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = String> + '_ {
        let tools = self.tools.iter().map(|tool| &tool.name);
        tools.chain(self.aliases.keys()).cloned()
    }

    pub fn add(
        &mut self,
        file: &CliFile,
        profiles: &[ReviewedProfile],
        index: usize,
        taken: &BTreeSet<String>,
    ) -> Result<(), NameTaken> {
        let mut used = taken.clone();
        used.extend(self.names());
        let mut claim = |path: &CommandPath| {
            let name = tool_name(path);
            if used.insert(name.clone()) {
                Ok(name)
            } else {
                Err(NameTaken(name))
            }
        };
        let mut tools = Vec::new();
        let mut aliases = BTreeMap::new();
        for profile in profiles {
            let name = claim(profile.path())?;
            for alias in &profile.command().aliases {
                aliases.insert(claim(alias)?, name.clone());
            }
            tools.push(tool(name, profile, index));
        }
        self.tools.extend(tools);
        self.aliases.extend(aliases);
        self.disabled.extend(
            file.commands()
                .iter()
                .filter(|(_, command)| command.exposure == Exposure::Disabled)
                .flat_map(|(path, command)| std::iter::once(path).chain(&command.aliases))
                .map(tool_name),
        );
        self.disabled.retain(|name| !used.contains(name));
        Ok(())
    }
}

fn tool_name(path: &CommandPath) -> String {
    normalized(&path.to_string())
}

fn tool(name: String, profile: &ReviewedProfile, index: usize) -> GatewayTool {
    let command = profile.command();
    let path = profile.path().to_string();
    let output = match command.output {
        OutputMode::Json { .. } => " stdout is JSON text.",
        OutputMode::Ndjson { .. } => " stdout is JSON text, one value per line.",
        OutputMode::Lines | OutputMode::Text => "",
    };
    let note = format!(
        "Runs `{path}` on this host and returns exitCode, stdout and stderr; a nonzero exitCode is a result, not an error.{output}"
    );
    let description = match command.summary.trim() {
        "" => note,
        summary => format!("{summary}\n{note}"),
    };
    GatewayTool {
        name,
        source: ToolSource::Cli(index),
        original_name: path,
        description,
        input_schema: input_schema(profile),
        requires_writes: command.exposure == Exposure::Write,
        requires_spend: false,
    }
}

pub fn input_schema(profile: &ReviewedProfile) -> Value {
    let command = profile.command();
    let mut properties = BTreeMap::new();
    let mut required = Vec::new();
    let mut rules = Vec::new();
    for flag in &command.flags {
        let names: Vec<String> = flag.name.input_names().into_iter().collect();
        let long = flag.name.long().map(ToString::to_string);
        for name in &names {
            let mut schema = flag_schema(profile, flag);
            if let Some(long) = long.as_ref().filter(|long| *long != name) {
                schema["description"] = json!(format!("Same as `{long}`"));
            } else if let Some(other) = names
                .iter()
                .find(|other| *other != name)
                .filter(|_| flag.required)
            {
                let note = format!("Required: pass this or `{other}`, not both");
                schema["description"] = json!(match flag.description.as_str() {
                    "" => note,
                    description => format!("{description}\n{note}"),
                });
            }
            properties.insert(name.clone(), schema);
        }
        rules.extend(at_most_one(&names));
        if flag.required {
            if let [name] = names.as_slice() {
                required.push(name.clone());
            }
            rules.push(filled(names));
        }
    }
    for positional in &command.args {
        let args = positional.args();
        for arg in args {
            properties.insert(arg.name.to_string(), arg_schema(profile, arg));
        }
        let names: Vec<String> = args.iter().map(|arg| arg.name.to_string()).collect();
        match (names.as_slice(), is_required(positional)) {
            ([name], true) => required.push(name.clone()),
            (_, true) => {
                let given: Vec<Value> = names.iter().map(|n| json!({"required": [n]})).collect();
                rules.push(json!({"oneOf": given}));
            }
            (_, false) => rules.extend(at_most_one(&names)),
        }
    }
    for pair in command.args.windows(2) {
        if pair[0].args().iter().any(|arg| arg.arity != Arity::One) {
            rules.push(
                json!({"if": filled(names_of(&pair[1])), "then": filled(names_of(&pair[0]))}),
            );
        }
    }
    if profile.needs_input_file() && !command.fixed.iter().any(|(name, _)| name.is_spelled("-i")) {
        let flags = command.flags.iter().filter(|f| f.name.is_spelled("-i"));
        rules.push(filled(
            flags
                .flat_map(|flag| flag.name.input_names())
                .chain(command.args.iter().flat_map(names_of)),
        ));
    }
    let mut schema = json!({
        "type": "object",
        "properties": properties.into_iter().collect::<Map<_, _>>(),
        "additionalProperties": false,
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    if !rules.is_empty() {
        schema["allOf"] = json!(rules);
    }
    schema
}

fn names_of(positional: &Positional) -> impl Iterator<Item = String> + '_ {
    positional.args().iter().map(|arg| arg.name.to_string())
}

fn is_required(positional: &Positional) -> bool {
    positional.args().iter().any(|arg| arg.arity == Arity::One)
}

fn at_most_one(names: &[String]) -> impl Iterator<Item = Value> + '_ {
    names.iter().enumerate().flat_map(|(index, name)| {
        names[index + 1..]
            .iter()
            .map(move |other| json!({"not": {"required": [name, other]}}))
    })
}

fn filled(names: impl IntoIterator<Item = String>) -> Value {
    let given: Vec<Value> = names
        .into_iter()
        .map(|name| json!({"required": [name], "properties": {(name.clone()): {"minItems": 1}}}))
        .collect();
    json!({"anyOf": given})
}

fn flag_schema(profile: &ReviewedProfile, flag: &CliFlag) -> Value {
    let Some(spec) = &flag.value else {
        let mut schema = json!({"type": "boolean"});
        if flag.required {
            schema["enum"] = json!([true]);
        }
        return described(schema, &flag.description);
    };
    let is_attached = matches!(
        profile.value_forms().get(&flag.name),
        Some(ValueForm::LongEquals(_))
    );
    let mut value = value_schema(spec.kind(), is_attached);
    if profile.has_api_fields(&flag.name) {
        value["not"] = json!({"pattern": "^(@|[^=]*=@)"});
    }
    if flag.required {
        value["allOf"] = json!([{"pattern": r"\S"}]);
    }
    let schema = match flag.arity {
        Arity::Optional => json!({"anyOf": [value, {"type": "boolean", "enum": [true]}]}),
        arity => repeated(value, arity),
    };
    described(schema, &flag.description)
}

fn arg_schema(profile: &ReviewedProfile, arg: &CliArg) -> Value {
    let mut value = value_schema(&arg.kind, profile.command().double_dash);
    if profile.needs_positive_ids() {
        value["minimum"] = json!(1);
    }
    repeated(value, arg.arity)
}

fn repeated(value: Value, arity: Arity) -> Value {
    match arity {
        Arity::Many => json!({"type": "array", "items": value}),
        Arity::One | Arity::Optional => value,
    }
}

fn described(mut schema: Value, description: &str) -> Value {
    if !description.is_empty() {
        schema["description"] = json!(description);
    }
    schema
}

fn value_schema(kind: &ValueKind, may_lead_with_dash: bool) -> Value {
    let path = |what: &str| {
        let pattern = if may_lead_with_dash {
            r"^(?!-$)[^\u0000]+$"
        } else {
            r"^[^\u0000-][^\u0000]*$"
        };
        let description = format!("An existing {what} inside the allowed folders");
        json!({"type": "string", "pattern": pattern, "description": description})
    };
    match kind {
        ValueKind::Literal if may_lead_with_dash => {
            json!({"type": "string", "pattern": r"^[^\u0000]*$"})
        }
        ValueKind::Literal => {
            json!({"type": "string", "pattern": r"^([^\u0000-][^\u0000]*)?$"})
        }
        ValueKind::JsonObject => json!({
            "type": "string",
            "pattern": JSON_OBJECT,
            "description": "One JSON object as text",
        }),
        ValueKind::File => path("file"),
        ValueKind::Directory => path("folder"),
        ValueKind::Number if may_lead_with_dash => json!({"type": "integer"}),
        ValueKind::Number => json!({"type": "integer", "minimum": 0}),
        ValueKind::Choice(choices) => {
            let names: Vec<&str> = choices.as_slice().iter().map(Choice::as_str).collect();
            json!({"type": "string", "enum": names})
        }
        ValueKind::Free | ValueKind::Path => json!(false),
    }
}

pub fn version_matches(expected: &ToolVersion, printed: &str) -> bool {
    let plain = |text: &str| text.strip_prefix('v').unwrap_or(text).to_string();
    let Some(line) = printed.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return false;
    };
    line == expected.as_str()
        || line
            .split_whitespace()
            .any(|word| plain(word) == plain(expected.as_str()))
}
