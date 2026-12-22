use mcptools_core::cli::{
    detect_format, distinct_child_help, parse_help, parse_subcommands, Arity, Choice, CliArg,
    CliCommand, CliFlag, CommandPath, DefaultValue, Exposure, HelpFormat, JsonField, OutputMode,
    ParseError, Positional, ValueKind,
};
use std::path::{Path, PathBuf};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli")
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_dir().join(format!("{name}.txt"))).expect(name)
}

fn path(text: &str) -> CommandPath {
    CommandPath::parse(text).expect(text)
}

fn parse(name: &str, command: &str) -> CliCommand {
    let text = fixture(name);
    let format = detect_format(&text).unwrap_or_else(|| panic!("{name}: format not detected"));
    parse_help(format, &path(command), &text).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn flag<'a>(command: &'a CliCommand, spelling: &str) -> &'a CliFlag {
    command
        .flags
        .iter()
        .find(|flag| flag.name.is_spelled(spelling))
        .unwrap_or_else(|| panic!("no flag {spelling}"))
}

fn value_name(flag: &CliFlag) -> Option<&str> {
    flag.value.as_ref().map(|value| value.name().as_str())
}

fn choices(kind: &ValueKind) -> Vec<&str> {
    match kind {
        ValueKind::Choice(choices) => choices.as_slice().iter().map(Choice::as_str).collect(),
        _ => Vec::new(),
    }
}

fn flag_choices(flag: &CliFlag) -> Vec<&str> {
    flag.value
        .as_ref()
        .map(|value| choices(value.kind()))
        .unwrap_or_default()
}

fn default_text(flag: &CliFlag) -> Option<&str> {
    match flag.value.as_ref()?.default()? {
        DefaultValue::Choice(choice) => Some(choice.as_str()),
        DefaultValue::Literal(text) => Some(text),
    }
}

fn describe(arg: &CliArg) -> String {
    let suffix = match arg.arity {
        Arity::One => "",
        Arity::Optional => "?",
        Arity::Many => "*",
    };
    format!("{}{suffix}", arg.name)
}

fn positionals(command: &CliCommand) -> Vec<String> {
    command
        .args
        .iter()
        .map(|positional| match positional {
            Positional::One(arg) => describe(arg),
            Positional::OneOf(args) => {
                let names: Vec<String> = args.as_slice().iter().map(describe).collect();
                names.join(" | ")
            }
        })
        .collect()
}

fn subcommand_names(name: &str, command: &str) -> Vec<String> {
    let text = fixture(name);
    let format = detect_format(&text).unwrap_or_else(|| panic!("{name}: format not detected"));
    parse_subcommands(format, &path(command), &text)
        .unwrap_or_else(|error| panic!("{name}: {error}"))
        .iter()
        .map(|child| child.path.to_string())
        .collect()
}

#[test]
fn detects_the_format_of_every_fixture() {
    let expected = [
        ("gh", Some(HelpFormat::Cobra)),
        ("rex", Some(HelpFormat::Cobra)),
        ("fd", Some(HelpFormat::Clap)),
        ("uv", Some(HelpFormat::Clap)),
        ("just", Some(HelpFormat::Clap)),
        ("rg", None),
        ("ffprobe", None),
    ];
    for (binary, format) in expected {
        let entries: Vec<_> = std::fs::read_dir(fixture_dir().join(binary))
            .expect(binary)
            .map(|entry| entry.expect(binary).path())
            .collect();
        assert!(!entries.is_empty(), "{binary}");
        for entry in entries {
            let text = std::fs::read_to_string(&entry).expect(binary);
            assert_eq!(detect_format(&text), format, "{}", entry.display());
        }
    }
}

#[test]
fn cobra_flags_have_names_values_and_defaults() {
    let command = parse("gh/issue-list", "gh issue list");
    let state = flag(&command, "--state");
    assert_eq!(state.name.to_string(), "-s, --state");
    assert_eq!(value_name(state), Some("string"));
    assert_eq!(flag_choices(state), ["open", "closed", "all"]);
    assert_eq!(default_text(state), Some("open"));
    let limit = flag(&command, "-L");
    assert_eq!(value_name(limit), Some("int"));
    assert_eq!(
        limit.value.as_ref().map(|v| v.kind()),
        Some(&ValueKind::Number)
    );
    assert_eq!(default_text(limit), Some("30"));
    assert_eq!(flag(&command, "--label").arity, Arity::Many);
    let web = flag(&command, "--web");
    assert_eq!((web.value.as_ref(), web.arity), (None, Arity::One));
    assert_eq!(
        value_name(flag(&command, "--repo")),
        Some("HOST-OWNER-REPO")
    );
}

