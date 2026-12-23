use super::file::{
    ArgValue, Arity, CliArg, CliCommand, CliFile, DefaultValue, Exposure, Positional, ValueKind,
};
use super::invocation::spelling;
use super::names::{BinaryName, CommandPath, EnvName, FlagName, LongFlag};
use super::restrictions::{lift_conditions, restrictions, Condition, Target};
use super::sandbox::ValueError;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueForm {
    LongEquals(LongFlag),
    Separate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedProfile {
    binary: BinaryName,
    path: CommandPath,
    command: CliCommand,
    value_forms: BTreeMap<FlagName, ValueForm>,
    is_gh_api: bool,
    is_gh_view: bool,
    is_ffprobe: bool,
}

impl ReviewedProfile {
    pub fn binary(&self) -> &BinaryName {
        &self.binary
    }

    pub fn path(&self) -> &CommandPath {
        &self.path
    }

    pub fn command(&self) -> &CliCommand {
        &self.command
    }

    pub fn value_forms(&self) -> &BTreeMap<FlagName, ValueForm> {
        &self.value_forms
    }

    pub fn static_env(&self) -> &'static [(&'static str, &'static str)] {
        if is_gh(&self.binary) {
            &[("LC_ALL", "C"), ("GH_PROMPT_DISABLED", "1")]
        } else {
            &[("LC_ALL", "C")]
        }
    }

    pub(super) fn has_api_fields(&self, name: &FlagName) -> bool {
        self.is_gh_api && spelled(name, GH_API_FIELDS).is_some()
    }

    pub(super) fn needs_positive_ids(&self) -> bool {
        self.is_gh_view
    }

    pub(super) fn needs_input_file(&self) -> bool {
        self.is_ffprobe
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("no such command")]
    UnknownCommand,
    #[error("the command is disabled")]
    Disabled,
    #[error("enabled commands need `allowed_roots` and `cwd`")]
    MissingSandbox,
    #[error("enabled commands cannot pass raw arguments through")]
    Passthrough,
    #[error("text is not reviewed; use `literal`, `file` or `directory`")]
    UnreviewedText,
    #[error("path is not reviewed; use `file` or `directory`")]
    UnreviewedPath,
    #[error("must name a long flag of this command that takes a value")]
    InvalidEquals,
    #[error("an optional value must be attached; list the long flag in `equals`")]
    OptionalValue,
    #[error("a value starting with `-` needs its long flag listed in `equals`")]
    LeadingDash,
    #[error("`{0}` is never allowed for `{1}`")]
    Banned(String, BinaryName),
    #[error("only the operator may set `{0}`; move it to `fixed`")]
    FixedOnly(String),
    #[error("`{0}` is not a reviewed `ffprobe` flag")]
    UnreviewedFlag(FlagName),
    #[error("no `ffmpeg` operation is reviewed")]
    NoReviewedOperation,
    #[error("must be {0}")]
    WrongKind(&'static str),
    #[error("`{0}` must be fixed")]
    MissingFixed(&'static str),
    #[error("`{0}={1}` must be fixed")]
    MissingFixedValue(&'static str, &'static str),
    #[error("must be `{0}`")]
    NotFixedTo(&'static str),
    #[error("text after `{0}` could run `{1}`; use a `file`, `directory` or `number` here, or remove this positional")]
    RunsSubcommand(CommandPath, CommandPath),
    #[error(
        "text after `{0}` could name a subcommand; set `no_subcommands = true` if `{0}` has none"
    )]
    UndeclaredSubcommands(CommandPath),
    #[error("`{0}` has two spellings; declare only the one `ffprobe` should receive")]
    TwoSpellings(FlagName),
    #[error("`ffprobe` takes a flag's value as a separate argument; remove this entry")]
    SeparateValue,
    #[error("callers could not tell which input `{0}` names")]
    AmbiguousInput(String),
    #[error("is not a reviewed credential for `{0}`")]
    UnreviewedCredential(BinaryName),
    #[error("is only for a command with a restriction that can be lifted")]
    NothingToLift,
    #[error("must be `write` when `allow_restricted` is set")]
    NeedsWrite,
    #[error("needs one `{0}` flag with `required = true` and a single `literal` or `choice` value, or a fixed one that is not blank")]
    NeedsFlag(String),
    #[error("`{0}` takes no separate value; list its long flag in `equals`")]
    NoSeparateValue(String),
    #[error("a variable starting with `LD_` or `DYLD_` can make the program load other code")]
    LoadsCode,
    #[error("`{0}` looks like a credential, which is not removed from the output; use `env_from`")]
    InheritedCredential(EnvName),
    #[error("`{0}` is already a child variable in `env_from`")]
    InheritedTwice(EnvName),
    #[error("`gh` may not inherit variables; it would use your own login or settings")]
    GhInherits,
    #[error(transparent)]
    Value(#[from] ValueError),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {reason}")]
pub struct ProfileError {
    pub field: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileErrors(pub(super) Vec<ProfileError>);

impl std::error::Error for ProfileErrors {}

impl ProfileErrors {
    pub fn as_slice(&self) -> &[ProfileError] {
        &self.0
    }
}

impl fmt::Display for ProfileErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.0.iter().map(ToString::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}

pub fn review_file(file: &CliFile) -> Result<Vec<ReviewedProfile>, ProfileErrors> {
    let mut profiles = Vec::new();
    let mut errors = Vec::new();
    for (path, command) in file.commands() {
        if command.exposure == Exposure::Disabled {
            continue;
        }
        match review_profile(file, path) {
            Ok(profile) => profiles.push(profile),
            Err(found) => errors.extend(found.0),
        }
    }
    errors.extend(inherited(file));
    if errors.is_empty() {
        return Ok(profiles);
    }
    errors.sort_by_key(|error| error.reason != Reason::MissingSandbox);
    errors.dedup_by(|a, b| a.reason == Reason::MissingSandbox && a == b);
    Err(ProfileErrors(errors))
}

fn inherited(file: &CliFile) -> Vec<ProfileError> {
    let names = file
        .sandbox()
        .map_or(&[][..], |sandbox| &sandbox.inherit_env);
    if is_gh(file.binary()) && !names.is_empty() {
        return vec![ProfileError {
            field: "sandbox.inherit_env".to_string(),
            reason: Reason::GhInherits,
        }];
    }
    names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            Some(ProfileError {
                field: format!("sandbox.inherit_env[{index}]"),
                reason: refused_variable(file, name)?,
            })
        })
        .collect()
}

fn refused_variable(file: &CliFile, name: &EnvName) -> Option<Reason> {
    let upper = name.as_str().to_ascii_uppercase();
    if upper.starts_with("LD_") || upper.starts_with("DYLD_") {
        return Some(Reason::LoadsCode);
    }
    if upper
        .split('_')
        .any(|word| matches!(word, "TOKEN" | "KEY" | "SECRET" | "PASSWORD"))
    {
        return Some(Reason::InheritedCredential(name.clone()));
    }
    file.commands()
        .values()
        .any(|command| command.env_from.contains_key(name))
        .then(|| Reason::InheritedTwice(name.clone()))
}

pub fn review_profile(
    file: &CliFile,
    path: &CommandPath,
) -> Result<ReviewedProfile, ProfileErrors> {
    let refuse = |reason| {
        ProfileErrors(vec![ProfileError {
            field: command_field(path),
            reason,
        }])
    };
    let command = file
        .commands()
        .get(path)
        .ok_or_else(|| refuse(Reason::UnknownCommand))?;
    if command.exposure == Exposure::Disabled {
        return Err(refuse(Reason::Disabled));
    }
    let mut review = Review {
        binary: file.binary(),
        path,
        command,
        switches: switches(command),
        operands: operands(command),
        errors: Vec::new(),
    };
    if file.sandbox().is_none() {
        review.errors.push(ProfileError {
            field: "sandbox".to_string(),
            reason: Reason::MissingSandbox,
        });
    }
    let value_forms = review.value_forms();
    review.fields();
    review.input_names();
    review.credentials();
    let listed = listed_subcommand(file, path, command);
    if let Some((parent, child)) = listed {
        review.refuse_text_operands(&Reason::RunsSubcommand(parent.clone(), child.clone()));
    }
    let binary = file.binary().as_str().to_ascii_lowercase();
    match binary.as_str() {
        "fd" | "fdfind" => review.fd(),
        "rg" => review.rg(),
        "gh" => review.gh(),
        "ffprobe" => review.ffprobe(),
        "ffmpeg" => review.ffmpeg(),
        _ => {}
    }
    review.restrictions(&value_forms);
    let needs_declaration = !matches!(
        binary.as_str(),
        "fd" | "fdfind" | "rg" | "ffprobe" | "ffmpeg"
    );
    if needs_declaration && listed.is_none() && !command.no_subcommands {
        review.refuse_text_operands(&Reason::UndeclaredSubcommands(path.clone()));
    }
    if !review.errors.is_empty() {
        return Err(ProfileErrors(review.errors));
    }
    let is_gh = is_gh(file.binary());
    Ok(ReviewedProfile {
        binary: file.binary().clone(),
        path: path.clone(),
        command: command.clone(),
        value_forms,
        is_gh_api: is_gh && review.is_gh_api(),
        is_gh_view: is_gh && review.is_gh_view(),
        is_ffprobe: file.binary().as_str().eq_ignore_ascii_case("ffprobe"),
    })
}

fn is_gh(binary: &BinaryName) -> bool {
    binary.as_str().eq_ignore_ascii_case("gh")
}

fn listed_subcommand<'a>(
    file: &'a CliFile,
    path: &'a CommandPath,
    command: &'a CliCommand,
) -> Option<(&'a CommandPath, &'a CommandPath)> {
    file.commands()
        .iter()
        .filter(|(other, _)| *other != path)
        .flat_map(|(other, listed)| std::iter::once(other).chain(&listed.aliases))
        .find_map(|child| {
            std::iter::once(path)
                .chain(&command.aliases)
                .find(|parent| child.words().starts_with(parent.words()))
                .map(|parent| (parent, child))
        })
}

pub(super) fn command_field(path: &CommandPath) -> String {
    format!("commands.\"{path}\"")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Caller,
    Fixed,
    Output,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Absent,
    UnreviewedText,
    UnreviewedPath,
    Literal,
    Choice,
    Number,
    File,
    Directory,
    JsonObject,
}

impl Shape {
    fn of_kind(kind: &ValueKind) -> Self {
        match kind {
            ValueKind::Free => Self::UnreviewedText,
            ValueKind::Path => Self::UnreviewedPath,
            ValueKind::Literal => Self::Literal,
            ValueKind::Choice(_) => Self::Choice,
            ValueKind::Number => Self::Number,
            ValueKind::File => Self::File,
            ValueKind::Directory => Self::Directory,
            ValueKind::JsonObject => Self::JsonObject,
        }
    }

    fn of_value(value: &ArgValue) -> Self {
        match value {
            ArgValue::Free(_) => Self::UnreviewedText,
            ArgValue::Path(_) => Self::UnreviewedPath,
            ArgValue::Literal(_) => Self::Literal,
            ArgValue::Choice(_) => Self::Choice,
            ArgValue::Number(_) => Self::Number,
            ArgValue::File(_) => Self::File,
            ArgValue::Directory(_) => Self::Directory,
        }
    }

    fn unreviewed(self) -> Option<Reason> {
        match self {
            Self::UnreviewedText => Some(Reason::UnreviewedText),
            Self::UnreviewedPath => Some(Reason::UnreviewedPath),
            _ => None,
        }
    }
}

struct Switch<'a> {
    source: Source,
    field: String,
    value_field: String,
    name: &'a FlagName,
    shape: Shape,
    texts: Vec<String>,
    optional: bool,
    single: bool,
    required: bool,
}

