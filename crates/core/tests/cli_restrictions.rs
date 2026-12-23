use mcptools_core::cli::{check_file, parse_invocation, to_argv, CliFile};
use mcptools_core::confine::{FileType, PathError, PathFacts};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Facts;

impl PathFacts for Facts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        Ok(path.components().collect())
    }

    fn file_type(&self, _: &Path) -> Result<FileType, PathError> {
        Ok(FileType::Directory)
    }
}

const CONTROL: &str = "allow_restricted = true\nno_subcommands = true\n";
const EQUALS: &str = "equals = [\"--autostart\"]\n";
const AUTOSTART: &str = r#"{ flag = "--autostart", value = { choice = "false" } }"#;
const BLOCK: &str =
    r#"{ name = "-b, --block", required = true, value = { name = "BLOCK", kind = "literal" } }"#;
const TEXT: &str = r#"args = [{ one = { name = "TEXT", kind = "literal" } }]"#;
const OBJECT: &str = r#"args = [{ one = { name = "TEXT", kind = "json_object" } }]"#;
const NEW_LAYER: &str = "rex api call session.new_layer";
const NEEDS_BLOCK: &str = "needs one `-b, --block` flag";
const BANNED: &str = "is never allowed for `rex`";

fn body(fixed: &str, flags: &str, rest: &str) -> String {
    format!("{CONTROL}{EQUALS}fixed = [{AUTOSTART}, {fixed}]\nflags = [{flags}]\n{rest}\n")
}