#[test]
fn cobra_reads_count_flags_and_inherited_flags() {
    let command = parse("rex/session-new", "rex session new");
    let verbose = flag(&command, "--verbose");
    assert_eq!((verbose.value.as_ref(), verbose.arity), (None, Arity::Many));
    assert_eq!(value_name(flag(&command, "--cwd")), Some("DIR"));
    assert_eq!(flag(&command, "--env").arity, Arity::Many);
    assert_eq!(default_text(flag(&command, "--timeout")), Some("10s"));
}

#[test]
fn backticked_flag_in_a_description_is_not_a_value() {
    let command = parse("gh/auth-setup-git", "gh auth setup-git");
    let force = flag(&command, "--force");
    assert_eq!(force.name.to_string(), "-f, --force");
    assert_eq!((force.value.as_ref(), force.arity), (None, Arity::One));
    let hostname = flag(&command, "--hostname");
    assert_eq!(hostname.name.to_string(), "-h, --hostname");
    assert_eq!(value_name(hostname), Some("string"));
}

#[test]
fn clap_flags_have_arity_choices_and_defaults() {
    let command = parse("fd/h", "fd");
    let depth = flag(&command, "-d");
    assert_eq!(
        (value_name(depth), depth.arity),
        (Some("depth"), Arity::One)
    );
    let exec = flag(&command, "--exec");
    assert_eq!((value_name(exec), exec.arity), (Some("cmd"), Arity::Many));
    let hyperlink = flag(&command, "--hyperlink");
    assert_eq!(hyperlink.arity, Arity::Optional);
    assert_eq!(flag_choices(hyperlink), ["auto", "always", "never"]);
    assert_eq!(default_text(hyperlink), Some("never"));

    let command = parse("uv/help", "uv");
    let quiet = flag(&command, "--quiet");
    assert_eq!((quiet.value.as_ref(), quiet.arity), (None, Arity::Many));

    let command = parse("just/h", "just");
    assert_eq!(flag(&command, "--list").arity, Arity::Optional);
    assert_eq!(
        default_text(flag(&command, "--list-heading")),
        Some("Available recipes:\n")
    );
    assert_eq!(default_text(flag(&command, "--list-prefix")), Some("    "));
    assert!(!command.flags.iter().any(|f| f.name.is_spelled("--set")));
}

#[test]
fn clap_short_and_long_layouts_parse_the_same() {
    let shape = |command: &CliCommand, flag: &CliFlag| {
        (
            flag.name.clone(),
            flag.value.clone(),
            flag.arity,
            command.args.clone(),
        )
    };
    for (short, long, name, shared) in [
        ("fd/h", "fd/help", "fd", 24),
        ("uv/export-h", "uv/export-help", "uv export", 50),
        ("uv/h", "uv/help", "uv", 15),
        ("just/h", "just/help", "just", 45),
    ] {
        let short = parse(short, name);
        let long = parse(long, name);
        assert!(short.flags.len() >= shared, "{name}: {}", short.flags.len());
        for flag_in_short in &short.flags {
            let flag_in_long = long
                .flags
                .iter()
                .find(|flag| flag.name == flag_in_short.name)
                .unwrap_or_else(|| panic!("{name}: {} missing", flag_in_short.name));
            assert_eq!(shape(&short, flag_in_short), shape(&long, flag_in_long));
        }
    }
}

#[test]
fn choices_keep_dots() {
    let command = parse("uv/export-help", "uv export");
    assert_eq!(
        flag_choices(flag(&command, "--format")),
        ["requirements.txt", "pylock.toml"]
    );
}