struct Operand {
    field: String,
    shape: Shape,
    position: usize,
    many: bool,
}

fn fixed_text(value: &ArgValue) -> String {
    match value {
        ArgValue::Choice(choice) => choice.to_string(),
        ArgValue::Number(number) => number.to_string(),
        ArgValue::Free(text) | ArgValue::Literal(text) => text.clone(),
        ArgValue::Path(path) | ArgValue::File(path) | ArgValue::Directory(path) => {
            path.to_string_lossy().into_owned()
        }
    }
}

fn switches(command: &CliCommand) -> Vec<Switch<'_>> {
    let caller = command.flags.iter().enumerate().map(|(index, flag)| {
        let texts = match flag.value.as_ref().and_then(|value| value.default()) {
            Some(DefaultValue::Choice(choice)) => vec![choice.to_string()],
            Some(DefaultValue::Literal(text)) => vec![text.clone()],
            None => Vec::new(),
        };
        Switch {
            source: Source::Caller,
            field: format!("flags[{index}]"),
            value_field: format!("flags[{index}].value.kind"),
            name: &flag.name,
            shape: flag
                .value
                .as_ref()
                .map_or(Shape::Absent, |value| Shape::of_kind(value.kind())),
            texts,
            optional: flag.arity == Arity::Optional,
            single: flag.arity == Arity::One,
            required: flag.required,
        }
    });
    let fixed = command
        .fixed
        .iter()
        .enumerate()
        .map(|(index, (name, value))| Switch {
            source: Source::Fixed,
            field: format!("fixed[{index}]"),
            value_field: format!("fixed[{index}].value"),
            name,
            shape: value.as_ref().map_or(Shape::Absent, Shape::of_value),
            texts: value.iter().map(fixed_text).collect(),
            optional: false,
            single: true,
            required: true,
        });
    let output = command.output.flag().map(|name| Switch {
        source: Source::Output,
        field: "output".to_string(),
        value_field: "output".to_string(),
        name,
        shape: Shape::Absent,
        texts: Vec::new(),
        optional: false,
        single: true,
        required: true,
    });
    caller.chain(fixed).chain(output).collect()
}

