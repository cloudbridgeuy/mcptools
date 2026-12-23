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

fn text(binary: &str, top: &str, sandbox: &str, commands: &str) -> String {
    format!("binary = \"{binary}\"\nversion = \"1\"\n{top}\n[sandbox]\nallowed_roots = [\"/srv/project\"]\ncwd = \"/srv/project\"\n{sandbox}\n{commands}\n")
}

fn load(text: &str) -> CliFile {
    CliFile::from_toml(text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn failures(file: &CliFile) -> Vec<String> {
    check_file(file, &Facts)
        .err()
        .map(|errors| errors.as_slice().iter().map(ToString::to_string).collect())
        .unwrap_or_default()
}

fn call(body: &str, input: &Value) -> Result<Vec<String>, String> {
    let commands = format!("[commands.tool]\nexposure = \"read_only\"\n{body}");
    let checked = check_file(&load(&text("tool", "", "", &commands)), &Facts).unwrap();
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
fn version_arguments_only_ask_for_a_version() {
    for listed in [
        r#"["version"]"#,
        r#"["-version"]"#,
        r#"["-V"]"#,
        r#"["-v", "--short", "-q"]"#,
    ] {
        let line = format!("version_args = {listed}");
        let file = load(&text("tool", &line, "", ""));
        let written = file.to_toml().unwrap();
        assert!(written.contains(&line), "{written}");
        assert_eq!(load(&written), file);
    }
    let plain = load(&text("tool", "", "", ""));
    let default = load(&text("tool", r#"version_args = ["--version"]"#, "", ""));
    assert_eq!(plain, default);
    assert!(!plain.to_toml().unwrap().contains("version_args"));
    for listed in [
        "[]",
        r#"["delete"]"#,
        r#"["--help"]"#,
        r#"["VERSION"]"#,
        r#"["version", "all"]"#,
        r#"["version", "--short", "x"]"#,
        r#"["version", ""]"#,
        r#"["version", "-\u0000"]"#,
    ] {
        let line = format!("version_args = {listed}");
        let error = CliFile::from_toml(&text("tool", &line, "", ""))
            .expect_err(listed)
            .to_string();
        assert!(error.contains("must start with"), "{listed}: {error}");
    }
}

#[test]
fn inherited_variables_never_carry_code_or_credentials() {
    let check = |binary: &str, name: &str, commands: &str| {
        let sandbox = format!("inherit_env = [\"LANG\", \"{name}\"]");
        failures(&load(&text(binary, "", &sandbox, commands)))
    };
    let field = "sandbox.inherit_env[1]: ";
    for (name, reason) in [
        ("LD_PRELOAD", "`LD_`"),
        ("ld_library_path", "`LD_`"),
        ("DYLD_INSERT_LIBRARIES", "`LD_`"),
        ("TOKEN", "env_from"),
        ("MY_TOKEN", "env_from"),
        ("API_KEY_FILE", "env_from"),
        ("client_secret", "env_from"),
        ("DB_PASSWORD", "env_from"),
    ] {
        let found = check("tool", name, "");
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        assert!(
            found[0].starts_with(field) && found[0].contains(reason),
            "{name}: {found:?}"
        );
    }
    for name in ["HOME", "KEYBOARD", "MONKEY_HOME", "TOKENS", "BUILD_LD_X"] {
        assert_eq!(check("tool", name, ""), Vec::<String>::new(), "{name}");
    }
    let child = "[commands.\"tool run\"]\nenv_from = { PLACE = \"HOST_PLACE\" }";
    let found = check("tool", "PLACE", child);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with(field) && found[0].contains("child variable"),
        "{found:?}"
    );
    assert_eq!(check("tool", "HOST_PLACE", child), Vec::<String>::new());
}

#[test]
fn gh_never_inherits_a_variable() {
    for binary in ["gh", "GH"] {
        let found = failures(&load(&text(binary, "", "inherit_env = [\"HOME\"]", "")));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("sandbox.inherit_env") && found[0].contains("`gh`"),
            "{found:?}"
        );
        let empty = failures(&load(&text(binary, "", "inherit_env = []", "")));
        assert_eq!(empty, Vec::<String>::new());
    }
}

#[test]
fn a_required_flag_must_be_given_and_filled() {
    let target = r#"flags = [{ name = "-t, --target", required = true, value = { name = "T", kind = "literal" } }]"#;
    for input in [
        json!({}),
        json!({"t": ""}),
        json!({"target": ""}),
        json!({"target": " \t"}),
    ] {
        let error = call(target, &input).unwrap_err();
        assert!(
            error.contains("target") && error.contains("is required and must not be blank"),
            "{input}: {error}"
        );
    }
    assert_eq!(
        call(target, &json!({"t": "x"})).unwrap(),
        ["tool", "--target", "x"]
    );
    let optional = target.replace("required = true, ", "");
    assert_eq!(call(&optional, &json!({})).unwrap(), ["tool"]);
    assert_eq!(
        call(&optional, &json!({"t": ""})).unwrap(),
        ["tool", "--target", ""]
    );
}

#[test]
fn a_required_flag_round_trips() {
    let commands = r#"[commands.tool]
flags = [{ name = "--a", required = true }, { name = "--b" }]"#;
    let file = load(&text("tool", "", "inherit_env = [\"HOME\"]", commands));
    let written = file.to_toml().unwrap();
    assert_eq!(written.matches("required = true").count(), 1, "{written}");
    assert!(written.contains("inherit_env = [\"HOME\"]"), "{written}");
    assert_eq!(load(&written), file);
}

#[test]
fn a_json_object_is_passed_as_it_was_written() {
    let body = r#"no_subcommands = true
flags = [{ name = "--data", value = { name = "D", kind = "json_object" } }]
args = [{ one = { name = "BODY", kind = "json_object" } }]"#;
    let object = r#"{ "a": [1, "-"] }"#;
    assert_eq!(
        call(body, &json!({"data": object, "BODY": "{}"})).unwrap(),
        ["tool", "--data", object, "{}"]
    );
    for bad in ["@a.json", "-", "[]", "{", "{} {}", "", "null"] {
        for input in [json!({"data": bad, "BODY": "{}"}), json!({"BODY": bad})] {
            assert!(call(body, &input).is_err(), "{input}");
        }
    }
}
