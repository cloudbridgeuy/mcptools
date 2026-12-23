use mcptools_core::cli::{
    detect_format, parse_help, ArgValue, BinaryName, Choice, CliCommand, CliFile, CommandPath,
    Exposure, FlagName, InvalidFile, LongFlag, OutputMode, ShortFlag, SingleDashName, ToolVersion,
    Word,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const HAND_WRITTEN: &str = r#"
binary = "ffprobe"
version = "9.0.2"

[commands.ffprobe]
exposure = "read_only"
summary = "Inspect media"
output = { json = { fields = [] } }
args = [{ one = { name = "INPUT_FILE", kind = "path" } }]
fixed = [
  { flag = "-hide_banner" },
  { flag = "-print_format", value = { choice = "json" } },
]

[[commands.ffprobe.flags]]
name = "-pix_fmts"

[[commands.ffprobe.flags]]
name = "-loglevel"
value = { name = "level", kind = { choice = ["quiet", "error"] }, default = "error" }
"#;

fn from_help(binary: &str, version: &str, pages: &[(&str, &str)]) -> CliFile {
    let commands = pages
        .iter()
        .map(|(name, command)| {
            let file = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/fixtures/cli/{name}.txt"));
            let text = std::fs::read_to_string(file).expect(name);
            let path = CommandPath::parse(command).expect(command);
            let format = detect_format(&text).unwrap_or_else(|| panic!("{name}: not detected"));
            let parsed = parse_help(format, &path, &text).expect(name);
            (path, parsed)
        })
        .collect();
    CliFile::new(
        BinaryName::parse(binary).expect(binary),
        ToolVersion::parse(version).expect(version),
        commands,
    )
    .expect(binary)
}

fn load_error(from: &str, to: &str) -> String {
    assert!(HAND_WRITTEN.contains(from), "{from}");
    CliFile::from_toml(&HAND_WRITTEN.replacen(from, to, 1))
        .expect_err(to)
        .to_string()
}

#[test]
fn parsed_help_round_trips_through_toml() {
    let files = [
        from_help(
            "gh",
            "2.63.2",
            &[
                ("gh/issue-list", "gh issue list"),
                ("gh/issue-lock", "gh issue lock"),
                ("gh/project-list", "gh project list"),
                ("gh/repo-clone", "gh repo clone"),
                ("gh/codespace-list", "gh codespace list"),
            ],
        ),
        from_help("rex", "1.0.1", &[("rex/do", "rex do")]),
        from_help("fd", "10.2.0", &[("fd/help", "fd")]),
        from_help("just", "1.38.0", &[("just/h", "just")]),
    ];
    for file in files {
        let text = file.to_toml().expect("serialize");
        let loaded = CliFile::from_toml(&text).expect(&text);
        assert_eq!(loaded, file);
        assert_eq!(loaded.to_toml().expect("serialize"), text);
    }
}

#[test]
fn hand_written_file_round_trips_with_fixed_flags() {
    let file = CliFile::from_toml(HAND_WRITTEN).expect("load");
    let command = file.commands().values().next().expect("one command");
    assert_eq!(command.exposure, Exposure::ReadOnly);
    assert_eq!(
        command.fixed,
        [
            (FlagName::parse("-hide_banner").expect("flag"), None),
            (
                FlagName::parse("-print_format").expect("flag"),
                Some(ArgValue::Choice(Choice::parse("json").expect("choice")))
            ),
        ]
    );
    assert_eq!(
        command.flags[0].name,
        FlagName::SingleDashLong(SingleDashName::parse("pix_fmts").expect("name"))
    );
    let text = file.to_toml().expect("serialize");
    assert_eq!(CliFile::from_toml(&text).expect(&text), file);
}

#[test]
fn every_output_mode_and_fixed_value_round_trips() {
    let flag = || FlagName::parse("-o, --out").expect("flag");
    for output in [
        OutputMode::Json {
            flag: Some(flag()),
            fields: Vec::new(),
        },
        OutputMode::Ndjson { flag: None },
        OutputMode::Lines,
        OutputMode::Text,
    ] {
        let command = CliCommand {
            output,
            fixed: vec![
                (flag(), Some(ArgValue::Path(PathBuf::from("/tmp/a b")))),
                (flag(), Some(ArgValue::Number(-3))),
                (flag(), Some(ArgValue::Free("3".to_string()))),
            ],
            ..CliCommand::default()
        };
        let file = CliFile::new(
            BinaryName::parse("tool").expect("binary"),
            ToolVersion::parse("1").expect("version"),
            BTreeMap::from([(CommandPath::parse("tool run").expect("path"), command)]),
        )
        .expect("file");
        let text = file.to_toml().expect("serialize");
        assert_eq!(CliFile::from_toml(&text).expect(&text), file);
    }
}

#[test]
fn missing_exposure_loads_as_disabled() {
    let file =
        CliFile::from_toml(&HAND_WRITTEN.replace("exposure = \"read_only\"\n", "")).expect("load");
    assert!(file
        .commands()
        .values()
        .all(|command| command.exposure == Exposure::Disabled));
}

#[test]
fn invalid_fields_fail_to_load_and_name_the_field() {
    for (from, to, line, message) in [
        (
            "\"read_only\"",
            "\"maybe\"",
            "line 6",
            "unknown variant `maybe`",
        ),
        (
            "\"-pix_fmts\"",
            "\"pix_fmts\"",
            "line 16",
            "invalid flag name `pix_fmts`",
        ),
        (
            "\"INPUT_FILE\"",
            "\"IN PUT\"",
            "line 9",
            "invalid value name `IN PUT`",
        ),
        (
            "\"quiet\"",
            "\"very quiet\"",
            "line 20",
            "invalid choice `very quiet`",
        ),
        (
            "[\"quiet\", \"error\"]",
            "[]",
            "line 20",
            "at least one item",
        ),
        (
            "default = \"error\"",
            "default = \"loud\"",
            "line 20",
            "invalid default `loud`",
        ),
        (
            "binary = \"ffprobe\"",
            "binary = \"-x\"",
            "line 2",
            "invalid binary name `-x`",
        ),
        (
            "summary =",
            "headline =",
            "line 7",
            "unknown field `headline`",
        ),
    ] {
        let error = load_error(from, to);
        assert!(error.contains(line), "{error}");
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn command_outside_the_binary_fails_to_load() {
    let error = load_error("binary = \"ffprobe\"", "binary = \"ffmpeg\"");
    assert!(
        error.contains("command path `ffprobe` must start with the binary name `ffmpeg`"),
        "{error}"
    );
}

#[test]
fn words_accept_underscores_and_reject_argument_injection() {
    for word in [
        "pix_fmts",
        "nameWithOwner",
        "requirements.txt",
        "reactions-+1",
    ] {
        assert!(Word::parse(word).is_ok(), "{word}");
    }
    for word in ["", "-rf", "_x", "a b", "a/b", "a;b", "$x"] {
        assert!(Word::parse(word).is_err(), "{word}");
    }
}

#[test]
fn differently_spaced_keys_for_one_command_fail_to_load() {
    let text = r#"
binary = "gh"
version = "1"

[commands."gh issue"]
exposure = "disabled"

[commands."gh  issue"]
exposure = "write"
"#;
    let error = CliFile::from_toml(text)
        .expect_err("duplicate path")
        .to_string();
    assert!(error.contains("`gh issue`"), "{error}");
    assert!(error.contains("`gh  issue`"), "{error}");
}

#[test]
fn every_flag_name_form_round_trips() {
    assert!(SingleDashName::parse("x").is_err());
    let long = || LongFlag::parse("x").expect("long");
    let short = || ShortFlag::parse('x').expect("short");
    for name in [
        FlagName::Long(long()),
        FlagName::Short(short()),
        FlagName::Both(long(), short()),
        FlagName::SingleDashLong(SingleDashName::parse("xy").expect("name")),
    ] {
        assert_eq!(FlagName::parse(&name.to_string()), Ok(name));
    }
}

#[test]
fn fixed_flag_that_is_also_exposed_fails_to_load() {
    for (fixed, exposed) in [
        ("--mode", "-m, --mode"),
        ("-m", "-m, --mode"),
        ("-m, --mode", "--mode"),
        ("-m, --mode", "-m, --max"),
        ("-mode", "-mode"),
    ] {
        let text = format!(
            r#"
binary = "tool"
version = "1"

[commands."tool run"]
fixed = [{{ flag = "{fixed}", value = {{ free = "safe" }} }}]
flags = [{{ name = "{exposed}" }}]
"#
        );
        let error = CliFile::from_toml(&text).expect_err(&text).to_string();
        for part in ["`tool run`", fixed, exposed] {
            assert!(error.contains(part), "{error}");
        }
    }
}

#[test]
fn fixed_flag_that_is_also_exposed_fails_to_construct() {
    let exposed = CliFile::from_toml(HAND_WRITTEN).expect("load").commands()
        [&CommandPath::parse("ffprobe").expect("path")]
        .clone();
    let command = CliCommand {
        fixed: vec![(FlagName::parse("-loglevel").expect("flag"), None)],
        ..exposed
    };
    let file = CliFile::new(
        BinaryName::parse("ffprobe").expect("binary"),
        ToolVersion::parse("1").expect("version"),
        BTreeMap::from([(CommandPath::parse("ffprobe").expect("path"), command)]),
    );
    let loglevel = || FlagName::parse("-loglevel").expect("flag");
    assert_eq!(
        file,
        Err(InvalidFile::FixedFlagExposed {
            path: CommandPath::parse("ffprobe").expect("path"),
            fixed: loglevel(),
            exposed: loglevel(),
        })
    );
}

#[test]
fn alias_equal_to_another_command_path_fails_to_load() {
    for (aliased, other) in [("tool a", "tool b"), ("tool b", "tool a")] {
        let text = format!(
            r#"
binary = "tool"
version = "1"

[commands."{aliased}"]
aliases = ["{other}"]

[commands."{other}"]
"#
        );
        let error = CliFile::from_toml(&text).expect_err(&text).to_string();
        assert!(
            error.contains(&format!(
                "command `{aliased}`: alias `{other}` already names command `{other}`"
            )),
            "{error}"
        );
    }
}

#[test]
fn same_alias_on_two_commands_fails_to_load() {
    let text = r#"
binary = "tool"
version = "1"

[commands."tool a"]
aliases = ["tool x"]

[commands."tool b"]
aliases = ["tool x"]
"#;
    let error = CliFile::from_toml(text).expect_err(text).to_string();
    assert!(
        error.contains("command `tool b`: alias `tool x` already names command `tool a`"),
        "{error}"
    );
}

#[test]
fn distinct_aliases_load() {
    let text = r#"
binary = "tool"
version = "1"

[commands."tool a"]
aliases = ["tool x", "tool y"]

[commands."tool b"]
aliases = ["tool z"]
"#;
    assert!(CliFile::from_toml(text).is_ok());
}

fn sandboxed(limits: &str) -> Result<mcptools_core::cli::CliLimits, String> {
    let text = format!(
        "binary = \"tool\"\nversion = \"1\"\n[sandbox]\nallowed_roots = [\"/srv\"]\ncwd = \"/srv\"\n{limits}\n"
    );
    CliFile::from_toml(&text)
        .map(|file| file.sandbox().expect("sandbox").limits())
        .map_err(|error| error.to_string())
}

#[test]
fn sandbox_limits_can_only_be_lowered() {
    let limits = |text| {
        sandboxed(text)
            .map(|limits| (limits.timeout.as_secs(), limits.output_bytes))
            .unwrap()
    };
    assert_eq!(limits(""), (30, 262_144));
    assert_eq!(limits("timeout_secs = 5\noutput_bytes = 1"), (5, 1));
    assert_eq!(
        limits("timeout_secs = 30\noutput_bytes = 262144"),
        (30, 262_144)
    );
    for (text, message) in [
        ("timeout_secs = 0", "from 1 to 30"),
        ("timeout_secs = 31", "from 1 to 30"),
        ("output_bytes = 0", "from 1 to 262144"),
        ("output_bytes = 262145", "from 1 to 262144"),
        ("timeout_secs = -1", "timeout_secs"),
    ] {
        let error = sandboxed(text).expect_err(text);
        assert!(error.contains(message), "{text}: {error}");
    }
}

#[test]
fn env_from_names_must_be_variable_names() {
    for (child, host) in [("GH TOKEN", "A"), ("GH_TOKEN", "A=B"), ("GH_TOKEN", "")] {
        let text = format!(
            "binary = \"gh\"\nversion = \"1\"\n[commands.gh]\nenv_from = {{ \"{child}\" = \"{host}\" }}\n"
        );
        let error = CliFile::from_toml(&text).expect_err(host).to_string();
        assert!(error.contains("environment variable name"), "{error}");
    }
}