fn operands(command: &CliCommand) -> Vec<Operand> {
    let operand = |field: String, position: usize, arg: &CliArg| Operand {
        field: format!("{field}.kind"),
        shape: Shape::of_kind(&arg.kind),
        position,
        many: arg.arity == Arity::Many,
    };
    command
        .args
        .iter()
        .enumerate()
        .flat_map(|(index, positional)| match positional {
            Positional::One(arg) => vec![operand(format!("args[{index}]"), index, arg)],
            Positional::OneOf(args) => args
                .as_slice()
                .iter()
                .enumerate()
                .map(|(choice, arg)| operand(format!("args[{index}][{choice}]"), index, arg))
                .collect(),
        })
        .collect()
}

fn spelled(name: &FlagName, list: &[&str]) -> Option<String> {
    list.iter()
        .find(|spelling| name.is_spelled(spelling))
        .map(ToString::to_string)
}

fn single_dash_spelled(name: &FlagName, list: &[&str]) -> Option<String> {
    list.iter()
        .find(|word| name.is_spelled(&format!("-{word}")) || name.is_spelled(&format!("--{word}")))
        .map(|word| format!("-{word}"))
}

pub(super) fn reads_file(text: &str) -> bool {
    text.starts_with('@')
        || text
            .split_once('=')
            .is_some_and(|(_, value)| value.starts_with('@'))
}