#[test]
fn positionals_match_the_usage_line() {
    for (name, command, expected, passthrough) in [
        (
            "gh/issue-lock",
            "gh issue lock",
            vec!["number | url"],
            false,
        ),
        (
            "gh/codespace-cp",
            "gh codespace cp",
            vec!["sources*", "dest"],
            true,
        ),
        (
            "gh/codespace-ssh",
            "gh codespace ssh",
            vec!["command?"],
            true,
        ),
        ("gh/gist-create", "gh gist create", vec!["filename*"], false),
        (
            "gh/repo-clone",
            "gh repo clone",
            vec!["repository", "directory?"],
            true,
        ),
        (
            "gh/extension-exec",
            "gh extension exec",
            vec!["name", "args*"],
            false,
        ),
        ("gh/alias-delete", "gh alias delete", vec!["alias?"], false),
        (
            "gh/pr-view",
            "gh pr view",
            vec!["number? | url? | branch?"],
            false,
        ),
        ("gh/completion", "gh completion", vec![], false),
        ("gh/issue", "gh issue", vec![], false),
        (
            "rex/do",
            "rex do",
            vec!["ACTION? | SCRIPT?", "KEY-VALUE*"],
            false,
        ),
        ("rex/focus", "rex focus", vec!["TARGET | DIRECTION"], false),
        ("rex/session-new", "rex session new", vec!["LABEL?"], true),
        ("rex/run", "rex run", vec![], true),
        ("fd/h", "fd", vec!["pattern?", "path*"], false),
        ("uv/add-h", "uv add", vec!["PACKAGES*"], false),
        ("uv/h", "uv", vec![], false),
    ] {
        let parsed = parse(name, command);
        assert_eq!(positionals(&parsed), expected, "{name}");
        assert_eq!(parsed.passthrough, passthrough, "{name}");
    }
}

#[test]
fn number_or_url_keeps_its_kinds() {
    let command = parse("gh/issue-lock", "gh issue lock");
    let [Positional::OneOf(args)] = command.args.as_slice() else {
        panic!("expected one OneOf, got {:?}", command.args);
    };
    let kinds: Vec<_> = args.as_slice().iter().map(|arg| arg.kind.clone()).collect();
    assert_eq!(kinds, [ValueKind::Number, ValueKind::Free]);
}

#[test]
fn subcommands_come_from_command_sections() {
    assert_eq!(
        subcommand_names("rex/session", "rex session"),
        [
            "rex session new",
            "rex session ls",
            "rex session inspect",
            "rex session rename",
            "rex session move",
            "rex session kill",
        ]
    );
    let gh = subcommand_names("gh/root", "gh");
    assert!(gh.contains(&"gh issue".to_string()));
    assert!(gh.contains(&"gh attestation".to_string()));
    assert!(!gh.contains(&"gh exit-codes".to_string()));
    let rex = subcommand_names("rex/root", "rex");
    for expected in ["rex new", "rex focus", "rex session", "rex whoami"] {
        assert!(rex.contains(&expected.to_string()), "{expected}");
    }
    let uv = subcommand_names("uv/h", "uv");
    assert_eq!((uv.len(), uv[0].as_str()), (18, "uv run"));
}

#[test]
fn subcommands_carry_aliases_and_summaries() {
    let text = fixture("rex/session");
    let children =
        parse_subcommands(HelpFormat::Cobra, &path("rex session"), &text).expect("children");
    assert_eq!(children[1].aliases, [path("rex session list")]);
    assert_eq!(children[1].summary, "List sessions");
}

#[test]
fn prose_tables_and_flag_lists_are_not_subcommands() {
    for (name, command) in [
        ("rex/hosts-check", "rex hosts check"),
        ("rex/events", "rex events"),
        ("rex/do", "rex do"),
        ("gh/codespace-ssh", "gh codespace ssh"),
        ("just/h", "just"),
        ("fd/help", "fd"),
    ] {
        assert_eq!(subcommand_names(name, command), [""; 0], "{name}");
    }
}

#[test]
fn child_help_equal_to_its_parent_is_dropped() {
    let parent = fixture("rex/session");
    let child = fixture("rex/session-new");
    assert_eq!(distinct_child_help(&parent, &parent), None);
    assert_eq!(distinct_child_help(&parent, &child), Some(child.as_str()));
    assert!(matches!(
        parse_help(HelpFormat::Cobra, &path("rex session phantom"), &parent),
        Err(ParseError::WrongCommand { .. })
    ));
}

