use mcptools_core::cli::{
    review_file, review_profile, CliFile, CommandPath, FlagName, LongFlag, Reason, ValueForm,
};

const SANDBOX: &str = r#"
[sandbox]
allowed_roots = ["/srv/project"]
cwd = "/srv/project"
"#;

fn load(command: &str, exposure: &str, body: &str) -> CliFile {
    let binary = command.split(' ').next().expect("binary");
    let text = format!(
        "binary = \"{binary}\"\nversion = \"1\"\n{SANDBOX}\n[commands.\"{command}\"]\nexposure = \"{exposure}\"\n{body}\n"
    );
    CliFile::from_toml(&text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

fn failures(command: &str, body: &str) -> Vec<String> {
    review_file(&load(command, "read_only", body))
        .err()
        .map(|errors| errors.as_slice().iter().map(ToString::to_string).collect())
        .unwrap_or_default()
}

fn assert_rejected(cases: &[(&str, &str, &str)]) {
    let missed: Vec<String> = cases
        .iter()
        .filter_map(|(command, body, expected)| {
            let found = failures(command, body);
            (!found.iter().any(|line| line.contains(expected)))
                .then(|| format!("{command} | {body}\n  want: {expected}\n  got: {found:?}"))
        })
        .collect();
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

fn assert_accepted(cases: &[(&str, &str)]) {
    for (command, body) in cases {
        assert_eq!(failures(command, body), Vec::<String>::new(), "{body}");
    }
}

#[test]
fn enabled_commands_reject_unreviewed_fields() {
    assert_rejected(&[
        ("tool", "passthrough = true", "passthrough: enabled"),
        (
            "tool",
            r#"flags = [{ name = "--a" }, { name = "--b", value = { name = "X" } }]"#,
            r#"commands."tool".flags[1].value.kind: text is not reviewed"#,
        ),
        (
            "tool",
            r#"flags = [{ name = "--b", value = { name = "X", kind = "path" } }]"#,
            "flags[0].value.kind: path is not reviewed",
        ),
        (
            "tool",
            r#"args = [{ one = { name = "X" } }]"#,
            "args[0].kind: text is not reviewed",
        ),
        (
            "tool",
            r#"args = [{ one_of = [{ name = "N", kind = "number" }, { name = "X", kind = "path" }] }]"#,
            "args[0][1].kind: path is not reviewed",
        ),
        (
            "tool",
            r#"fixed = [{ flag = "--b", value = { free = "x" } }]"#,
            "fixed[0].value: text is not reviewed",
        ),
        (
            "tool",
            r#"fixed = [{ flag = "--b", value = { path = "/srv/project/x" } }]"#,
            "fixed[0].value: path is not reviewed",
        ),
    ]);
}

#[test]
fn every_failing_field_is_reported() {
    let found = failures(
        "rg",
        r#"
passthrough = true
fixed = [{ flag = "--no-config" }]
flags = [{ name = "--pre", value = { name = "CMD" } }]
args = [{ one = { name = "PATTERN" } }]
"#,
    );
    assert_eq!(found.len(), 4, "{found:?}");
}

#[test]
fn enabled_commands_need_a_sandbox_and_disabled_ones_do_not() {
    let text = |exposure: &str| {
        format!("binary = \"tool\"\nversion = \"1\"\n[commands.tool]\nexposure = \"{exposure}\"\n")
    };
    let review = |exposure| review_file(&CliFile::from_toml(&text(exposure)).expect("load"));
    assert_eq!(review("disabled").expect("disabled").len(), 0);
    let errors = review("write").expect_err("no sandbox");
    assert_eq!(errors.as_slice()[0].field, "sandbox");
    assert_eq!(errors.as_slice()[0].reason, Reason::MissingSandbox);
}

#[test]
fn disabled_commands_load_with_banned_and_unreviewed_fields() {
    let file = load(
        "fd",
        "disabled",
        "passthrough = true\nflags = [{ name = \"-x, --exec\", value = { name = \"cmd\" } }]",
    );
    assert_eq!(review_file(&file).expect("disabled"), []);
}

#[test]
fn disabled_and_unknown_commands_have_no_profile() {
    let file = load("tool run", "disabled", "");
    for (command, reason) in [
        ("tool run", Reason::Disabled),
        ("tool walk", Reason::UnknownCommand),
    ] {
        let errors =
            review_profile(&file, &CommandPath::parse(command).expect(command)).expect_err(command);
        assert_eq!(errors.as_slice()[0].reason, reason);
    }
}

#[test]
fn fd_row() {
    let ban = "is never allowed for `fd`";
    assert_rejected(&[
        ("fd", r#"flags = [{ name = "-x" }]"#, ban),
        ("fd", r#"flags = [{ name = "-X, --exec-batch" }]"#, ban),
        ("fd", r#"flags = [{ name = "--dereference" }]"#, ban),
        ("fd", r#"fixed = [{ flag = "--follow" }]"#, ban),
        ("fd", r#"flags = [{ name = "-l" }]"#, ban),
        (
            "fd",
            r#"fixed = [{ flag = "--base-directory", value = { directory = "/srv/project" } }]"#,
            ban,
        ),
        ("fd", r#"flags = [{ name = "-Hx" }]"#, ban),
        (
            "FD",
            r#"flags = [{ name = "-x" }]"#,
            "is never allowed for `FD`",
        ),
        (
            "fd",
            r#"flags = [{ name = "--ignore-file", value = { name = "P", kind = "literal" } }]"#,
            "flags[0].value.kind: must be an existing `file`",
        ),
        (
            "fd",
            r#"fixed = [{ flag = "--search-path", value = { literal = "/etc" } }]"#,
            "fixed[0].value: must be an existing `directory`",
        ),
        (
            "fd",
            r#"args = [{ one = { name = "pattern", kind = "literal" } }, { one = { name = "path", kind = "literal", arity = "many" } }]"#,
            "args[1].kind: must be a `file` or `directory`",
        ),
    ]);
    assert_accepted(&[(
        "fd",
        r#"
double_dash = true
flags = [
  { name = "--search-path", value = { name = "P", kind = "directory" }, arity = "many" },
  { name = "--ignore-file", value = { name = "P", kind = "file" } },
  { name = "-H, --hidden" },
]
args = [{ one = { name = "pattern", kind = "literal" } }, { one = { name = "path", kind = "directory", arity = "many" } }]
"#,
    )]);
}

#[test]
fn rg_row() {
    let ban = "is never allowed for `rg`";
    assert_rejected(&[
        ("rg", r#"flags = [{ name = "-L" }]"#, ban),
        ("rg", r#"flags = [{ name = "-z, --search-zip" }]"#, ban),
        (
            "rg",
            r#"fixed = [{ flag = "--pre", value = { literal = "cat" } }]"#,
            ban,
        ),
        ("rg", r#"flags = [{ name = "--hostname-bin" }]"#, ban),
        (
            "rg",
            r#"flags = [{ name = "-f", value = { name = "P", kind = "literal" } }]"#,
            "must be an existing `file`",
        ),
        (
            "rg",
            r#"flags = [{ name = "--ignore-file" }]"#,
            "must be an existing `file`",
        ),
        (
            "rg",
            r#"
flags = [{ name = "-e, --regexp", value = { name = "P", kind = "literal" } }]
args = [{ one = { name = "PATTERN", kind = "literal" } }]
"#,
            "args[0].kind: must be a `file` or `directory`",
        ),
    ]);
    assert_accepted(&[(
        "rg",
        r#"
equals = ["--regexp"]
fixed = [{ flag = "--no-config" }]
flags = [
  { name = "-e, --regexp", value = { name = "P", kind = "literal" } },
  { name = "-f, --file", value = { name = "P", kind = "file" } },
]
args = [{ one = { name = "PATH", kind = "directory" } }]
"#,
    )]);
}

#[test]
fn gh_row() {
    let ban = "is never allowed for `gh`";
    assert_rejected(&[
        ("gh auth token", "", ban),
        ("gh auth secret", r#"aliases = ["gh auth token"]"#, ban),
        (
            "gh auth",
            r#"args = [{ one = { name = "X", kind = { choice = ["token"] } } }]"#,
            ban,
        ),
        ("gh pr view", r#"flags = [{ name = "-w, --web" }]"#, ban),
        ("gh pr view", r#"fixed = [{ flag = "-w" }]"#, ban),
        (
            "gh pr view",
            r#"output = { json = { flag = "--web" } }"#,
            ban,
        ),
        (
            "gh pr view",
            r#"flags = [{ name = "-R", value = { name = "R", kind = "literal" } }]"#,
            "only the operator may set `-R`",
        ),
        (
            "gh pr view",
            r#"args = [{ one = { name = "ID", kind = "literal" } }]"#,
            "args[0].kind: must be a `number`",
        ),
        (
            "gh issue show",
            r#"
aliases = ["gh issue view"]
args = [{ one = { name = "ID", kind = { choice = ["main"] } } }]
"#,
            "args[0].kind: must be a `number`",
        ),
        (
            "gh pr diff",
            r#"args = [{ one = { name = "ID", kind = "literal" } }]"#,
            "args[0].kind: must be a number, choice or path; text could be a URL",
        ),
        (
            "gh api",
            r#"flags = [{ name = "--input", value = { name = "F", kind = "file" } }]"#,
            ban,
        ),
        (
            "gh api",
            r#"flags = [{ name = "-F, --field", value = { name = "F", kind = "literal" } }]"#,
            "only the operator may set `-F`",
        ),
        (
            "gh api",
            r#"fixed = [{ flag = "--field", value = { literal = "body=@/etc/passwd" } }]"#,
            "`=@file` is never allowed",
        ),
        (
            "gh api",
            r#"flags = [{ name = "-f", value = { name = "F", kind = "literal", default = "@x" } }]"#,
            "`=@file` is never allowed",
        ),
        (
            "gh pr comment",
            r#"flags = [{ name = "--body-file", value = { name = "F", kind = "literal" } }]"#,
            "must be an existing `file`",
        ),
    ]);
    assert_accepted(&[(
        "gh pr view",
        r#"
fixed = [{ flag = "-R", value = { literal = "owner/repo" } }]
args = [{ one = { name = "ID", kind = "number" } }]
"#,
    )]);
}

const FFPROBE_FIXED: &str = r#"
fixed = [
  { flag = "-protocol_whitelist", value = { literal = "file" } },
  { flag = "-format_whitelist", value = { literal = "mov,mp4,matroska" } },
]
"#;

const FFPROBE_INPUT: &str = r#"args = [{ one = { name = "INPUT", kind = "file" } }]"#;

#[test]
fn ffprobe_row() {
    let with = |extra: &str| format!("{FFPROBE_FIXED}{FFPROBE_INPUT}\n{extra}");
    let fixed = |from: &str, to: &str| {
        assert!(FFPROBE_FIXED.contains(from), "{from}");
        format!("{}{FFPROBE_INPUT}", FFPROBE_FIXED.replace(from, to))
    };
    let not_reviewed = "is not a reviewed `ffprobe` flag";
    let cases = [
        (
            fixed("-protocol_whitelist", "-hide_banner"),
            "`-protocol_whitelist` must be fixed",
        ),
        (
            fixed("-format_whitelist", "-hide_banner"),
            "`-format_whitelist` must be fixed",
        ),
        (
            fixed("\"file\"", "\"file,http\""),
            "fixed[0].value: must be `file`",
        ),
        (
            fixed("matroska", "concat"),
            "fixed[1].value: must be a list of reviewed formats",
        ),
        (
            fixed("matroska", "hls"),
            "fixed[1].value: must be a list of reviewed formats",
        ),
        (
            fixed(
                "]\n",
                "  { flag = \"-format_whitelist\", value = { literal = \"dash\" } },\n]\n",
            ),
            "fixed[2].value: must be a list of reviewed formats",
        ),
        (
            fixed(
                "]\n",
                "  { flag = \"-f\", value = { choice = \"concat\" } },\n]\n",
            ),
            "fixed[2].value: must be a list of reviewed formats",
        ),
        (fixed("]\n", "  { flag = \"-report\" },\n]\n"), not_reviewed),
        (
            with(r#"flags = [{ name = "-f", value = { name = "F", kind = "literal" } }]"#),
            "only the operator may set `-f`",
        ),
        (with(r#"flags = [{ name = "-o" }]"#), not_reviewed),
        (with(r#"flags = [{ name = "--report" }]"#), not_reviewed),
        (with(r#"flags = [{ name = "-graph_file" }]"#), not_reviewed),
        (
            with(r#"flags = [{ name = "-enable_drefs" }]"#),
            not_reviewed,
        ),
        (
            format!(
                "{FFPROBE_FIXED}args = [{{ one = {{ name = \"INPUT\", kind = \"literal\" }} }}]"
            ),
            "args[0].kind: must be an existing `file`",
        ),
        (
            FFPROBE_FIXED.to_string(),
            "args: must be an existing `file`",
        ),
    ];
    let cases: Vec<(&str, &str, &str)> = cases
        .iter()
        .map(|(body, expected)| ("ffprobe", body.as_str(), *expected))
        .collect();
    assert_rejected(&cases);
    assert_accepted(&[(
        "ffprobe",
        &with(r#"flags = [{ name = "-show_streams" }, { name = "-show_format" }]"#),
    )]);
}

#[test]
fn ffmpeg_row() {
    assert_rejected(&[
        (
            "ffmpeg",
            r#"flags = [{ name = "-y" }]"#,
            "flags[0]: `-y` is never allowed for `ffmpeg`",
        ),
        ("ffmpeg", "", "no `ffmpeg` operation is reviewed"),
    ]);
}

const REX_FIXED: &str = r#"
equals = ["--autostart"]
fixed = [{ flag = "--autostart", value = { choice = "false" } }]
"#;

#[test]
fn rex_row() {
    let with = |extra: &str| format!("{REX_FIXED}{extra}");
    let ban = "is never allowed for `rex`";
    let server = with(r#"flags = [{ name = "-S" }]"#);
    let alias = with(r#"aliases = ["rex cp"]"#);
    let truthy = REX_FIXED.replace("\"false\"", "\"true\"");
    let separate = REX_FIXED.replace("equals = [\"--autostart\"]", "");
    let root = with(r#"args = [{ one = { name = "C", kind = "literal" } }]"#);
    assert_rejected(&[
        ("rex do", REX_FIXED, ban),
        ("rex cp", REX_FIXED, ban),
        ("rex open", REX_FIXED, ban),
        ("rex capture", REX_FIXED, ban),
        ("rex run", REX_FIXED, ban),
        ("rex block capture", REX_FIXED, ban),
        ("rex session copy", &alias, ban),
        ("rex session ls", &server, ban),
        ("rex", &root, ban),
        ("rex block", &root, ban),
        ("rex session ls", "", "`--autostart=false` must be fixed"),
        ("rex session ls", &truthy, "fixed[0].value: must be `false`"),
        (
            "rex session ls",
            &separate,
            "`--autostart=false` must be fixed",
        ),
        (
            "rex session ls",
            r#"flags = [{ name = "--autostart" }]"#,
            "only the operator may set `--autostart`",
        ),
    ]);
    assert_accepted(&[("rex session ls", REX_FIXED)]);
}

#[test]
fn value_forms_follow_the_equals_list() {
    let file = load(
        "tool",
        "write",
        r#"
equals = ["--regexp"]
flags = [
  { name = "-e, --regexp", value = { name = "P", kind = "literal" } },
  { name = "--glob", value = { name = "G", kind = "literal" } },
  { name = "--all" },
]
"#,
    );
    let profiles = review_file(&file).expect("reviewed");
    let forms: Vec<_> = profiles[0].value_forms().clone().into_iter().collect();
    let flag = |text| FlagName::parse(text).expect(text);
    assert_eq!(
        forms,
        [
            (flag("--glob"), ValueForm::Separate),
            (
                flag("-e, --regexp"),
                ValueForm::LongEquals(LongFlag::parse("regexp").expect("long"))
            ),
        ]
    );
}

#[test]
fn values_that_need_the_attached_form_require_it() {
    assert_rejected(&[
        (
            "tool",
            r#"equals = ["--missing"]"#,
            "equals[0]: must name a long flag",
        ),
        (
            "tool",
            "equals = [\"-e\"]\nflags = [{ name = \"-e\", value = { name = \"P\", kind = \"literal\" } }]",
            "equals[0]: must name a long flag",
        ),
        (
            "tool",
            "equals = [\"--all\"]\nflags = [{ name = \"--all\" }]",
            "equals[0]: must name a long flag",
        ),
        (
            "tool",
            r#"flags = [{ name = "--color", arity = "optional", value = { name = "W", kind = "literal" } }]"#,
            "flags[0]: an optional value must be attached",
        ),
        (
            "tool",
            r#"fixed = [{ flag = "--offset", value = { number = -2 } }]"#,
            "fixed[0].value: a value starting with `-`",
        ),
        (
            "tool",
            r#"fixed = [{ flag = "--offset", value = { literal = "-x" } }]"#,
            "fixed[0].value: a value starting with `-`",
        ),
    ]);
    assert_accepted(&[(
        "tool",
        "equals = [\"--offset\"]\nfixed = [{ flag = \"--offset\", value = { number = -2 } }]",
    )]);
}

#[test]
fn gh_auth_status_never_shows_the_token() {
    let ban = "is never allowed for `gh`";
    assert_rejected(&[
        (
            "gh auth status",
            r#"flags = [{ name = "-t, --show-token" }]"#,
            "flags[0]: `-t` is never allowed for `gh`",
        ),
        ("gh auth status", r#"flags = [{ name = "-t" }]"#, ban),
        (
            "gh auth status",
            r#"fixed = [{ flag = "--show-token" }]"#,
            "fixed[0]: `--show-token` is never allowed for `gh`",
        ),
        ("gh auth status", r#"fixed = [{ flag = "-t" }]"#, ban),
        (
            "gh auth state",
            r#"
aliases = ["gh auth status"]
flags = [{ name = "--show-token" }]
"#,
            ban,
        ),
    ]);
}

#[test]
fn gh_auth_status_without_the_token_flag_is_allowed() {
    assert_accepted(&[
        ("gh auth status", r#"flags = [{ name = "-a, --active" }]"#),
        (
            "gh pr list",
            r#"flags = [{ name = "-t", value = { name = "T", kind = "literal" } }]"#,
        ),
    ]);
}

#[test]
fn rex_commands_that_start_a_shell_are_banned() {
    let ban = "is never allowed for `rex`";
    let new_alias = format!("{REX_FIXED}aliases = [\"rex new\"]");
    let split_alias = format!("{REX_FIXED}aliases = [\"rex split\"]");
    let nested_alias = format!("{REX_FIXED}aliases = [\"rex window new\"]");
    assert_rejected(&[
        ("rex new", REX_FIXED, ban),
        ("rex split", REX_FIXED, ban),
        ("rex session new", REX_FIXED, ban),
        ("rex window new", REX_FIXED, ban),
        ("rex block new", REX_FIXED, ban),
        ("rex block split", REX_FIXED, ban),
        ("rex create", &new_alias, ban),
        ("rex divide", &split_alias, ban),
        ("rex window create", &nested_alias, ban),
    ]);
}

#[test]
fn disabled_commands_load_with_the_token_and_shell_bans() {
    for (command, body) in [
        (
            "gh auth status",
            r#"flags = [{ name = "-t, --show-token" }]"#,
        ),
        ("rex new", ""),
        ("rex split", ""),
        ("rex session new", ""),
    ] {
        let file = load(command, "disabled", body);
        assert_eq!(review_file(&file).expect(command), [], "{command}");
    }
}

const LITERAL: &str = r#"args = [{ one = { name = "X", kind = "literal" } }]"#;
const CHOICE: &str = r#"args = [{ one = { name = "X", kind = { choice = ["push"] } } }]"#;
const MIXED: &str =
    r#"args = [{ one_of = [{ name = "N", kind = "number" }, { name = "X", kind = "literal" }] }]"#;

#[test]
fn text_operands_are_refused_when_the_file_lists_a_subcommand() {
    let declared = |body: &str, rest: &str| format!("no_subcommands = true\n{body}\n{rest}");
    let disabled = "[commands.\"git push\"]\nexposure = \"disabled\"";
    let enabled = "[commands.\"git push\"]\nexposure = \"read_only\"";
    let child_alias = "[commands.\"git upload\"]\naliases = [\"git remote push\"]";
    let runs_push = "commands.\"git\".args[0].kind: text after `git` could run `git push`";
    let literal = declared(LITERAL, disabled);
    let live = declared(LITERAL, enabled);
    let choice = declared(CHOICE, disabled);
    let mixed = declared(MIXED, disabled);
    let dashed = declared(&format!("double_dash = true\n{LITERAL}"), disabled);
    let by_child_alias = declared(LITERAL, child_alias);
    let by_own_alias = declared(
        &format!("aliases = [\"git r\"]\n{LITERAL}"),
        "[commands.\"git r add\"]",
    );
    let gh = format!("{CHOICE}\n[commands.\"gh pr push\"]");
    let fd = format!("{LITERAL}\n[commands.\"fd push\"]");
    assert_rejected(&[
        ("git", &literal, runs_push),
        ("git", &live, runs_push),
        ("git", &choice, runs_push),
        (
            "git",
            &mixed,
            "args[0][1].kind: text after `git` could run `git push`",
        ),
        ("git", &dashed, runs_push),
        (
            "git remote",
            &by_child_alias,
            "text after `git remote` could run `git remote push`",
        ),
        (
            "git remote",
            &by_own_alias,
            "text after `git r` could run `git r add`",
        ),
        ("gh pr", &gh, "text after `gh pr` could run `gh pr push`"),
        ("fd", &fd, "text after `fd` could run `fd push`"),
    ]);
}

#[test]
fn text_operands_need_a_no_subcommands_declaration() {
    let dashed = format!("double_dash = true\n{LITERAL}");
    let undeclared = "commands.\"cargo\".args[0].kind: text after `cargo` could name a subcommand; set `no_subcommands = true`";
    assert_rejected(&[
        ("cargo", LITERAL, undeclared),
        ("cargo", &dashed, undeclared),
        ("cargo", CHOICE, undeclared),
        (
            "cargo",
            MIXED,
            "args[0][1].kind: text after `cargo` could name a subcommand",
        ),
    ]);
}

#[test]
fn operands_that_cannot_name_a_subcommand_are_accepted() {
    let declared = format!("no_subcommands = true\n{LITERAL}");
    let choice = format!("no_subcommands = true\n{CHOICE}");
    let sibling = format!("{declared}\n[commands.\"tool runner\"]\n[commands.\"tool\"]");
    let typed = r#"
args = [
  { one = { name = "F", kind = "file" } },
  { one = { name = "D", kind = "directory" } },
  { one = { name = "N", kind = "number" } },
]
[commands."tool run fast"]
"#;
    let rg = format!("fixed = [{{ flag = \"--no-config\" }}]\n{LITERAL}");
    assert_accepted(&[
        ("tool run", &declared),
        ("tool run", &choice),
        ("tool run", &sibling),
        ("tool run", typed),
        ("fd", LITERAL),
        ("rg", &rg),
    ]);
}

#[test]
fn ffprobe_flags_have_one_spelling() {
    let two = "has two spellings; declare only the one `ffprobe` should receive";
    let exposed =
        format!("{FFPROBE_FIXED}{FFPROBE_INPUT}\nflags = [{{ name = \"-v, --report\" }}]");
    let input = format!(
        "{FFPROBE_FIXED}flags = [{{ name = \"-i, --report\", value = {{ name = \"F\", kind = \"file\" }} }}]"
    );
    let fixed = format!(
        "{}{FFPROBE_INPUT}",
        FFPROBE_FIXED.replace("]\n", "  { flag = \"-v, --report\" },\n]\n")
    );
    let output = format!(
        "{FFPROBE_FIXED}{FFPROBE_INPUT}\noutput = {{ json = {{ flag = \"-v, --report\" }} }}"
    );
    assert_rejected(&[
        ("ffprobe", &exposed, two),
        ("ffprobe", &input, two),
        ("ffprobe", &fixed, two),
        ("ffprobe", &output, two),
    ]);
}

#[test]
fn rg_must_ignore_its_config_file() {
    let missing = "fixed: `--no-config` must be fixed";
    assert_rejected(&[
        ("rg", "", missing),
        ("rg", r#"flags = [{ name = "--no-config" }]"#, missing),
        (
            "rg",
            r#"fixed = [{ flag = "--no-config", value = { literal = "x" } }]"#,
            "fixed[0].value: must be left out",
        ),
    ]);
    assert_accepted(&[("rg", r#"fixed = [{ flag = "--no-config" }]"#)]);
}

#[test]
fn gh_and_rex_text_operands_need_a_no_subcommands_declaration() {
    let merge = r#"args = [{ one = { name = "X", kind = { choice = ["merge"] } } }]"#;
    let mixed = r#"args = [{ one_of = [{ name = "N", kind = "number" }, { name = "X", kind = { choice = ["merge"] } }] }]"#;
    let gh_dashed = format!("double_dash = true\n{merge}");
    let gh_alias = format!("aliases = [\"gh pr\"]\n{merge}");
    let rex = format!("{REX_FIXED}{LITERAL}");
    let rex_choice = format!("{REX_FIXED}{CHOICE}");
    let rex_dashed = format!("{REX_FIXED}double_dash = true\n{LITERAL}");
    let rex_alias = format!("{REX_FIXED}aliases = [\"rex hosts\"]\n{LITERAL}");
    let gh_pr = "commands.\"gh pr\".args[0].kind: text after `gh pr` could name a subcommand; set `no_subcommands = true` if `gh pr` has none";
    let rex_hosts = "commands.\"rex hosts\".args[0].kind: text after `rex hosts` could name a subcommand; set `no_subcommands = true` if `rex hosts` has none";
    assert_rejected(&[
        ("gh pr", merge, gh_pr),
        ("gh pr", &gh_dashed, gh_pr),
        (
            "gh pr",
            mixed,
            "args[0][1].kind: text after `gh pr` could name a subcommand",
        ),
        (
            "gh pulls",
            &gh_alias,
            "text after `gh pulls` could name a subcommand",
        ),
        ("rex hosts", &rex, rex_hosts),
        ("rex hosts", &rex_choice, rex_hosts),
        ("rex hosts", &rex_dashed, rex_hosts),
        (
            "rex machines",
            &rex_alias,
            "text after `rex machines` could name a subcommand",
        ),
        (
            "rex config",
            &rex,
            "text after `rex config` could name a subcommand",
        ),
    ]);
}

#[test]
fn a_listed_subcommand_is_the_only_reason_reported() {
    let gh = format!("{CHOICE}\n[commands.\"gh pr push\"]");
    let rex = format!("{REX_FIXED}{LITERAL}\n[commands.\"rex hosts remove\"]");
    for (command, body, child) in [
        ("gh pr", &gh, "gh pr push"),
        ("rex hosts", &rex, "rex hosts remove"),
    ] {
        let found = failures(command, body);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains(&format!("could run `{child}`")),
            "{found:?}"
        );
    }
}

#[test]
fn declared_gh_and_rex_leaves_are_accepted_but_stay_banned() {
    let declared = |body: &str| format!("no_subcommands = true\n{body}");
    let gh_choice = declared(CHOICE);
    let gh_literal = declared(LITERAL);
    let empty = declared("");
    let rex = declared(&format!("{REX_FIXED}{LITERAL}"));
    let rex_empty = declared(REX_FIXED);
    let gh_ban = "is never allowed for `gh`";
    let rex_ban = "is never allowed for `rex`";
    assert_accepted(&[
        ("gh completion", &gh_choice),
        ("rex wait", &rex),
        (
            "gh pr view",
            r#"args = [{ one = { name = "ID", kind = "number" } }]"#,
        ),
    ]);
    assert_rejected(&[
        ("gh auth token", &empty, gh_ban),
        ("gh auth", &gh_choice, gh_ban),
        ("gh", &gh_choice, gh_ban),
        (
            "gh pr diff",
            &gh_literal,
            "args[0].kind: must be a number, choice or path; text could be a URL",
        ),
        ("rex new", &rex_empty, rex_ban),
        ("rex window", &rex, rex_ban),
    ]);
}

#[test]
fn ffprobe_values_are_never_attached() {
    let attached = "equals[0]: `ffprobe` takes a flag's value as a separate argument";
    let input = r#"flags = [{ name = "--i", value = { name = "F", kind = "file" } }]"#;
    let exposed = format!("{FFPROBE_FIXED}equals = [\"--i\"]\n{input}");
    let optional = exposed.replace(" } }]", " }, arity = \"optional\" }]");
    assert!(optional.contains("optional"));
    let fixed = format!(
        "{}{FFPROBE_INPUT}\nequals = [\"--f\"]",
        FFPROBE_FIXED.replace(
            "]\n",
            "  { flag = \"--f\", value = { choice = \"mov\" } },\n]\n"
        )
    );
    assert_rejected(&[
        ("ffprobe", &exposed, attached),
        ("ffprobe", &optional, attached),
        ("ffprobe", &fixed, attached),
    ]);
    let invalid = format!("{FFPROBE_FIXED}{FFPROBE_INPUT}\nequals = [\"--missing\"]");
    assert_eq!(failures("ffprobe", &invalid).len(), 1);
    let separate = format!("{FFPROBE_FIXED}{}", input.replace("--i", "-i"));
    assert_accepted(&[("ffprobe", &separate)]);
}

#[test]
fn only_reviewed_credentials_may_be_mapped() {
    assert_accepted(&[(
        "gh pr list",
        r#"env_from = { GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }"#,
    )]);
    assert_rejected(&[
        (
            "gh pr list",
            r#"env_from = { GITHUB_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }"#,
            r#"commands."gh pr list".env_from.GITHUB_TOKEN: is not a reviewed credential for `gh`"#,
        ),
        (
            "tool",
            r#"env_from = { GH_TOKEN = "MCPTOOLS_GH_READ_TOKEN" }"#,
            r#"commands."tool".env_from.GH_TOKEN: is not a reviewed credential for `tool`"#,
        ),
        (
            "rex",
            r#"env_from = { PATH = "PATH" }"#,
            "env_from.PATH: is not a reviewed credential",
        ),
    ]);
}

#[test]
fn every_profile_gets_a_static_environment() {
    let env = |command: &str| {
        let profiles = review_file(&load(command, "read_only", "")).expect("reviewed");
        profiles[0].static_env().to_vec()
    };
    assert_eq!(env("tool"), [("LC_ALL", "C")]);
    assert_eq!(
        env("gh pr list"),
        [("LC_ALL", "C"), ("GH_PROMPT_DISABLED", "1")]
    );
}
