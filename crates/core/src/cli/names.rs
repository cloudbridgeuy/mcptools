use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {what} `{value}`: expected {expected}")]
pub struct InvalidName {
    what: &'static str,
    value: String,
    expected: &'static str,
}

const WORD_RULE: &str = "a letter or digit, then letters, digits, `_`, `-`, `.` or `+`";

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

fn parse_word(what: &'static str, value: &str) -> Result<String, InvalidName> {
    if value.starts_with(|c: char| c.is_ascii_alphanumeric()) && value.chars().all(is_word_char) {
        Ok(value.to_string())
    } else {
        Err(InvalidName {
            what,
            value: value.to_string(),
            expected: WORD_RULE,
        })
    }
}

macro_rules! string_conversions {
    ($type:ident) => {
        impl TryFrom<String> for $type {
            type Error = InvalidName;

            fn try_from(value: String) -> Result<Self, InvalidName> {
                Self::parse(&value)
            }
        }

        impl From<$type> for String {
            fn from(value: $type) -> String {
                value.to_string()
            }
        }
    };
}

macro_rules! word_type {
    ($type:ident, $inner:ty, $wrap:expr, $what:literal) => {
        #[derive(
            Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(try_from = "String", into = "String")]
        pub struct $type($inner);

        impl $type {
            pub fn parse(value: &str) -> Result<Self, InvalidName> {
                parse_word($what, value).map($wrap).map(Self)
            }

            pub fn as_str(&self) -> &str {
                self.0.as_ref()
            }
        }

        impl AsRef<str> for $type {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        string_conversions!($type);
    };
}

word_type!(Word, String, std::convert::identity, "word");
word_type!(BinaryName, String, std::convert::identity, "binary name");
word_type!(LongFlag, Word, Word, "long flag");
word_type!(ValueName, Word, Word, "value name");
word_type!(Choice, Word, Word, "choice");
word_type!(JsonField, Word, Word, "JSON field");

