use super::names::{
    BinaryName, Choice, CommandPath, FlagName, InvalidName, JsonField, NonEmpty, ToolVersion,
    ValueName,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exposure {
    #[default]
    Disabled,
    ReadOnly,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arity {
    #[default]
    One,
    Optional,
    Many,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    #[default]
    Free,
    Choice(NonEmpty<Choice>),
    Path,
    Number,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultValue {
    Choice(Choice),
    Literal(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid default `{0}`: not one of the choices")]
pub struct InvalidDefault(String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliFlag {
    pub name: FlagName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<ValueSpec>,
    #[serde(default)]
    pub arity: Arity,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliArg {
    pub name: ValueName,
    #[serde(default)]
    pub kind: ValueKind,
    #[serde(default)]
    pub arity: Arity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Positional {
    One(CliArg),
    OneOf(NonEmpty<CliArg>),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArgValue {
    Choice(Choice),
    Path(PathBuf),
    Number(i64),
    Free(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliCommand {
    #[serde(default)]
    pub exposure: Exposure,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub passthrough: bool,
    #[serde(default)]
    pub aliases: Vec<CommandPath>,
    #[serde(default)]
    pub output: OutputMode,
    #[serde(default)]
    pub args: Vec<Positional>,
    #[serde(default, with = "fixed_flags")]
    pub fixed: Vec<(FlagName, Option<ArgValue>)>,
    #[serde(default)]
    pub flags: Vec<CliFlag>,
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
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FixedFlag {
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CliFileToml")]
pub struct CliFile {
    binary: BinaryName,
    version: ToolVersion,
    commands: BTreeMap<CommandPath, CliCommand>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Deserialize)]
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CliFileToml {
    binary: BinaryName,
    version: ToolVersion,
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
        Self::new(raw.binary, raw.version, commands)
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

    pub fn binary(&self) -> &BinaryName {
        &self.binary
    }

    pub fn version(&self) -> &ToolVersion {
        &self.version
    }

    pub fn commands(&self) -> &BTreeMap<CommandPath, CliCommand> {
        &self.commands
    }
}
