use mcptools_core::cli::{
    check_file, parse_invocation, to_argv, CheckedFile, CliFile, CommandPath, InputReason,
    InvocationError, ValueError,
};
use mcptools_core::confine::{FileType, PathError, PathFacts};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Facts;

impl PathFacts for Facts {
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, PathError> {
        let path: PathBuf = path.components().collect();
        match path.to_str() {
            Some("/srv/project/escape") => Ok("/etc/secret-target".into()),
            Some(text) if text.ends_with("missing") => Err(PathError::Missing),
            _ => Ok(path),
        }
    }

    fn file_type(&self, path: &Path) -> Result<FileType, PathError> {
        Ok(match path.extension() {
            Some(_) => FileType::File,
            None => FileType::Directory,
        })
    }
}

fn load(command: &str, body: &str) -> CliFile {
    let binary = command.split(' ').next().unwrap();
    let text = format!(
        r#"
binary = "{binary}"
version = "1"
[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"
[commands."{command}"]
exposure = "read_only"
{body}
"#
    );
    CliFile::from_toml(&text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn checked(command: &str, body: &str) -> CheckedFile {
    check_file(&load(command, body), &Facts).unwrap_or_else(|errors| panic!("{errors}"))
}

fn call(command: &str, body: &str, input: Value) -> Result<Vec<String>, InvocationError> {
    let checked = checked(command, body);
    let (roots, cwd) = checked.sandbox.expect("resolved sandbox");
    parse_invocation(&checked.profiles[0], &input, &roots, &cwd, &Facts).map(|invocation| {
        to_argv(&invocation)
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    })
}

fn assert_argv(command: &str, body: &str, input: Value, expected: &[&str]) {
    assert_eq!(call(command, body, input).unwrap(), expected);
}

fn assert_refused(command: &str, body: &str, input: Value, argument: &str, reason: InputReason) {
    assert_eq!(
        call(command, body, input.clone()),
        Err(InvocationError {
            argument: argument.to_string(),
            reason
        }),
        "{input}"
    );
}

const RG: &str = r#"
double_dash = true
equals = ["--regexp", "--offset"]
fixed = [
  { flag = "--no-config" },
  { flag = "--color", value = { choice = "never" } },
  { flag = "-R, --repo", value = { literal = "o/r" } },
  { flag = "--ignore-file", value = { file = "ignore.txt" } },
]
flags = [
  { name = "-e, --regexp", value = { name = "P", kind = "literal" }, arity = "many" },
  { name = "-f, --file", value = { name = "F", kind = "file" } },
  { name = "--offset", value = { name = "N", kind = "number" } },
  { name = "-m", value = { name = "N", kind = "number" } },
  { name = "--sort", value = { name = "S", kind = { choice = ["path", "size"] } } },
  { name = "-g, --glob", value = { name = "G", kind = "literal" }, arity = "many" },
  { name = "-i, --ignore-case" },
]
args = [{ one = { name = "PATH", kind = "directory", arity = "many" } }]
"#;

const FIXED: [&str; 8] = [
    "rg",
    "--no-config",
    "--color",
    "never",
    "--repo",
    "o/r",
    "--ignore-file",
    "/srv/project/ignore.txt",
];

fn assert_rg(input: Value, rest: &[&str]) {
    assert_argv("rg", RG, input, &[&FIXED[..], rest].concat());
}

fn refuse_rg(input: Value, argument: &str, reason: InputReason) {
    assert_refused("rg", RG, input, argument, reason);
}

#[test]
fn argv_starts_with_the_command_and_every_fixed_flag() {
    assert_rg(json!({}), &[]);
    assert_rg(
        json!({ "sort": "size", "i": true, "m": 3 }),
        &["-m", "3", "--sort", "size", "--ignore-case"],
    );
    assert_rg(json!({ "ignore-case": false, "PATH": [] }), &[]);
    assert_argv(
        "gh pr list",
        "aliases = [\"gh pr ls\"]",
        json!({}),
        &["gh", "pr", "list"],
    );
}

#[test]
fn attached_values_may_start_with_a_dash_and_stay_one_element() {
    assert_rg(json!({ "regexp": ["-foo"] }), &["--regexp=-foo"]);
    assert_rg(json!({ "e": ["-foo"] }), &["--regexp=-foo"]);
    assert_rg(json!({ "offset": -2 }), &["--offset=-2"]);
}

#[test]
fn separate_values_must_not_start_with_a_dash() {
    refuse_rg(json!({ "glob": ["-x"] }), "glob", InputReason::LeadingDash);
    refuse_rg(json!({ "g": ["-x"] }), "g", InputReason::LeadingDash);
    refuse_rg(json!({ "m": -2 }), "m", InputReason::LeadingDash);
    refuse_rg(
        json!({ "file": "-a.txt" }),
        "file",
        InputReason::LeadingDash,
    );
}

#[test]
fn repeated_values_repeat_the_flag() {
    assert_rg(
        json!({ "regexp": ["a", "b"], "glob": ["*.rs", "*.md"], "PATH": ["src", "docs"] }),
        &[
            "--regexp=a",
            "--regexp=b",
            "--glob",
            "*.rs",
            "--glob",
            "*.md",
            "--",
            "/srv/project/src",
            "/srv/project/docs",
        ],
    );
    refuse_rg(
        json!({ "regexp": "a" }),
        "regexp",
        InputReason::WrongType("a list"),
    );
}

#[test]
fn an_optional_value_may_be_left_out() {
    let body = r#"
equals = ["--color"]
flags = [{ name = "--color", arity = "optional", value = { name = "W", kind = { choice = ["always"] } } }]
"#;
    assert_argv("tool", body, json!({ "color": true }), &["tool", "--color"]);
    assert_argv(
        "tool",
        body,
        json!({ "color": "always" }),
        &["tool", "--color=always"],
    );
}

const TEXT: &str = r#"
no_subcommands = true
args = [{ one = { name = "TEXT", kind = "literal" } }]
"#;

#[test]
fn option_like_positionals_need_a_double_dash() {
    let supported = format!("double_dash = true\n{TEXT}");
    assert_argv(
        "tool",
        &supported,
        json!({ "TEXT": "-x" }),
        &["tool", "--", "-x"],
    );
    assert_argv("tool", TEXT, json!({ "TEXT": "x" }), &["tool", "x"]);
    assert_refused(
        "tool",
        TEXT,
        json!({ "TEXT": "-x" }),
        "TEXT",
        InputReason::LeadingDash,
    );
}

#[test]
fn unlisted_choices_and_wrong_types_are_refused() {
    refuse_rg(
        json!({ "sort": "date" }),
        "sort",
        InputReason::UnlistedChoice("path, size".to_string()),
    );
    refuse_rg(json!({ "sort": 1 }), "sort", InputReason::WrongType("text"));
    refuse_rg(
        json!({ "m": "3" }),
        "m",
        InputReason::WrongType("a whole number"),
    );
    refuse_rg(
        json!({ "m": 1.5 }),
        "m",
        InputReason::WrongType("a whole number"),
    );
    refuse_rg(
        json!({ "i": "yes" }),
        "i",
        InputReason::WrongType("`true` or `false`"),
    );
    refuse_rg(json!([]), "input", InputReason::NotAnObject);
    refuse_rg(
        json!({ "glob": ["a\0b"] }),
        "glob",
        InputReason::Value(ValueError::Nul),
    );
}

#[test]
fn unknown_fields_raw_switches_and_double_spellings_are_refused() {
    for key in ["pre", "--regexp", "-e", "regexp=x", "P"] {
        refuse_rg(json!({ key: ["x"] }), key, InputReason::Unknown);
    }
    refuse_rg(
        json!({ "e": ["a"], "regexp": ["b"] }),
        "regexp",
        InputReason::Conflict("e".to_string()),
    );
}

#[test]
fn fixed_flags_cannot_be_overridden_by_any_spelling() {
    for key in ["repo", "R", "--repo", "-R", "color", "no-config"] {
        refuse_rg(json!({ key: "x" }), key, InputReason::Fixed);
    }
}

#[test]
fn positionals_are_required_exclusive_and_never_shift() {
    assert_refused("tool", TEXT, json!({}), "TEXT", InputReason::Missing);
    let either = r#"
no_subcommands = true
args = [{ one_of = [{ name = "ID", kind = "number" }, { name = "NAME", kind = "literal" }] }]
"#;
    assert_argv("tool", either, json!({ "NAME": "x" }), &["tool", "x"]);
    assert_refused(
        "tool",
        either,
        json!({}),
        "ID or NAME",
        InputReason::Missing,
    );
    assert_refused(
        "tool",
        either,
        json!({ "ID": 1, "NAME": "x" }),
        "NAME",
        InputReason::Conflict("ID".to_string()),
    );
    let optional = r#"
args = [
  { one = { name = "pattern", kind = "literal", arity = "optional" } },
  { one = { name = "path", kind = "directory", arity = "many" } },
]
"#;
    assert_argv(
        "fd",
        optional,
        json!({ "pattern": "x", "path": ["src"] }),
        &["fd", "x", "/srv/project/src"],
    );
    assert_refused(
        "fd",
        optional,
        json!({ "path": ["src"] }),
        "pattern",
        InputReason::MissingBefore("path".to_string()),
    );
}

#[test]
fn paths_are_confined_and_errors_never_show_the_target() {
    assert_rg(
        json!({ "file": "sub/p.txt" }),
        &["--file", "/srv/project/sub/p.txt"],
    );
    for (path, error) in [
        ("../x", PathError::InvalidComponent),
        ("/etc", PathError::OutsideRoot),
        ("escape", PathError::OutsideRoot),
        ("missing", PathError::Missing),
        ("a.txt", PathError::WrongKind),
    ] {
        let refused = call("rg", RG, json!({ "PATH": ["src", path] })).unwrap_err();
        assert_eq!(refused.argument, "PATH");
        assert_eq!(refused.reason, InputReason::Value(ValueError::Path(error)));
        assert!(!refused.to_string().contains("secret-target"), "{refused}");
    }
}

#[test]
fn gh_values_are_checked_on_every_call() {
    let view = r#"
double_dash = true
args = [{ one = { name = "ID", kind = "number", arity = "optional" } }]
"#;
    assert_argv(
        "gh pr view",
        view,
        json!({ "ID": 7 }),
        &["gh", "pr", "view", "--", "7"],
    );
    for id in [0, -7] {
        assert_refused(
            "gh pr view",
            view,
            json!({ "ID": id }),
            "ID",
            InputReason::NotPositive,
        );
    }
    let api = r#"
flags = [{ name = "-f, --raw-field", value = { name = "F", kind = "literal" }, arity = "many" }]
"#;
    assert_argv(
        "gh api",
        api,
        json!({ "raw-field": ["a=b@c"] }),
        &["gh", "api", "--raw-field", "a=b@c"],
    );
    for field in ["a=@/etc/passwd", "@x"] {
        assert_refused(
            "gh api",
            api,
            json!({ "raw-field": [field] }),
            "raw-field",
            InputReason::FileField,
        );
    }
}

fn check_errors(command: &str, body: &str) -> Vec<String> {
    match check_file(&load(command, body), &Facts) {
        Ok(_) => Vec::new(),
        Err(errors) => errors.as_slice().iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn check_file_confines_fixed_and_default_paths() {
    let body = r#"
fixed = [{ flag = "--a", value = { file = "/etc/x.txt" } }, { flag = "--b", value = { directory = "src" } }]
flags = [
  { name = "--c", value = { name = "C", kind = "directory", default = "missing" } },
  { name = "--d", value = { name = "D", kind = "directory", default = "." } },
]
"#;
    let outside = "does not exist inside the allowed roots";
    assert_eq!(
        check_errors("tool", body),
        [
            format!("commands.\"tool\".fixed[0].value: {outside}"),
            format!("commands.\"tool\".flags[0].value.default: {outside}"),
        ]
    );
}

#[test]
fn check_file_refuses_input_names_that_collide() {
    let errors = check_errors(
        "tool",
        r#"
flags = [{ name = "-p, --path" }, { name = "-p" }]
args = [{ one = { name = "path", kind = "file" } }]
"#,
    );
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].starts_with("commands.\"tool\".flags[1]: "));
    assert!(errors[1].starts_with("commands.\"tool\".args[0]: "));
}

#[test]
fn check_file_reports_sandbox_and_review_errors_together() {
    let text = |roots: &str, cwd: &str| {
        format!(
            "binary = \"tool\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"{roots}\"]\ncwd = \"{cwd}\"\n[commands.tool]\nexposure = \"write\"\npassthrough = true\n"
        )
    };
    for (roots, cwd, field) in [
        ("relative", "/srv/project", "sandbox.allowed_roots"),
        ("/srv/missing", "/srv/project", "sandbox.allowed_roots"),
        ("/srv/project", "/etc", "sandbox.cwd"),
        ("/srv/project", "/srv/project/missing", "sandbox.cwd"),
    ] {
        let file = CliFile::from_toml(&text(roots, cwd)).unwrap();
        let errors = check_file(&file, &Facts).unwrap_err();
        let fields: Vec<&str> = errors.as_slice().iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, [field, "commands.\"tool\".passthrough"]);
    }
}

#[test]
fn aliases_resolve_only_to_the_command_that_declares_them() {
    let file = load("gh pr list", "aliases = [\"gh pr ls\"]");
    let path = |text: &str| CommandPath::parse(text).unwrap();
    let list = path("gh pr list");
    assert_eq!(file.resolve(&path("gh pr ls")), Some(&list));
    assert_eq!(file.resolve(&list), Some(&list));
    assert_eq!(file.resolve(&path("gh pr l")), None);
}

#[test]
fn ffprobe_calls_need_an_input_file() {
    let fixed = |extra: &str| {
        format!(
            r#"
fixed = [
  {{ flag = "-protocol_whitelist", value = {{ literal = "file" }} }},
  {{ flag = "-format_whitelist", value = {{ literal = "mov" }} }},
  {extra}
]
"#
        )
    };
    let with = |body: &str| format!("{}{body}", fixed(""));
    let optional = with(
        r#"
flags = [{ name = "-show_entries", value = { name = "E", kind = "file" } }]
args = [{ one = { name = "INPUT", kind = "file", arity = "optional" } }]
"#,
    );
    let many = with(r#"args = [{ one = { name = "INPUT", kind = "file", arity = "many" } }]"#);
    let flag = with(r#"flags = [{ name = "-i", value = { name = "F", kind = "file" } }]"#);
    let flags =
        with(r#"flags = [{ name = "-i", value = { name = "F", kind = "file" }, arity = "many" }]"#);
    let accepted: Vec<String> = [
        (&optional, json!({})),
        (&optional, json!({ "show_entries": "a.mov" })),
        (&many, json!({})),
        (&many, json!({ "INPUT": [] })),
        (&flag, json!({})),
        (&flags, json!({ "i": [] })),
    ]
    .into_iter()
    .filter_map(|(body, input)| {
        let result = call("ffprobe", body, input.clone());
        let refused = matches!(&result, Err(error) if error.to_string() == "input: an `ffprobe` call needs an input file");
        (!refused).then(|| format!("{input} got: {result:?}"))
    })
    .collect();
    assert!(accepted.is_empty(), "{}", accepted.join("\n"));

    let start = [
        "ffprobe",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mov",
    ];
    let file = "/srv/project/a.mov";
    let fixed_input = fixed(r#"{ flag = "-i", value = { file = "a.mov" } }"#);
    for (body, input, rest) in [
        (&optional, json!({ "INPUT": "a.mov" }), &[file][..]),
        (&many, json!({ "INPUT": ["a.mov"] }), &[file]),
        (&flag, json!({ "i": "a.mov" }), &["-i", file]),
        (&fixed_input, json!({}), &["-i", file]),
    ] {
        assert_argv("ffprobe", body, input, &[&start[..], rest].concat());
    }
}
