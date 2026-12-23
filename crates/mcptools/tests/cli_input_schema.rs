use mcptools_core::cli::{check_file, input_schema, parse_invocation, CliFile};
use mcptools_core::confine::{FileType, PathError, PathFacts};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Facts;

impl PathFacts for Facts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        Ok(path.components().collect())
    }

    fn file_type(&self, path: &Path) -> Result<FileType, PathError> {
        Ok(match path.extension() {
            Some(_) => FileType::File,
            None => FileType::Directory,
        })
    }
}

fn assert_same_verdict(command: &str, body: &str, accepted: &[Value], refused: &[Value]) {
    assert_same_verdict_as("read_only", command, body, accepted, refused);
}

fn assert_same_verdict_as(
    exposure: &str,
    command: &str,
    body: &str,
    accepted: &[Value],
    refused: &[Value],
) {
    let binary = command.split(' ').next().unwrap();
    let file = CliFile::from_toml(&format!(
        "binary = \"{binary}\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"/srv/project\"]\ncwd = \"/srv/project\"\n[commands.\"{command}\"]\nexposure = \"{exposure}\"\n{body}"
    ))
    .unwrap();
    let checked = check_file(&file, &Facts).unwrap_or_else(|errors| panic!("{errors}"));
    let (roots, cwd) = checked.sandbox.unwrap();
    let profile = &checked.profiles[0];
    let schema = input_schema(profile);
    let validator = jsonschema::validator_for(&schema).unwrap();
    for (inputs, expected) in [(accepted, true), (refused, false)] {
        for input in inputs {
            let parsed = parse_invocation(profile, input, &roots, &cwd, &Facts);
            assert_eq!(parsed.is_ok(), expected, "parser: {input} {parsed:?}");
            assert_eq!(
                validator.is_valid(input),
                expected,
                "schema: {input}\n{schema:#}"
            );
        }
    }
}

#[test]
fn flags_have_the_same_verdict_as_the_parser() {
    assert_same_verdict(
        "tool",
        r#"
equals = ["--offset", "--text", "--context"]
fixed = [{ flag = "--color", value = { choice = "never" } }]
flags = [
  { name = "-e, --regexp", value = { name = "P", kind = "literal" }, arity = "many" },
  { name = "-f", value = { name = "F", kind = "file" } },
  { name = "-d", value = { name = "D", kind = "directory" } },
  { name = "--offset", value = { name = "N", kind = "number" } },
  { name = "--text", value = { name = "T", kind = "literal" } },
  { name = "-m", value = { name = "N", kind = "number" } },
  { name = "--sort", value = { name = "S", kind = { choice = ["path", "size"] } } },
  { name = "-i, --ignore-case" },
  { name = "--context", value = { name = "C", kind = "number" }, arity = "optional" },
]
"#,
        &[
            json!({}),
            json!({"e": ["a", "", "a-b\n-c"]}),
            json!({"regexp": []}),
            json!({"f": "a.txt", "d": "."}),
            json!({"offset": -2, "text": "-x", "m": 0}),
            json!({"sort": "size", "i": false}),
            json!({"context": true}),
            json!({"context": 3}),
        ],
        &[
            json!([]),
            json!({"nope": 1}),
            json!({"color": "never"}),
            json!({"--sort": "size"}),
            json!({"e": "a"}),
            json!({"e": ["a"], "regexp": ["b"]}),
            json!({"e": ["-a"]}),
            json!({"e": ["a\u{0}"]}),
            json!({"text": "a\u{0}"}),
            json!({"f": ""}),
            json!({"f": 1}),
            json!({"m": -1}),
            json!({"m": 1.5}),
            json!({"m": "1"}),
            json!({"sort": "date"}),
            json!({"i": "true"}),
            json!({"i": null}),
            json!({"context": false}),
        ],
    );
}

#[test]
fn positionals_have_the_same_verdict_as_the_parser() {
    assert_same_verdict(
        "tool",
        r#"
no_subcommands = true
args = [
  { one_of = [{ name = "A", kind = "literal" }, { name = "N", kind = "number" }] },
  { one_of = [{ name = "B", kind = "literal", arity = "optional" }, { name = "BS", kind = "literal", arity = "many" }] },
  { one = { name = "REST", kind = "file", arity = "many" } },
]
"#,
        &[
            json!({"A": "x"}),
            json!({"N": 3, "B": "y"}),
            json!({"A": "x", "BS": []}),
            json!({"A": "x", "REST": []}),
            json!({"A": "x", "BS": ["y"], "REST": ["a.txt"]}),
        ],
        &[
            json!({}),
            json!({"A": "x", "N": 3}),
            json!({"A": "-x"}),
            json!({"N": -3}),
            json!({"A": "x", "B": "y", "BS": []}),
            json!({"A": "x", "REST": ["a.txt"]}),
            json!({"A": "x", "BS": [], "REST": ["a.txt"]}),
        ],
    );
}

#[test]
fn gh_rules_have_the_same_verdict_as_the_parser() {
    assert_same_verdict(
        "gh pr view",
        "no_subcommands = true\nargs = [{ one = { name = \"ID\", kind = \"number\", arity = \"optional\" } }]",
        &[json!({}), json!({"ID": 1})],
        &[json!({"ID": 0}), json!({"ID": "1"})],
    );
    assert_same_verdict(
        "gh api",
        "flags = [{ name = \"-f, --raw-field\", value = { name = \"F\", kind = \"literal\" }, arity = \"many\" }]",
        &[json!({"f": ["a=b", "a=b=@c", "me@x=1"]})],
        &[json!({"f": ["@x"]}), json!({"raw-field": ["a=@x"]})],
    );
}