fn load(command: &str, exposure: &str, body: &str) -> CliFile {
    let binary = command.split(' ').next().unwrap();
    let text = format!(
        "binary = \"{binary}\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"/srv/project\"]\ncwd = \"/srv/project\"\n[commands.\"{command}\"]\nexposure = \"{exposure}\"\n{body}\n"
    );
    CliFile::from_toml(&text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn failures(command: &str, exposure: &str, body: &str) -> Vec<String> {
    check_file(&load(command, exposure, body), &Facts)
        .err()
        .map(|errors| errors.as_slice().iter().map(ToString::to_string).collect())
        .unwrap_or_default()
}

fn assert_refused(command: &str, body: &str, expected: &str) {
    let found = failures(command, "write", body);
    assert!(
        found.iter().any(|line| line.contains(expected)),
        "{command}\n{body}\n  want: {expected}\n  got: {found:?}"
    );
}

fn assert_accepted(command: &str, body: &str) {
    let found = failures(command, "write", body);
    assert_eq!(found, Vec::<String>::new(), "{command}\n{body}");
}

fn call(command: &str, body: &str, input: &Value) -> Result<Vec<String>, String> {
    let checked = check_file(&load(command, "write", body), &Facts).unwrap();
    let (roots, cwd) = checked.sandbox.unwrap();
    parse_invocation(&checked.profiles[0], input, &roots, &cwd, &Facts)
        .map(|invocation| {
            to_argv(&invocation)
                .into_iter()
                .map(|arg| arg.into_string().unwrap())
                .collect()
        })
        .map_err(|error| error.to_string())
}

#[test]
fn the_opt_in_lifts_exactly_five_bans() {
    let with_block = body("", BLOCK, "");
    let with_text = body("", BLOCK, TEXT);
    let api = body("", "", OBJECT);
    let allowed = [
        ("rex capture", &with_block),
        ("rex send", &with_text),
        ("rex send-key", &with_text),
        ("rex split", &with_block),
        (NEW_LAYER, &api),
    ];
    for (command, body) in allowed {
        assert_accepted(command, body);
        assert_refused(
            command,
            &body.replace("allow_restricted = true", ""),
            BANNED,
        );
    }
    for command in [
        "rex do",
        "rex run",
        "rex cp",
        "rex open",
        "rex new",
        "rex server",
        "rex api",
        "rex api list",
        "rex api call",
        "rex api call session.new_split",
        "rex api call session.new_layer extra",
        "rex api session.new_layer",
        "rex block call",
        "rex block capture",
        "rex block send",
        "rex block send-key",
        "rex window split",
        "rex session new",
    ] {
        assert_refused(command, &with_block, BANNED);
        assert_refused(command, &api, BANNED);
    }
}

#[test]
fn an_alias_never_borrows_the_opt_in() {
    let alias = |name: &str| body("", BLOCK, &format!("aliases = [\"{name}\"]"));
    for name in [
        "rex send",
        "rex block capture",
        "rex do",
        "rex api call session.new_layer",
    ] {
        assert_refused("rex capture", &alias(name), BANNED);
    }
    assert_refused("rex peek", &alias("rex capture"), BANNED);
    assert_accepted("rex capture", &alias("rex peek"));
}

#[test]
fn the_opt_in_is_refused_where_it_means_nothing() {
    let only = "allow_restricted: is only for";
    assert_refused("tool", "allow_restricted = true", only);
    assert_refused("tool capture", &body("", BLOCK, ""), only);
    assert_refused("gh pr list", "allow_restricted = true", only);
    assert_refused("rex ls", &body("", "", ""), only);
    assert_refused("rex block send", &body("", BLOCK, ""), only);
}

#[test]
fn every_lifted_command_is_a_write() {
    let with_block = body("", BLOCK, "");
    let api = body("", "", OBJECT);
    for (command, body) in [
        ("rex capture", &with_block),
        ("rex send", &with_block),
        ("rex send-key", &with_block),
        ("rex split", &with_block),
        (NEW_LAYER, &api),
    ] {
        let found = failures(command, "read_only", body);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("exposure: must be `write`"),
            "{command}: {found:?}"
        );
    }
}

#[test]
fn the_server_flag_and_autostart_rules_still_hold() {
    let server = body("", &format!("{BLOCK}, {{ name = \"-S, --server\" }}"), "");
    assert_refused("rex capture", &server, BANNED);
    let started = body("", BLOCK, "").replace("\"false\"", "\"true\"");
    assert_refused("rex capture", &started, "must be `false`");
    let unfixed = body("", BLOCK, "").replace(AUTOSTART, "");
    let unfixed = unfixed.replace("fixed = [, ]", "").replace(EQUALS, "");
    assert_refused("rex capture", &unfixed, "`--autostart=false` must be fixed");
}

#[test]
fn block_commands_must_expose_or_fix_one_block() {
    let value = r#"required = true, value = { name = "BLOCK", kind = "literal" }"#;
    let flags = [
        String::new(),
        "{ name = \"--block\", required = true }".to_string(),
        format!(
            "{{ name = \"--block\", {} }}",
            value.replace("literal", "number")
        ),
        format!(
            "{{ name = \"--block\", {} }}",
            value.replace("literal", "file")
        ),
        format!("{{ name = \"--block\", {value}, arity = \"many\" }}"),
        format!("{{ name = \"--block\", {value}, arity = \"optional\" }}"),
        format!("{{ name = \"-b\", {value} }}, {{ name = \"--block\", {value} }}"),
        format!("{{ name = \"-b, --label\", {value} }}"),
        format!("{{ name = \"-s, --session\", {value} }}"),
    ];
    for command in ["rex capture", "rex send", "rex send-key", "rex split"] {
        for flags in &flags {
            assert_refused(command, &body("", flags, ""), NEEDS_BLOCK);
        }
        for text in ["", " "] {
            let blank = format!("{{ flag = \"--block\", value = {{ literal = \"{text}\" }} }}");
            assert_refused(command, &body(&blank, "", ""), NEEDS_BLOCK);
        }
        let fixed = r#"{ flag = "-b", value = { literal = "logs" } }"#;
        assert_accepted(command, &body(fixed, "", ""));
        assert_accepted(
            command,
            &body("", &format!("{{ name = \"-b\", {value} }}"), ""),
        );
    }
}

#[test]
fn a_call_without_a_block_is_refused() {
    let body = body("", BLOCK, "");
    for command in ["rex capture", "rex send", "rex send-key", "rex split"] {
        for input in [json!({}), json!({"b": ""}), json!({"block": " \t"})] {
            let error = call(command, &body, &input).unwrap_err();
            assert!(
                error.contains("block") && error.contains("is required and must not be blank"),
                "{command} {input}: {error}"
            );
        }
        let mut expected: Vec<&str> = command.split(' ').collect();
        expected.extend(["--autostart=false", "--block", "logs"]);
        assert_eq!(
            call(command, &body, &json!({"b": "logs"})).unwrap(),
            expected
        );
    }
}

#[test]
fn a_fixed_block_needs_no_input() {
    let body = body(
        r#"{ flag = "--block", value = { literal = "logs" } }"#,
        "",
        "",
    );
    assert_eq!(
        call("rex capture", &body, &json!({})).unwrap(),
        ["rex", "capture", "--autostart=false", "--block", "logs"]
    );
    assert!(call("rex capture", &body, &json!({"block": "other"})).is_err());
}

#[test]
fn split_never_takes_a_command_or_a_way_to_run_one() {
    assert_refused(
        "rex split",
        &body("", BLOCK, TEXT),
        "`COMMAND` is never allowed",
    );
    let number = r#"args = [{ one = { name = "N", kind = "number" } }]"#;
    assert_refused(
        "rex split",
        &body("", BLOCK, number),
        "`COMMAND` is never allowed",
    );
    for name in ["--shell", "--env", "--interactive", "--wait"] {
        let ban = format!("`{name}` is never allowed for `rex`");
        let exposed = format!("{BLOCK}, {{ name = \"{name}\" }}");
        assert_refused("rex split", &body("", &exposed, ""), &ban);
        let fixed = format!("{{ flag = \"{name}\" }}");
        assert_refused("rex split", &body(&fixed, BLOCK, ""), &ban);
    }
}

#[test]
fn a_value_after_a_plain_switch_cannot_become_an_argument() {
    let loose = "takes no separate value";
    let json = r#"{ name = "--json", value = { name = "X", kind = "literal" } }"#;
    assert_refused(
        "rex split",
        &body("", &format!("{BLOCK}, {json}"), ""),
        loose,
    );
    assert_refused(NEW_LAYER, &body("", json, OBJECT), loose);
    let focus = r#"{ flag = "--focus", value = { choice = "false" } }"#;
    assert_refused("rex split", &body(focus, BLOCK, ""), loose);
    let attached =
        body(focus, BLOCK, "").replace("\"--autostart\"]", "\"--autostart\", \"--focus\"]");
    assert_accepted("rex split", &attached);
}

#[test]
fn the_api_method_is_part_of_the_command_and_arguments_are_one_object() {
    let one = "args: must be one required `json_object`";
    for args in [
        "",
        r#"args = [{ one = { name = "F", kind = "file" } }]"#,
        r#"args = [{ one = { name = "A", kind = "json_object", arity = "many" } }]"#,
        r#"args = [{ one = { name = "A", kind = "json_object", arity = "optional" } }]"#,
        r#"args = [{ one = { name = "A", kind = "json_object" } }, { one = { name = "B", kind = "json_object" } }]"#,
        r#"args = [{ one_of = [{ name = "A", kind = "json_object" }, { name = "B", kind = "json_object" }] }]"#,
        TEXT,
    ] {
        assert_refused(NEW_LAYER, &body("", "", args), one);
    }
    let dashed = body("", "", &format!("double_dash = true\n{OBJECT}"));
    for body in [body("", "", OBJECT), dashed.clone()] {
        for text in [
            "@/etc/passwd",
            " @x",
            "-",
            "",
            "[]",
            "1",
            "null",
            "{",
            "{} {}",
            "{}@x",
        ] {
            let error = call(NEW_LAYER, &body, &json!({"TEXT": text})).unwrap_err();
            assert!(error.starts_with("TEXT: "), "{text}: {error}");
        }
        assert!(call(NEW_LAYER, &body, &json!({})).is_err());
    }
    let object = r#"{"session_id":"s","layout":null}"#;
    assert_eq!(
        call(NEW_LAYER, &dashed, &json!({"TEXT": object})).unwrap(),
        [
            "rex",
            "api",
            "call",
            "session.new_layer",
            "--autostart=false",
            "--",
            object
        ]
    );
}

#[test]
fn an_optional_block_is_refused_with_the_line_to_add() {
    let optional = BLOCK.replace("required = true, ", "");
    for command in ["rex capture", "rex send", "rex send-key", "rex split"] {
        assert_refused(command, &body("", &optional, ""), "`required = true`");
    }
}

#[test]
fn groups_with_text_stay_refused() {
    let number = r#"args = [{ one = { name = "N", kind = "number" } }]"#;
    let rest = body("", "", number).replace("allow_restricted = true", "");
    for group in [
        "rex",
        "rex block",
        "rex client",
        "rex session",
        "rex window",
    ] {
        assert_refused(group, &rest, BANNED);
    }
    assert_accepted("rex ls", &rest);
}

#[test]
fn text_and_objects_after_a_command_need_the_subcommand_declaration() {
    let undeclared = body("", "", OBJECT).replace("no_subcommands = true", "");
    assert_refused(NEW_LAYER, &undeclared, "could name a subcommand");
}

#[test]
fn every_lifted_command_needs_unlisted_values_attached() {
    let focus = r#"{ flag = "--focus", value = { choice = "false" } }"#;
    for command in ["rex capture", "rex send", "rex send-key", "rex split"] {
        assert_refused(command, &body(focus, BLOCK, ""), "takes no separate value");
    }
    assert_refused(
        NEW_LAYER,
        &body(focus, "", OBJECT),
        "takes no separate value",
    );
}