#[test]
fn json_flag_with_fields_sets_json_output() {
    let command = parse("gh/issue-list", "gh issue list");
    let OutputMode::Json { flag, fields } = &command.output else {
        panic!("expected JSON output, got {:?}", command.output);
    };
    assert_eq!(
        flag.as_ref().map(ToString::to_string),
        Some("--json".into())
    );
    let fields: Vec<&str> = fields.iter().map(JsonField::as_str).collect();
    assert_eq!(fields.len(), 20);
    assert_eq!((fields[0], fields[19]), ("assignees", "url"));
    assert!(fields.contains(&"projectItems"));
}

#[test]
fn format_flag_with_a_json_choice_sets_json_output() {
    let command = parse("gh/project-list", "gh project list");
    let OutputMode::Json { flag, fields } = &command.output else {
        panic!("expected JSON output, got {:?}", command.output);
    };
    assert_eq!(
        flag.as_ref().map(ToString::to_string),
        Some("--format".into())
    );
    assert!(fields.is_empty());
}

#[test]
fn other_output_is_text() {
    for (name, command) in [
        ("rex/events", "rex events"),
        ("rex/api", "rex api"),
        ("gh/repo-clone", "gh repo clone"),
        ("fd/h", "fd"),
        ("uv/export-h", "uv export"),
    ] {
        assert_eq!(parse(name, command).output, OutputMode::Text, "{name}");
    }
}

#[test]
fn parser_always_disables_and_keeps_prose() {
    for (name, command) in [
        ("gh/issue-list", "gh issue list"),
        ("rex/focus", "rex focus"),
        ("fd/help", "fd"),
    ] {
        assert_eq!(parse(name, command).exposure, Exposure::Disabled, "{name}");
    }
    let command = parse("rex/focus", "rex focus");
    assert_eq!(command.summary, "Focus a block or window.");
    assert_eq!(
        flag(&command, "--wrap").description,
        "continue from the other side at the edge"
    );
}

#[test]
fn aliases_become_command_paths() {
    assert_eq!(
        parse("gh/codespace-list", "gh codespace list").aliases,
        [path("gh codespace ls"), path("gh cs ls")]
    );
    let text = "List things\n\nUsage:\n  tool thing list [flags]\n\nAliases:\n  list, ls\n\nFlags:\n  -h, --help   help for list\n";
    assert_eq!(detect_format(text), Some(HelpFormat::Cobra));
    let command = parse_help(HelpFormat::Cobra, &path("tool thing list"), text).expect("list");
    assert_eq!(command.aliases, [path("tool thing ls")]);
}

fn parse_text(format: HelpFormat, command: &str, text: &str) -> Result<CliCommand, ParseError> {
    parse_help(format, &path(command), text)
}

#[test]
fn prose_sections_on_a_command_group_are_not_subcommands() {
    let text = "Manage things\n\nUsage:\n  rex [command] [flags]\n\nCommon commands:\n  new   Create\n\nResources:\n  window   Manage windows\n\nEnvironment:\n  HOME      Home directory\n  two words   Prose\n\nFlags:\n  -h, --help   help for rex\n";
    let children = parse_subcommands(HelpFormat::Cobra, &path("rex"), text).expect("children");
    let paths: Vec<_> = children.iter().map(|child| child.path.clone()).collect();
    assert_eq!(paths, [path("rex new"), path("rex window")]);
}

fn nested(depth: usize) -> String {
    format!("{}X{}", "[".repeat(depth), "]".repeat(depth))
}

fn repeated(depth: usize) -> String {
    format!("X{}", "...".repeat(depth))
}

fn parse_argument_both_ways(argument: &str) -> [Result<CliCommand, ParseError>; 2] {
    [
        format!("Usage: tool {argument}\n"),
        format!("Usage: tool [X]\n\nArguments:\n  {argument}  Input\n"),
    ]
    .map(|text| parse_text(HelpFormat::Clap, "tool", &text))
}

#[test]
fn sixteen_levels_of_nesting_parse() {
    for (argument, expected) in [(nested(16), "X?"), (repeated(16), "X*")] {
        for parsed in parse_argument_both_ways(&argument) {
            assert_eq!(positionals(&parsed.expect(&argument)), [expected]);
        }
    }
}

#[test]
fn deeper_nesting_is_an_error() {
    for depth in [17, 20_000] {
        for argument in [nested(depth), repeated(depth)] {
            for parsed in parse_argument_both_ways(&argument) {
                assert_eq!(parsed, Err(ParseError::NestedTooDeep), "{depth}");
            }
        }
    }
}