const GH_API_FIELDS: &[&str] = &["-F", "--field", "-f", "--raw-field"];

const FILE: &str = "an existing `file`";
const DIRECTORY: &str = "an existing `directory`";

const FFPROBE_FLAGS: &[&str] = &[
    "analyzeduration",
    "bitexact",
    "byte_binary_prefix",
    "count_frames",
    "count_packets",
    "hide_banner",
    "i",
    "loglevel",
    "of",
    "output_format",
    "pretty",
    "prefix",
    "print_format",
    "probesize",
    "read_intervals",
    "select_streams",
    "sexagesimal",
    "show_chapters",
    "show_data",
    "show_entries",
    "show_error",
    "show_format",
    "show_frames",
    "show_packets",
    "show_programs",
    "show_stream_groups",
    "show_streams",
    "unit",
    "v",
];
const FFPROBE_FIXED_FLAGS: &[&str] = &["f", "format_whitelist", "protocol_whitelist"];
const FFPROBE_FORMATS: &[&str] = &[
    "3g2", "3gp", "aac", "aiff", "avi", "flac", "flv", "m4a", "matroska", "mj2", "mov", "mp3",
    "mp4", "mpeg", "mpegts", "ogg", "wav", "webm",
];

struct Review<'a> {
    binary: &'a BinaryName,
    path: &'a CommandPath,
    command: &'a CliCommand,
    switches: Vec<Switch<'a>>,
    operands: Vec<Operand>,
    errors: Vec<ProfileError>,
}

