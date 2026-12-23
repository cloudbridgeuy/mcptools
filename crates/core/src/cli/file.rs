use super::names::{
    BinaryName, Choice, CommandPath, EnvName, FlagName, InvalidName, JsonField, NonEmpty,
    ToolVersion, ValueName,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Exposure {
    #[default]
    Disabled,
    ReadOnly,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Arity {
    #[default]
    One,
    Optional,
    Many,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    #[default]
    Free,
    Literal,
    Choice(NonEmpty<Choice>),
    Path,
    File,
    Directory,
    Number,
    JsonObject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultValue {
    Choice(Choice),
    Literal(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid default `{0}`: not one of the choices")]
pub struct InvalidDefault(String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "ValueSpecToml", into = "ValueSpecToml")]
pub struct ValueSpec {
    name: ValueName,
    kind: ValueKind,
    default: Option<DefaultValue>,
}

impl ValueSpec {
    pub fn new(name: ValueName, kind: ValueKind) -> Self {
        Self {
            name,
            kind,
            default: None,
        }
    }

    pub fn with_default(self, text: String) -> Result<Self, InvalidDefault> {
        let default = match &self.kind {
            ValueKind::Choice(choices) => choices
                .as_slice()
                .iter()
                .find(|choice| choice.as_str() == text)
                .cloned()
                .map(DefaultValue::Choice)
                .ok_or(InvalidDefault(text))?,
            _ => DefaultValue::Literal(text),
        };
        Ok(Self {
            default: Some(default),
            ..self
        })
    }

    pub fn name(&self) -> &ValueName {
        &self.name
    }

    pub fn kind(&self) -> &ValueKind {
        &self.kind
    }

    pub fn default(&self) -> Option<&DefaultValue> {
        self.default.as_ref()
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ValueSpecToml {
    name: ValueName,
    #[serde(default)]
    kind: ValueKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<String>,
}

impl TryFrom<ValueSpecToml> for ValueSpec {
    type Error = InvalidDefault;

    fn try_from(raw: ValueSpecToml) -> Result<Self, InvalidDefault> {
        let spec = Self::new(raw.name, raw.kind);
        match raw.default {
            Some(text) => spec.with_default(text),
            None => Ok(spec),
        }
    }
}

impl From<ValueSpec> for ValueSpecToml {
    fn from(spec: ValueSpec) -> Self {
        Self {
            name: spec.name,
            kind: spec.kind,
            default: spec.default.map(|default| match default {
                DefaultValue::Choice(choice) => choice.into(),
                DefaultValue::Literal(text) => text,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CliFlag {
    pub name: FlagName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<ValueSpec>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(default)]
    pub arity: Arity,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CliArg {
    pub name: ValueName,
    #[serde(default)]
    pub kind: ValueKind,
    #[serde(default)]
    pub arity: Arity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Positional {
    One(CliArg),
    OneOf(NonEmpty<CliArg>),
}

impl Positional {
    pub fn args(&self) -> &[CliArg] {
        match self {
            Self::One(arg) => std::slice::from_ref(arg),
            Self::OneOf(args) => args.as_slice(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputMode {
    Json {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flag: Option<FlagName>,
        #[serde(default)]
        fields: Vec<JsonField>,
    },
    Ndjson {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flag: Option<FlagName>,
    },
    Lines,
    #[default]
    Text,
}

impl OutputMode {
    pub fn flag(&self) -> Option<&FlagName> {
        match self {
            Self::Json { flag, .. } | Self::Ndjson { flag } => flag.as_ref(),
            Self::Lines | Self::Text => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArgValue {
    Choice(Choice),
    Path(PathBuf),
    File(PathBuf),
    Directory(PathBuf),
    Number(i64),
    Free(String),
    Literal(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CliCommand {
    #[serde(default)]
    pub exposure: Exposure,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub passthrough: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub double_dash: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_subcommands: bool,
    #[serde(default)]
    pub allow_restricted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub equals: Vec<FlagName>,
    #[serde(default)]
    pub aliases: Vec<CommandPath>,
    #[serde(default)]
    pub output: OutputMode,
    #[serde(default)]
    pub args: Vec<Positional>,
    #[serde(default, with = "fixed_flags")]
    #[schemars(with = "Vec<fixed_flags::FixedFlag>")]
    pub fixed: Vec<(FlagName, Option<ArgValue>)>,
    #[serde(default)]
    pub flags: Vec<CliFlag>,
    #[serde(default)]
    pub env_from: BTreeMap<EnvName, EnvName>,
}

impl CliCommand {
    fn fixed_and_exposed(&self) -> Option<(&FlagName, &FlagName)> {
        self.fixed.iter().find_map(|(fixed, _)| {
            let exposed = self.flags.iter().find(|flag| flag.name.overlaps(fixed))?;
            Some((fixed, &exposed.name))
        })
    }
}

mod fixed_flags {
    use super::{ArgValue, FlagName};
    use schemars::JsonSchema;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    pub struct FixedFlag {
        flag: FlagName,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<ArgValue>,
    }

    pub fn serialize<S: Serializer>(
        fixed: &[(FlagName, Option<ArgValue>)],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            fixed
                .iter()
                .cloned()
                .map(|(flag, value)| FixedFlag { flag, value }),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<(FlagName, Option<ArgValue>)>, D::Error> {
        let fixed = Vec::<FixedFlag>::deserialize(deserializer)?;
        Ok(fixed.into_iter().map(|f| (f.flag, f.value)).collect())
    }
}

pub const MAX_TIMEOUT_SECS: u64 = 30;
pub const MAX_OUTPUT_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("must be a whole number from 1 to {0}")]
pub struct InvalidLimit(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "u64", into = "u64")]
#[schemars(extend("minimum" = 1, "maximum" = MAX))]
pub struct Limit<const MAX: u64>(u64);

impl<const MAX: u64> TryFrom<u64> for Limit<MAX> {
    type Error = InvalidLimit;

    fn try_from(value: u64) -> Result<Self, InvalidLimit> {
        if !(1..=MAX).contains(&value) {
            return Err(InvalidLimit(MAX));
        }
        Ok(Self(value))
    }
}

impl<const MAX: u64> From<Limit<MAX>> for u64 {
    fn from(limit: Limit<MAX>) -> u64 {
        limit.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliLimits {
    pub timeout: Duration,
    pub output_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sandbox {
    pub allowed_roots: NonEmpty<PathBuf>,
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inherit_env: Vec<EnvName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<Limit<MAX_TIMEOUT_SECS>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bytes: Option<Limit<MAX_OUTPUT_BYTES>>,
}

impl Sandbox {
    pub fn limits(&self) -> CliLimits {
        CliLimits {
            timeout: Duration::from_secs(self.timeout_secs.map_or(MAX_TIMEOUT_SECS, u64::from)),
            output_bytes: self.output_bytes.map_or(MAX_OUTPUT_BYTES, u64::from) as usize,
        }
    }
}

const VERSION_WORDS: [&str; 5] = ["version", "--version", "-version", "-V", "-v"];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`version_args` must start with one of `version`, `--version`, `-version`, `-V` or `-v`, and every later word must start with `-`")]
pub struct InvalidVersionArgs;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
#[schemars(extend(
    "minItems" = 1,
    "prefixItems" = [{"enum": VERSION_WORDS}],
    "items" = {"type": "string", "pattern": r"^-[^\u0000]*$"}
))]
pub struct VersionArgs(Vec<String>);

impl VersionArgs {
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for VersionArgs {
    fn default() -> Self {
        Self(vec!["--version".to_string()])
    }
}

impl TryFrom<Vec<String>> for VersionArgs {
    type Error = InvalidVersionArgs;

    fn try_from(words: Vec<String>) -> Result<Self, InvalidVersionArgs> {
        let is_valid = words.split_first().is_some_and(|(first, rest)| {
            VERSION_WORDS.contains(&first.as_str())
                && rest
                    .iter()
                    .all(|word| word.starts_with('-') && !word.contains('\0'))
        });
        is_valid.then_some(Self(words)).ok_or(InvalidVersionArgs)
    }
}

impl From<VersionArgs> for Vec<String> {
    fn from(args: VersionArgs) -> Self {
        args.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidFile {
    #[error("command path `{path}` must start with the binary name `{binary}`")]
    PathOutsideBinary {
        path: CommandPath,
        binary: BinaryName,
    },
    #[error("commands `{first}` and `{second}` are the same command")]
    DuplicateCommand { first: String, second: String },
    #[error("command `{path}`: fixed flag `{fixed}` is also in flags as `{exposed}`")]
    FixedFlagExposed {
        path: CommandPath,
        fixed: FlagName,
        exposed: FlagName,
    },
    #[error("command `{path}`: alias `{alias}` already names command `{other}`")]
    AliasTaken {
        path: CommandPath,
        alias: CommandPath,
        other: CommandPath,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "CliFileToml")]
pub struct CliFile {
    binary: BinaryName,
    version: ToolVersion,
    #[serde(skip_serializing_if = "VersionArgs::is_default")]
    version_args: VersionArgs,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox: Option<Sandbox>,
    commands: BTreeMap<CommandPath, CliCommand>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
struct CommandKey {
    spelling: String,
    path: CommandPath,
}

impl TryFrom<String> for CommandKey {
    type Error = InvalidName;

    fn try_from(spelling: String) -> Result<Self, InvalidName> {
        let path = CommandPath::parse(&spelling)?;
        Ok(Self { spelling, path })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "CliFile")]
struct CliFileToml {
    binary: BinaryName,
    version: ToolVersion,
    #[serde(default)]
    version_args: VersionArgs,
    #[serde(default)]
    sandbox: Option<Sandbox>,
    #[serde(default)]
    commands: BTreeMap<CommandKey, CliCommand>,
}

impl TryFrom<CliFileToml> for CliFile {
    type Error = InvalidFile;

    fn try_from(raw: CliFileToml) -> Result<Self, InvalidFile> {
        let mut spellings = BTreeMap::new();
        let mut commands = BTreeMap::new();
        for (key, command) in raw.commands {
            if let Some(first) = spellings.insert(key.path.clone(), key.spelling.clone()) {
                return Err(InvalidFile::DuplicateCommand {
                    first,
                    second: key.spelling,
                });
            }
            commands.insert(key.path, command);
        }
        Ok(Self {
            version_args: raw.version_args,
            sandbox: raw.sandbox,
            ..Self::new(raw.binary, raw.version, commands)?
        })
    }
}

impl CliFile {
    pub fn new(
        binary: BinaryName,
        version: ToolVersion,
        commands: BTreeMap<CommandPath, CliCommand>,
    ) -> Result<Self, InvalidFile> {
        for (path, command) in &commands {
            if let Some((fixed, exposed)) = command.fixed_and_exposed() {
                return Err(InvalidFile::FixedFlagExposed {
                    path: path.clone(),
                    fixed: fixed.clone(),
                    exposed: exposed.clone(),
                });
            }
        }
        let mut names: BTreeMap<&CommandPath, &CommandPath> =
            commands.keys().map(|path| (path, path)).collect();
        for (path, command) in &commands {
            for alias in &command.aliases {
                let other = *names.entry(alias).or_insert(path);
                if other != path {
                    return Err(InvalidFile::AliasTaken {
                        path: path.clone(),
                        alias: alias.clone(),
                        other: other.clone(),
                    });
                }
            }
        }
        let outside = commands
            .iter()
            .flat_map(|(path, command)| std::iter::once(path).chain(&command.aliases))
            .find(|path| !path.is_under(&binary))
            .cloned();
        match outside {
            Some(path) => Err(InvalidFile::PathOutsideBinary { path, binary }),
            None => Ok(Self {
                binary,
                version,
                version_args: VersionArgs::default(),
                sandbox: None,
                commands,
            }),
        }
    }

    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string(self)
    }

    pub fn json_schema() -> schemars::Schema {
        schemars::schema_for!(Self)
    }

    pub fn binary(&self) -> &BinaryName {
        &self.binary
    }

    pub fn version(&self) -> &ToolVersion {
        &self.version
    }

    pub fn version_args(&self) -> &VersionArgs {
        &self.version_args
    }

    pub fn sandbox(&self) -> Option<&Sandbox> {
        self.sandbox.as_ref()
    }

    pub fn commands(&self) -> &BTreeMap<CommandPath, CliCommand> {
        &self.commands
    }

    pub fn resolve(&self, name: &CommandPath) -> Option<&CommandPath> {
        self.commands
            .iter()
            .find(|(path, command)| *path == name || command.aliases.contains(name))
            .map(|(path, _)| path)
    }
}
