use mcptools_core::cli::CliFile;
use serde_json::{json, Value};
use std::process::{Command, Output};

const FULL: &str = r#"
binary = "tool"
version = "1.2"

[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"

[commands."tool run"]
exposure = "write"
summary = "Run"
passthrough = false
double_dash = true
no_subcommands = true
equals = ["--regexp"]
aliases = ["tool r"]
output = { json = { flag = "--json", fields = ["id"] } }
args = [
  { one = { name = "A", kind = "literal", arity = "one" } },
  { one_of = [{ name = "B", kind = "file" }, { name = "C", kind = { choice = ["x"] } }] },
]
fixed = [
  { flag = "--quiet" },
  { flag = "--dir", value = { directory = "/srv/project" } },
  { flag = "--count", value = { number = 3 } },
]
flags = [
  { name = "-e, --regexp", value = { name = "P", kind = "literal", default = "x" }, arity = "many", description = "Pattern" },
]
"#;

fn mcptools(args: &[&str]) -> Output {
    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_mcptools"))
        .args(args)
        .env("HOME", home.path())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("MCPTOOLS_CONFIG")
        .output()
        .unwrap()
}

fn check(text: &str) -> (Option<i32>, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tool.toml");
    let project = dir.path().to_str().unwrap();
    std::fs::write(&file, text.replace("/srv/project", project)).unwrap();
    let output = mcptools(&["cli", "check", file.to_str().unwrap()]);
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn full() -> Value {
    serde_json::to_value(CliFile::from_toml(FULL).unwrap()).unwrap()
}

fn schema() -> Value {
    let output = mcptools(&["cli", "schema"]);
    assert_eq!(output.status.code(), Some(0));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cli_check_accepts_a_reviewed_file() {
    let (code, stdout, stderr) = check(FULL);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("1 enabled, 0 disabled"), "{stdout}");
}

#[test]
fn cli_check_names_the_field_that_does_not_parse() {
    let (code, stdout, stderr) = check(&FULL.replace("\"write\"", "\"maybe\""));
    assert_eq!(code, Some(1), "{stdout}");
    assert_eq!(stdout, "");
    assert!(stderr.contains("line 10"), "{stderr}");
    assert!(stderr.contains("unknown variant `maybe`"), "{stderr}");
}

#[test]
fn cli_check_lists_every_field_that_fails_review() {
    let text = FULL
        .replace("passthrough = false", "passthrough = true")
        .replace("kind = \"file\"", "kind = \"path\"");
    let (code, _, stderr) = check(&text);
    assert_eq!(code, Some(1), "{stderr}");
    for field in [
        "commands.\"tool run\".passthrough: ",
        "commands.\"tool run\".args[1][0].kind: ",
    ] {
        assert!(stderr.contains(field), "{stderr}");
    }
}

#[test]
fn cli_check_fails_on_a_missing_file() {
    let output = mcptools(&["cli", "check", "/nonexistent/tool.toml"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("/nonexistent/tool.toml"));
}

#[test]
fn cli_check_resolves_the_sandbox_and_its_paths() {
    let cwd = "cwd = \"/srv/project\"";
    let fixed = "directory = \"/srv/project\"";
    for (from, to, field) in [
        (cwd, "cwd = \"/\"", "sandbox.cwd: "),
        (cwd, "cwd = \"/srv/project/none\"", "sandbox.cwd: "),
        (
            "[\"/srv/project\"]",
            "[\"/srv/project/none\"]",
            "sandbox.allowed_roots: ",
        ),
        (
            fixed,
            "directory = \"/\"",
            "commands.\"tool run\".fixed[1].value: ",
        ),
    ] {
        assert!(FULL.contains(from), "{from}");
        let (code, stdout, stderr) = check(&FULL.replace(from, to));
        assert_eq!(code, Some(1), "{to}: {stdout}");
        assert!(stderr.contains(field), "{stderr}");
    }
}

struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    fn new(profile: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        std::fs::create_dir_all(path("config/cli")).unwrap();
        std::fs::create_dir_all(path("project/src")).unwrap();
        std::fs::create_dir(path("private-target")).unwrap();
        std::fs::write(path("project/a.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(path("private-target"), path("project/link")).unwrap();
        let project = path("project");
        let text = profile.replace("/srv/project", project.to_str().unwrap());
        std::fs::write(path("config/cli/tool.toml"), text).unwrap();
        Self { dir }
    }

    fn real(&self, name: &str) -> String {
        let path = self.dir.path().canonicalize().unwrap().join(name);
        path.to_str().unwrap().to_string()
    }

    fn argv(&self, command: &[&str], input: &Value) -> (Option<i32>, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_mcptools"))
            .args(["cli", "argv"])
            .args(command)
            .args(["--input", &input.to_string()])
            .env("HOME", self.dir.path())
            .env_remove("XDG_CONFIG_HOME")
            .env(
                "MCPTOOLS_CONFIG",
                self.dir.path().join("config/config.toml"),
            )
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn refused(&self, command: &[&str], input: &Value) -> String {
        let (code, stdout, stderr) = self.argv(command, input);
        assert_eq!(code, Some(1), "{stdout}");
        assert_eq!(stdout, "");
        stderr
    }
}

#[test]
fn cli_argv_prints_the_exact_arguments_for_a_name_or_alias() {
    let project = Project::new(FULL);
    let input = json!({ "regexp": ["-foo"], "A": "-a", "B": "a.txt" });
    let expected = json!([
        "tool",
        "run",
        "--quiet",
        "--dir",
        project.real("project"),
        "--count",
        "3",
        "--regexp=-foo",
        "--",
        "-a",
        project.real("project/a.txt"),
    ]);
    for command in [["tool", "run"], ["tool", "r"]] {
        let (code, stdout, stderr) = project.argv(&command, &input);
        assert_eq!(code, Some(0), "{stderr}");
        assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap(), expected);
    }
}

#[cfg(unix)]
#[test]
fn cli_argv_refuses_paths_that_leave_the_project() {
    let project = Project::new(&FULL.replace("kind = \"file\"", "kind = \"directory\""));
    for path in ["../x", "/", "link", "none", "a.txt"] {
        let stderr = project.refused(&["tool", "run"], &json!({ "A": "a", "B": path }));
        assert!(stderr.contains("B: "), "{path}: {stderr}");
        assert!(!stderr.contains("private-target"), "{path}: {stderr}");
    }
}

#[test]
fn cli_argv_refuses_commands_and_files_that_check_refuses() {
    let input = json!({ "A": "a", "C": "x" });
    let run = ["tool", "run"];
    let project = Project::new(FULL);
    assert!(project
        .refused(&["tool", "walk"], &input)
        .contains("no such command"));
    assert!(project
        .refused(&["other"], &input)
        .contains("cli/other.toml"));
    let disabled = Project::new(&FULL.replace("\"write\"", "\"disabled\""));
    assert!(disabled.refused(&run, &input).contains("disabled"));
    let other_command = "\n[commands.\"tool bad\"]\nexposure = \"write\"\npassthrough = true\n";
    let unreviewed = Project::new(&format!("{FULL}{other_command}"));
    assert!(unreviewed
        .refused(&run, &input)
        .contains("commands.\"tool bad\".passthrough: "));
}

#[test]
fn cli_argv_names_the_argument_that_fails() {
    let project = Project::new(FULL);
    for (input, message) in [
        (json!({ "A": "a", "C": "y" }), "C: must be one of: x"),
        (json!({ "A": "a", "C": "x", "pre": 1 }), "pre: unknown"),
        (
            json!({ "A": "a", "C": "x", "quiet": false }),
            "quiet: is fixed",
        ),
        (json!({ "C": "x" }), "A: is required"),
    ] {
        let stderr = project.refused(&["tool", "run"], &input);
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn cli_schema_accepts_what_the_types_accept() {
    let validator = jsonschema::validator_for(&schema()).unwrap();
    let instance = full();
    let errors: Vec<String> = validator
        .iter_errors(&instance)
        .map(|error| error.to_string())
        .collect();
    assert_eq!(errors, Vec::<String>::new());
}

#[test]
fn cli_schema_and_types_reject_the_same_mistakes() {
    let validator = jsonschema::validator_for(&schema()).unwrap();
    for (pointer, value) in [
        ("/version", Value::Null),
        ("/headline", json!("x")),
        ("/sandbox/allowed_roots", json!([])),
        ("/sandbox/extra", json!(1)),
        ("/commands/tool run/exposure", json!("maybe")),
        ("/commands/tool run/headline", json!("x")),
        ("/commands/tool run/fixed/0/extra", json!("x")),
        ("/commands/tool run/flags/0/extra", json!("x")),
        ("/commands/tool run/flags/0/value/kind", json!("url")),
        ("/commands/tool run/fixed/2/value", json!({ "number": "3" })),
    ] {
        let mut instance = full();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let parent = instance.pointer_mut(parent).unwrap();
        if value.is_null() {
            parent.as_object_mut().unwrap().remove(key);
        } else {
            parent[key] = value;
        }
        assert!(
            serde_json::from_value::<CliFile>(instance.clone()).is_err(),
            "types accept {pointer}"
        );
        assert!(!validator.is_valid(&instance), "schema accepts {pointer}");
    }
}

#[test]
fn cli_schema_lists_exactly_the_command_fields() {
    let file = CliFile::from_toml(FULL).unwrap();
    let command = serde_json::to_value(file.commands().values().next().unwrap()).unwrap();
    let keys = |value: &Value| {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    let schema = schema();
    let properties = &schema["$defs"]["CliCommand"]["properties"];
    assert_eq!(keys(properties), keys(&command));
}

#[test]
fn cli_check_accepts_the_documented_rex_file() {
    let docs = include_str!("../../../.claude/context/cli.md");
    let example = docs
        .split("```toml\n")
        .filter_map(|block| block.split("```").next())
        .find(|block| block.starts_with("binary = \"rex\""))
        .expect("a rex example in cli.md");
    for command in [
        "rex ls",
        "rex block ls",
        "rex capture",
        "rex send",
        "rex send-key",
        "rex split",
        "rex api call session.new_layer",
    ] {
        assert!(
            example.contains(&format!("[commands.\"{command}\"]")),
            "{command}"
        );
    }
    let (code, stdout, stderr) = check(example);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("7 enabled, 0 disabled"), "{stdout}");
}

#[test]
fn cli_schema_describes_the_restriction_opt_in() {
    let schema = schema();
    let field = &schema["$defs"]["CliCommand"]["properties"]["allow_restricted"];
    assert_eq!(field["type"], "boolean", "{field}");
    assert_eq!(field["default"], false, "{field}");
}

#[test]
fn cli_schema_and_types_agree_on_the_version_arguments() {
    let validator = jsonschema::validator_for(&schema()).unwrap();
    for (arguments, expected) in [
        (json!(["version"]), true),
        (json!(["--version"]), true),
        (json!(["-version"]), true),
        (json!(["-V"]), true),
        (json!(["-v", "--short"]), true),
        (json!([]), false),
        (json!(["delete"]), false),
        (json!(["--help"]), false),
        (json!(["version", "all"]), false),
        (json!(["version", ""]), false),
        (json!(["version", "-a\u{0}"]), false),
        (json!("version"), false),
    ] {
        let mut instance = full();
        instance["version_args"] = arguments.clone();
        let loaded = serde_json::from_value::<CliFile>(instance.clone());
        assert_eq!(loaded.is_ok(), expected, "types: {arguments} {loaded:?}");
        assert_eq!(
            validator.is_valid(&instance),
            expected,
            "schema: {arguments}"
        );
    }
}