#[test]
fn ffprobe_needs_an_input_file_in_the_schema_too() {
    let fixed = "fixed = [{ flag = \"-protocol_whitelist\", value = { literal = \"file\" } }, { flag = \"-format_whitelist\", value = { literal = \"mov\" } }]\n";
    assert_same_verdict(
        "ffprobe",
        &format!("{fixed}flags = [{{ name = \"-i\", value = {{ name = \"F\", kind = \"file\" }} }}]\nargs = [{{ one = {{ name = \"IN\", kind = \"file\", arity = \"optional\" }} }}]"),
        &[json!({"i": "a.mov"}), json!({"IN": "a.mov"})],
        &[json!({})],
    );
}

#[test]
fn lifted_rex_commands_have_the_same_verdict_as_the_parser() {
    let control = "allow_restricted = true\nno_subcommands = true\nequals = [\"--autostart\"]\nfixed = [{ flag = \"--autostart\", value = { choice = \"false\" } }]\n";
    assert_same_verdict_as(
        "write",
        "rex capture",
        &format!("{control}flags = [{{ name = \"-b, --block\", required = true, value = {{ name = \"B\", kind = \"literal\" }} }}, {{ name = \"--trim\" }}]"),
        &[json!({"b": "logs"}), json!({"block": "my logs", "trim": true})],
        &[
            json!({}),
            json!({"trim": true}),
            json!({"b": ""}),
            json!({"block": " \t"}),
            json!({"b": "x", "block": "y"}),
        ],
    );
    assert_same_verdict_as(
        "write",
        "rex api call session.new_layer",
        &format!("{control}args = [{{ one = {{ name = \"ARGS\", kind = \"json_object\" }} }}]"),
        &[json!({"ARGS": "{}"}), json!({"ARGS": " {\n\"a\": 1}\n"})],
        &[
            json!({}),
            json!({"ARGS": {}}),
            json!({"ARGS": "@a.json"}),
            json!({"ARGS": "-"}),
            json!({"ARGS": "[]"}),
            json!({"ARGS": ""}),
        ],
    );
}

#[test]
fn required_flags_have_the_same_verdict_as_the_parser() {
    let given = |flag: &str, accepted: &[Value], refused: &[Value]| {
        assert_same_verdict("tool", &format!("flags = [{flag}]"), accepted, refused);
    };
    given(
        r#"{ name = "-t, --target", required = true, value = { name = "T", kind = "literal" } }, { name = "--dry" }"#,
        &[json!({"t": "a"}), json!({"target": " a ", "dry": true})],
        &[
            json!({}),
            json!({"dry": true}),
            json!({"t": ""}),
            json!({"target": ""}),
            json!({"t": " \t\n"}),
            json!({"target": "\u{a0}"}),
            json!({"t": "a", "target": "b"}),
        ],
    );
    given(
        r#"{ name = "--tag", required = true, arity = "many", value = { name = "T", kind = "literal" } }"#,
        &[json!({"tag": ["a"]}), json!({"tag": ["a", "b"]})],
        &[json!({}), json!({"tag": []}), json!({"tag": ["a", " "]})],
    );
    given(
        r#"{ name = "-f, --force", required = true }"#,
        &[json!({"f": true}), json!({"force": true})],
        &[json!({}), json!({"f": false}), json!({"force": false})],
    );
    given(
        r#"{ name = "--count", required = true, value = { name = "N", kind = "number" } }"#,
        &[json!({"count": 0})],
        &[json!({})],
    );
}

#[test]
fn json_objects_have_the_same_verdict_as_the_parser() {
    let accepted = [
        "{}",
        " {\n\"a\": 1}\n",
        r#"{"a":[1,-2.5e+3,true,false,null,{"b":"} \\ \" \u00e9 @x"}]}"#,
    ];
    let refused = [
        "",
        " ",
        "@a.json",
        " @a.json",
        "-",
        "[]",
        "[{}]",
        "1",
        "null",
        "\"{}\"",
        "{",
        "}",
        "{a:1}",
        "{'a':1}",
        "{\"a\"}",
        "{\"a\":x}",
        "{\"a\":\"\n\"}",
        "{} x",
        "{}@x",
        "{\"a\":1}\u{0}",
    ];
    let named = |name: &str, texts: &[&str]| -> Vec<Value> {
        texts.iter().map(|text| json!({ name: text })).collect()
    };
    for dashes in ["", "double_dash = true\nequals = [\"--data\"]\n"] {
        let body = format!("{dashes}no_subcommands = true\nflags = [{{ name = \"--data\", value = {{ name = \"D\", kind = \"json_object\" }} }}]\nargs = [{{ one = {{ name = \"BODY\", kind = \"json_object\", arity = \"optional\" }} }}]");
        for name in ["data", "BODY"] {
            let mut bad = named(name, &refused);
            bad.extend([json!({ name: {} }), json!({ name: ["{}"] })]);
            assert_same_verdict("tool", &body, &named(name, &accepted), &bad);
        }
    }
}