impl Review<'_> {
    fn fail(&mut self, field: &str, reason: Reason) {
        let command = command_field(self.path);
        self.errors.push(ProfileError {
            field: if field.is_empty() {
                command
            } else {
                format!("{command}.{field}")
            },
            reason,
        });
    }

    fn fail_all(&mut self, failures: Vec<(String, Reason)>) {
        for (field, reason) in failures {
            self.fail(&field, reason);
        }
    }

    fn banned(&self, what: impl Into<String>) -> Reason {
        Reason::Banned(what.into(), self.binary.clone())
    }

    fn check_switches(&mut self, check: impl Fn(&Self, &Switch<'_>) -> Option<(String, Reason)>) {
        let failures = self
            .switches
            .iter()
            .filter_map(|switch| check(self, switch))
            .collect();
        self.fail_all(failures);
    }

    fn check_operands(&mut self, check: impl Fn(&Operand) -> Option<&'static str>) {
        let failures = self
            .operands
            .iter()
            .filter(|operand| operand.shape.unreviewed().is_none())
            .filter_map(|operand| {
                check(operand).map(|kind| (operand.field.clone(), Reason::WrongKind(kind)))
            })
            .collect();
        self.fail_all(failures);
    }

    fn refuse_text_operands(&mut self, reason: &Reason) {
        let failures = self
            .operands
            .iter()
            .filter(|operand| {
                matches!(
                    operand.shape,
                    Shape::Literal | Shape::Choice | Shape::JsonObject
                )
            })
            .map(|operand| (operand.field.clone(), reason.clone()))
            .collect();
        self.fail_all(failures);
    }

    fn names(&self) -> impl Iterator<Item = Vec<&str>> + '_ {
        std::iter::once(self.path)
            .chain(&self.command.aliases)
            .map(|path| path.words().iter().map(|word| word.as_str()).collect())
    }

    fn is_named(&self, words: &[&str]) -> bool {
        self.names().any(|name| name[1..] == *words)
    }

    fn value_forms(&mut self) -> BTreeMap<FlagName, ValueForm> {
        let equals = &self.command.equals;
        let failures = equals
            .iter()
            .enumerate()
            .filter(|(_, listed)| {
                !matches!(listed, FlagName::Long(_))
                    || !self
                        .switches
                        .iter()
                        .any(|switch| switch.shape != Shape::Absent && switch.name.overlaps(listed))
            })
            .map(|(index, _)| (format!("equals[{index}]"), Reason::InvalidEquals))
            .collect();
        let forms = self
            .switches
            .iter()
            .filter(|switch| switch.shape != Shape::Absent)
            .map(|switch| {
                let is_attached = equals.iter().any(|listed| listed.overlaps(switch.name));
                let form = switch
                    .name
                    .long()
                    .filter(|_| is_attached)
                    .cloned()
                    .map_or(ValueForm::Separate, ValueForm::LongEquals);
                (switch.name.clone(), form)
            })
            .collect::<BTreeMap<_, _>>();
        self.fail_all(failures);
        self.check_switches(|_, switch| {
            let separate = forms.get(switch.name) == Some(&ValueForm::Separate);
            if separate && switch.optional {
                return Some((switch.field.clone(), Reason::OptionalValue));
            }
            let dashed = switch.source == Source::Fixed
                && switch.texts.iter().any(|text| text.starts_with('-'));
            (separate && dashed).then(|| (switch.value_field.clone(), Reason::LeadingDash))
        });
        forms
    }

    fn fields(&mut self) {
        if self.command.passthrough {
            self.fail("passthrough", Reason::Passthrough);
        }
        self.check_switches(|_, switch| {
            Some((switch.value_field.clone(), switch.shape.unreviewed()?))
        });
        let failures = self
            .operands
            .iter()
            .filter_map(|operand| Some((operand.field.clone(), operand.shape.unreviewed()?)))
            .collect();
        self.fail_all(failures);
    }

    fn credentials(&mut self) {
        for child in self.command.env_from.keys() {
            if !(is_gh(self.binary) && child.as_str() == "GH_TOKEN") {
                let reason = Reason::UnreviewedCredential(self.binary.clone());
                self.fail(&format!("env_from.{child}"), reason);
            }
        }
    }

    fn input_names(&mut self) {
        let flags = self
            .command
            .flags
            .iter()
            .enumerate()
            .flat_map(|(index, flag)| {
                let names = flag.name.input_names().into_iter();
                names.map(move |name| (format!("flags[{index}]"), name))
            });
        let args = self
            .command
            .args
            .iter()
            .enumerate()
            .flat_map(|(index, arg)| {
                let names = arg.args().iter().map(|arg| arg.name.to_string());
                names.map(move |name| (format!("args[{index}]"), name))
            });
        let mut seen = BTreeSet::new();
        let failures = flags
            .chain(args)
            .filter(|(_, name)| !seen.insert(name.clone()))
            .map(|(field, name)| (field, Reason::AmbiguousInput(name)))
            .collect();
        self.fail_all(failures);
    }

    fn ban_flags(&mut self, list: &[&str]) {
        self.check_switches(|review, switch| {
            let banned = match switch.name {
                FlagName::SingleDashLong(cluster) => Some(format!("-{}", cluster.as_str())),
                name => spelled(name, list),
            }?;
            Some((switch.field.clone(), review.banned(banned)))
        });
    }

    fn fixed_only(&mut self, list: &[&str]) {
        self.check_switches(|_, switch| {
            let name = spelled(switch.name, list).filter(|_| switch.source != Source::Fixed)?;
            Some((switch.field.clone(), Reason::FixedOnly(name)))
        });
    }

    fn flag_kind(&mut self, list: &[&str], shape: Shape, kind: &'static str) {
        self.check_switches(|_, switch| {
            spelled(switch.name, list)?;
            (switch.shape != shape && switch.shape.unreviewed().is_none())
                .then(|| (switch.value_field.clone(), Reason::WrongKind(kind)))
        });
    }

    fn search_operands(&mut self, has_pattern_operand: bool) {
        self.check_operands(|operand| {
            let is_pattern = has_pattern_operand && operand.position == 0 && !operand.many;
            (!is_pattern && !matches!(operand.shape, Shape::File | Shape::Directory))
                .then_some("a `file` or `directory`")
        });
    }

    fn fd(&mut self) {
        self.ban_flags(&[
            "-x",
            "--exec",
            "-X",
            "--exec-batch",
            "-L",
            "--follow",
            "--dereference",
            "-l",
            "--list-details",
            "--base-directory",
        ]);
        self.flag_kind(&["--ignore-file"], Shape::File, FILE);
        self.flag_kind(&["--search-path"], Shape::Directory, DIRECTORY);
        self.search_operands(true);
    }

    fn rg(&mut self) {
        self.ban_flags(&[
            "-L",
            "--follow",
            "-z",
            "--search-zip",
            "--pre",
            "--hostname-bin",
        ]);
        self.flag_kind(&["-f", "--file", "--ignore-file"], Shape::File, FILE);
        let replaces_pattern = ["-e", "--regexp", "-f", "--file", "--files", "--type-list"];
        let has_pattern_operand = !self
            .switches
            .iter()
            .any(|switch| spelled(switch.name, &replaces_pattern).is_some());
        self.search_operands(has_pattern_operand);
        let is_fixed = self
            .switches
            .iter()
            .any(|switch| switch.source == Source::Fixed && switch.name.is_spelled("--no-config"));
        if !is_fixed {
            self.fail("fixed", Reason::MissingFixed("--no-config"));
        }
        self.flag_kind(&["--no-config"], Shape::Absent, "left out");
    }

    fn is_gh_api(&self) -> bool {
        self.names().any(|name| name.get(1) == Some(&"api"))
    }

    fn is_gh_view(&self) -> bool {
        self.is_named(&["pr", "view"]) || self.is_named(&["issue", "view"])
    }

    fn gh(&mut self) {
        let takes_subcommand = self.is_named(&[]) || self.is_named(&["auth"]);
        if self.is_named(&["auth", "token"]) || (takes_subcommand && !self.operands.is_empty()) {
            self.fail("", self.banned("auth token"));
        }
        self.ban_flags(&["-w", "--web"]);
        if self.is_named(&["auth", "status"]) {
            self.ban_flags(&["-t", "--show-token"]);
        }
        self.fixed_only(&["-R", "--repo", "--hostname"]);
        if self.is_gh_api() {
            self.ban_flags(&["--input"]);
            self.fixed_only(&["-F", "--field"]);
            self.check_switches(|review, switch| {
                spelled(switch.name, GH_API_FIELDS)?;
                let is_file = switch.texts.iter().any(|text| reads_file(text));
                is_file.then(|| (switch.value_field.clone(), review.banned("=@file")))
            });
        } else {
            self.flag_kind(&["-F", "--body-file", "--notes-file"], Shape::File, FILE);
        }
        let numeric = self.is_gh_view();
        self.check_operands(|operand| match operand.shape {
            Shape::Number => None,
            _ if numeric => Some("a `number`"),
            Shape::Literal => Some("a number, choice or path; text could be a URL"),
            _ => None,
        });
    }

    fn ffprobe(&mut self) {
        let command = command_field(self.path);
        let failures = (0..self.command.equals.len())
            .map(|index| format!("equals[{index}]"))
            .filter(|field| {
                let field = format!("{command}.{field}");
                !self.errors.iter().any(|error| error.field == field)
            })
            .map(|field| (field, Reason::SeparateValue))
            .collect();
        self.fail_all(failures);
        self.check_switches(|_, switch| {
            if matches!(switch.name, FlagName::Both(..)) {
                return Some((
                    switch.field.clone(),
                    Reason::TwoSpellings(switch.name.clone()),
                ));
            }
            if single_dash_spelled(switch.name, FFPROBE_FLAGS).is_some() {
                return None;
            }
            let reason = match single_dash_spelled(switch.name, FFPROBE_FIXED_FLAGS) {
                Some(_) if switch.source == Source::Fixed => return None,
                Some(name) => Reason::FixedOnly(name),
                None => Reason::UnreviewedFlag(switch.name.clone()),
            };
            Some((switch.field.clone(), reason))
        });
        self.fixed_values("-protocol_whitelist", "`file`", |text| text == "file");
        self.fixed_values("-format_whitelist", "a list of reviewed formats", |text| {
            text.split(',')
                .all(|format| FFPROBE_FORMATS.contains(&format))
        });
        self.check_switches(|_, switch| {
            single_dash_spelled(switch.name, &["f"])?;
            let reviewed = switch.source != Source::Fixed
                || (switch.texts.len() == 1
                    && switch
                        .texts
                        .iter()
                        .all(|text| FFPROBE_FORMATS.contains(&text.as_str())));
            (!reviewed).then(|| {
                let reason = Reason::WrongKind("a list of reviewed formats");
                (switch.value_field.clone(), reason)
            })
        });
        self.check_switches(|_, switch| {
            single_dash_spelled(switch.name, &["i"])?;
            (switch.shape != Shape::File && switch.shape.unreviewed().is_none())
                .then(|| (switch.value_field.clone(), Reason::WrongKind(FILE)))
        });
        self.check_operands(|operand| (operand.shape != Shape::File).then_some(FILE));
        let has_input = !self.operands.is_empty()
            || self
                .switches
                .iter()
                .any(|switch| single_dash_spelled(switch.name, &["i"]).is_some());
        if !has_input {
            self.fail("args", Reason::WrongKind(FILE));
        }
    }

    fn fixed_values(
        &mut self,
        flag: &'static str,
        kind: &'static str,
        accepts: impl Fn(&str) -> bool,
    ) {
        let is_flag = |switch: &Switch<'_>| {
            switch.source == Source::Fixed
                && single_dash_spelled(switch.name, &[flag.trim_start_matches('-')]).is_some()
        };
        if !self.switches.iter().any(is_flag) {
            self.fail("fixed", Reason::MissingFixed(flag));
        }
        self.check_switches(|_, switch| {
            let accepted = switch.texts.len() == 1 && switch.texts.iter().all(|text| accepts(text));
            (is_flag(switch) && !accepted)
                .then(|| (switch.value_field.clone(), Reason::WrongKind(kind)))
        });
    }

    fn ffmpeg(&mut self) {
        self.check_switches(|review, switch| {
            let name = single_dash_spelled(switch.name, &["y"])?;
            Some((switch.field.clone(), review.banned(name)))
        });
        self.fail("", Reason::NoReviewedOperation);
    }

    fn restrictions(&mut self, value_forms: &BTreeMap<FlagName, ValueForm>) {
        let conditions = lift_conditions(self.binary, self.path)
            .filter(|_| self.command.allow_restricted)
            .unwrap_or_default();
        let is_lifted = !conditions.is_empty();
        if self.command.allow_restricted && !is_lifted {
            self.fail("allow_restricted", Reason::NothingToLift);
        }
        for condition in conditions {
            self.condition(condition, value_forms);
        }
        let own_name: Vec<&str> = self.path.words().iter().map(|word| word.as_str()).collect();
        let has_args = !self.operands.is_empty();
        let failures = self
            .names()
            .filter(|name| !is_lifted || *name != own_name)
            .filter(|name| restrictions(self.binary).any(|row| row.bans(name, has_args)))
            .map(|name| (String::new(), self.banned(name.join(" "))))
            .collect();
        self.fail_all(failures);
        for row in restrictions(self.binary) {
            match row.target {
                Target::Flags(flags) => self.ban_flags(flags),
                Target::Unfixed { flag, value } => self.always_fixed(flag, value),
                _ => {}
            }
        }
    }

    fn condition(&mut self, condition: &Condition, value_forms: &BTreeMap<FlagName, ValueForm>) {
        match condition {
            Condition::WriteExposure => {
                if self.command.exposure != Exposure::Write {
                    self.fail("exposure", Reason::NeedsWrite);
                }
            }
            Condition::RequiredFlag(names) => self.needs_flag(names),
            Condition::JsonObjectArg => {
                let takes_one_object = matches!(
                    self.command.args.as_slice(),
                    [Positional::One(arg)]
                        if arg.kind == ValueKind::JsonObject && arg.arity == Arity::One
                );
                if !takes_one_object {
                    self.fail("args", Reason::WrongKind("one required `json_object`"));
                }
            }
            Condition::NoArgs => {
                if !self.operands.is_empty() {
                    self.fail("args", self.banned("COMMAND"));
                }
            }
            Condition::WithoutFlags(flags) => self.ban_flags(flags),
            Condition::SeparateValuesOnlyFor(flags) => self.check_switches(|_, switch| {
                let name = spelling(switch.name);
                let is_separate = value_forms.get(switch.name) == Some(&ValueForm::Separate);
                (is_separate && !flags.contains(&name.as_str()))
                    .then(|| (switch.field.clone(), Reason::NoSeparateValue(name)))
            }),
        }
    }

    fn needs_flag(&mut self, names: &[&str]) {
        let found: Vec<_> = self
            .switches
            .iter()
            .filter(|switch| {
                switch.source != Source::Output && names.contains(&spelling(switch.name).as_str())
            })
            .collect();
        let is_filled = matches!(found.as_slice(), [flag]
            if flag.required
                && flag.single
                && matches!(flag.shape, Shape::Literal | Shape::Choice)
                && (flag.source == Source::Caller
                    || flag.texts.iter().all(|text| !text.trim().is_empty())));
        if !is_filled {
            self.fail("", Reason::NeedsFlag(names.join(", ")));
        }
    }

    fn always_fixed(&mut self, flag: &'static str, value: &'static str) {
        self.fixed_only(&[flag]);
        let is_flag =
            |switch: &Switch<'_>| switch.source == Source::Fixed && switch.name.is_spelled(flag);
        let is_attached = self
            .command
            .equals
            .iter()
            .any(|listed| listed.is_spelled(flag));
        if !is_attached || !self.switches.iter().any(is_flag) {
            self.fail("fixed", Reason::MissingFixedValue(flag, value));
        }
        self.check_switches(|_, switch| {
            (is_flag(switch) && switch.texts != [value])
                .then(|| (switch.value_field.clone(), Reason::NotFixedTo(value)))
        });
    }
}