#[test]
fn json_flag_that_takes_input_is_text_output() {
    let text = "Usage: tool [OPTIONS]\n\nOptions:\n      --json <FILE>  Read input from FILE\n  -h, --help  Print help\n";
    let command = parse_text(HelpFormat::Clap, "tool", text).expect("tool");
    assert_eq!(command.output, OutputMode::Text);
}

#[test]
fn json_flag_that_takes_fields_is_json_output() {
    let text = "Usage: tool [OPTIONS]\n\nOptions:\n      --json <FIELDS>  Output JSON\n";
    let command = parse_text(HelpFormat::Clap, "tool", text).expect("tool");
    assert!(matches!(command.output, OutputMode::Json { .. }));
}

#[test]
fn flag_spellings_are_read_whole() {
    let text = "Usage: tool [OPTIONS]\n\nOptions:\n      --x <N>  Count\n  -y, --z...  More\n      --foo+bar  Both\n      --v1.2[=<WHEN>]  When\n";
    let command = parse_text(HelpFormat::Clap, "tool", text).expect("tool");
    let flags: Vec<_> = command
        .flags
        .iter()
        .map(|flag| (flag.name.to_string(), value_name(flag), flag.arity))
        .collect();
    assert_eq!(
        flags,
        [
            ("--x".to_string(), Some("N"), Arity::One),
            ("-y, --z".to_string(), None, Arity::Many),
            ("--foo+bar".to_string(), None, Arity::One),
            ("--v1.2".to_string(), Some("WHEN"), Arity::Optional),
        ]
    );
    let text = "Usage: tool [OPTIONS]\n\nOptions:\n      --foo/bar  Both\n";
    assert!(matches!(
        parse_text(HelpFormat::Clap, "tool", text),
        Err(ParseError::Name(_))
    ));
}

#[test]
fn rex_headings_on_another_binary_are_not_subcommands() {
    let page = |binary: &str| {
        format!("Serve things\n\nUsage:\n  {binary} [command] [flags]\n\nServer:\n  HOST   Server address\n\nFlags:\n  -h, --help   help for {binary}\n")
    };
    let children = |binary: &str| {
        parse_subcommands(HelpFormat::Cobra, &path(binary), &page(binary)).expect(binary)
    };
    assert_eq!(children("tool"), []);
    assert_eq!(children("rex").len(), 1);
}

#[test]
fn json_fields_section_alone_is_not_json_output() {
    let text = "Load things\n\nUSAGE\n  tool load [flags]\n\nFLAGS\n  --json FILE   Read input from FILE\n  --help   Show help for command\n\nJSON FIELDS\n  name, url\n";
    let command = parse_text(HelpFormat::Cobra, "tool load", text).expect("load");
    assert_eq!(value_name(flag(&command, "--json")), Some("FILE"));
    assert_eq!(command.output, OutputMode::Text);
}

#[test]
fn dots_inside_a_flag_are_part_of_its_spelling() {
    let text =
        "Usage: tool [OPTIONS]\n\nOptions:\n      --foo...bar  Dotted\n      --foo...  Repeated\n";
    let command = parse_text(HelpFormat::Clap, "tool", text).expect("tool");
    let flags: Vec<_> = command
        .flags
        .iter()
        .map(|flag| (flag.name.to_string(), value_name(flag), flag.arity))
        .collect();
    assert_eq!(
        flags,
        [
            ("--foo...bar".to_string(), None, Arity::One),
            ("--foo".to_string(), None, Arity::Many),
        ]
    );
}

#[test]
fn example_sections_do_not_add_flags() {
    let text = "Usage: tool [OPTIONS]\n\nOptions:\n      --real <N>  Count\n  -h, --help  Print help\n\nExamples:\n  --foo/bar  Odd\n  --bogus <X>  Shown only\n";
    let command = parse_text(HelpFormat::Clap, "tool", text).expect("tool");
    let names: Vec<_> = command.flags.iter().map(|f| f.name.to_string()).collect();
    assert_eq!(names, ["--real", "-h, --help"]);
}

#[test]
fn help_never_declares_no_subcommands() {
    assert!(!parse("fd/h", "fd").no_subcommands);
}