impl ValueName {
    pub fn from_label(label: &str) -> Result<Self, InvalidName> {
        let slug = label
            .split(|c| !is_word_char(c))
            .map(|part| part.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        Self::parse(if slug.is_empty() { label } else { &slug })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String", into = "String")]
pub struct ToolVersion(String);

impl ToolVersion {
    pub fn parse(value: &str) -> Result<Self, InvalidName> {
        let version = value.trim();
        if version.is_empty() || version.chars().any(char::is_control) {
            return Err(InvalidName {
                what: "tool version",
                value: value.to_string(),
                expected: "one non-empty line",
            });
        }
        Ok(Self(version.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ToolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

string_conversions!(ToolVersion);

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
pub struct EnvName(String);

impl EnvName {
    pub fn parse(value: &str) -> Result<Self, InvalidName> {
        let is_name = value.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_name {
            return Err(InvalidName {
                what: "environment variable name",
                value: value.to_string(),
                expected: "a letter or `_`, then letters, digits or `_`",
            });
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EnvName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

string_conversions!(EnvName);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShortFlag(char);

impl ShortFlag {
    pub fn parse(value: char) -> Result<Self, InvalidName> {
        if value.is_ascii_alphanumeric() || value == '?' {
            Ok(Self(value))
        } else {
            Err(InvalidName {
                what: "short flag",
                value: value.to_string(),
                expected: "one letter, digit or `?`",
            })
        }
    }

    pub fn as_char(self) -> char {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SingleDashName(Word);

impl SingleDashName {
    pub fn parse(value: &str) -> Result<Self, InvalidName> {
        let word = Word::parse(value)?;
        if word.as_str().len() < 2 {
            return Err(InvalidName {
                what: "single-dash flag",
                value: value.to_string(),
                expected: "at least two characters",
            });
        }
        Ok(Self(word))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
pub enum FlagName {
    Long(LongFlag),
    Short(ShortFlag),
    Both(LongFlag, ShortFlag),
    SingleDashLong(SingleDashName),
}

impl FlagName {
    pub fn parse(value: &str) -> Result<Self, InvalidName> {
        if let Some((short, long)) = value.split_once(", ") {
            if let (Self::Short(short), Self::Long(long)) =
                (Self::parse_one(short)?, Self::parse_one(long)?)
            {
                return Ok(Self::Both(long, short));
            }
            return Err(Self::invalid(value));
        }
        Self::parse_one(value)
    }

    fn parse_one(value: &str) -> Result<Self, InvalidName> {
        if let Some(long) = value.strip_prefix("--") {
            return LongFlag::parse(long).map(Self::Long);
        }
        let name = value
            .strip_prefix('-')
            .ok_or_else(|| Self::invalid(value))?;
        let mut chars = name.chars();
        match (chars.next(), chars.next()) {
            (Some(short), None) => ShortFlag::parse(short).map(Self::Short),
            _ => SingleDashName::parse(name).map(Self::SingleDashLong),
        }
    }

    fn invalid(value: &str) -> InvalidName {
        InvalidName {
            what: "flag name",
            value: value.to_string(),
            expected: "`--long`, `-s`, `-s, --long` or `-word`",
        }
    }

    pub fn is_spelled(&self, spelling: &str) -> bool {
        self.to_string().split(", ").any(|name| name == spelling)
    }

    pub fn long(&self) -> Option<&LongFlag> {
        match self {
            Self::Long(long) | Self::Both(long, _) => Some(long),
            Self::Short(_) | Self::SingleDashLong(_) => None,
        }
    }

    pub fn input_names(&self) -> BTreeSet<String> {
        self.to_string()
            .split(", ")
            .map(|spelling| spelling.trim_start_matches('-').to_string())
            .collect()
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        other
            .to_string()
            .split(", ")
            .any(|spelling| self.is_spelled(spelling))
    }
}

impl fmt::Display for FlagName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Long(long) => write!(f, "--{long}"),
            Self::Short(short) => write!(f, "-{}", short.0),
            Self::Both(long, short) => write!(f, "-{}, --{long}", short.0),
            Self::SingleDashLong(name) => write!(f, "-{}", name.as_str()),
        }
    }
}

string_conversions!(FlagName);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected at least one item")]
pub struct EmptyList;

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "Vec<T>", into = "Vec<T>")]
#[serde(bound(serialize = "T: Clone + Serialize"))]
#[schemars(extend("minItems" = 1))]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = EmptyList;

    fn try_from(items: Vec<T>) -> Result<Self, EmptyList> {
        if items.is_empty() {
            Err(EmptyList)
        } else {
            Ok(Self(items))
        }
    }
}

impl<T> From<NonEmpty<T>> for Vec<T> {
    fn from(items: NonEmpty<T>) -> Vec<T> {
        items.0
    }
}

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
pub struct CommandPath(NonEmpty<Word>);

impl CommandPath {
    pub fn parse(value: &str) -> Result<Self, InvalidName> {
        let words = value
            .split_whitespace()
            .map(Word::parse)
            .collect::<Result<Vec<_>, _>>()?;
        NonEmpty::try_from(words)
            .map(Self)
            .map_err(|EmptyList| InvalidName {
                what: "command path",
                value: value.to_string(),
                expected: "the binary name, then subcommand names",
            })
    }

    pub fn words(&self) -> &[Word] {
        self.0.as_slice()
    }

    pub fn child(&self, name: Word) -> Self {
        let mut words = self.0 .0.clone();
        words.push(name);
        Self(NonEmpty(words))
    }

    pub fn sibling(&self, name: Word) -> Self {
        let mut words = self.0 .0.clone();
        words.pop();
        words.push(name);
        Self(NonEmpty(words))
    }

    pub fn is_under(&self, binary: &BinaryName) -> bool {
        self.words()
            .first()
            .is_some_and(|word| word.as_str() == binary.as_str())
    }
}

impl fmt::Display for CommandPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words: Vec<&str> = self.words().iter().map(Word::as_str).collect();
        f.write_str(&words.join(" "))
    }
}

string_conversions!(CommandPath);
