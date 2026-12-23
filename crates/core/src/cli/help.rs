use super::file::{
    Arity, CliCommand, CliFlag, Exposure, OutputMode, Positional, ValueKind, ValueSpec,
};
use super::names::{
    Choice, CommandPath, FlagName, InvalidName, JsonField, NonEmpty, ValueName, Word,
};
use super::page::{Item, Page};
use super::usage::{kind_from_label, parse_argument, parse_usage, split_top};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpFormat {
    Cobra,
    Clap,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("no usage line in the help text")]
    MissingUsage,
    #[error("help is for another command: expected `{expected}`, usage is `{usage}`")]
    WrongCommand {
        expected: CommandPath,
        usage: String,
    },
    #[error("usage argument is nested too deeply")]
    NestedTooDeep,
    #[error(transparent)]
    Name(#[from] InvalidName),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subcommand {
    pub path: CommandPath,
    pub aliases: Vec<CommandPath>,
    pub summary: String,
}

macro_rules! regex {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("static pattern compiles"));
    };
}

regex!(COBRA_HELP_FLAG, r"(?m)^ +(-h, )?--help +(Show )?help for ");
regex!(CLAP_HELP_FLAG, r"(?m)^ +-h, --help\b");
regex!(CLAP_USAGE, r"(?m)^Usage: \S");
regex!(
    FLAG_HEAD,
    r"^((?:-[^\s-], )?--?[^\s=\[<-][^\s=\[<]*?)((?:\.\.\.)?(?:[\s=\[<].*)?)$"
);
regex!(CLAP_CHOICES, r"\[possible values: ([^\]]*)\]");
regex!(CLAP_DEFAULT, r#"\[default: ("(?:[^"\\]|\\.)*"|[^\]]*)\]"#);
regex!(
    COBRA_CHOICES,
    r"\{([^{}|]+(?:\|[^{}|]+)+)\}|: \{([^{}|]+)\}"
);
regex!(
    COBRA_DEFAULT,
    r#"\(default ("(?:[^"\\]|\\.)*"|[^\s()\[\]",]+)\)"#
);

pub fn detect_format(text: &str) -> Option<HelpFormat> {
    if CLAP_USAGE.is_match(text) && CLAP_HELP_FLAG.is_match(text) {
        return Some(HelpFormat::Clap);
    }
    let is_cobra = COBRA_HELP_FLAG.is_match(text) && Page::parse(HelpFormat::Cobra, text).is_some();
    is_cobra.then_some(HelpFormat::Cobra)
}

pub fn parse_help(
    format: HelpFormat,
    path: &CommandPath,
    text: &str,
) -> Result<CliCommand, ParseError> {
    let page = Page::parse(format, text).ok_or(ParseError::MissingUsage)?;
    let rest = usage_after_path(page.usage, path)?;
    let mut flags = Vec::new();
    for item in flag_items(format, &page) {
        flags.extend(parse_flag(format, &item)?);
    }
    let has_subcommands = !command_items(format, path, &page).is_empty();
    let usage = parse_usage(rest, &flags, has_subcommands)?;
    let arguments = page.items(|title| format == HelpFormat::Clap && title == "arguments");
    let args = if arguments.is_empty() {
        usage.args
    } else {
        parse_arguments(&arguments)?
    };
    Ok(CliCommand {
        exposure: Exposure::Disabled,
        summary: page.summary.clone(),
        passthrough: usage.passthrough,
        double_dash: false,
        no_subcommands: false,
        allow_restricted: false,
        equals: Vec::new(),
        aliases: parse_aliases(&page, path)?,
        output: output_mode(&page, &flags),
        args,
        fixed: Vec::new(),
        flags,
        env_from: BTreeMap::new(),
    })
}

pub fn parse_subcommands(
    format: HelpFormat,
    path: &CommandPath,
    text: &str,
) -> Result<Vec<Subcommand>, ParseError> {
    let page = Page::parse(format, text).ok_or(ParseError::MissingUsage)?;
    usage_after_path(page.usage, path)?;
    command_items(format, path, &page)
        .iter()
        .map(|item| {
            let (names, inline) = item.head.split_once(": ").unwrap_or((item.head, ""));
            let mut paths = names
                .trim_end_matches(':')
                .split(", ")
                .map(|name| Word::parse(name).map(|word| path.child(word)))
                .collect::<Result<Vec<_>, _>>()?;
            let aliases = paths.split_off(1);
            Ok(Subcommand {
                path: paths.remove(0),
                aliases,
                summary: format!("{inline} {}", item.description())
                    .trim()
                    .to_string(),
            })
        })
        .collect()
}

pub fn distinct_child_help<'a>(parent: &str, child: &'a str) -> Option<&'a str> {
    (parent.trim() != child.trim()).then_some(child)
}

fn usage_after_path<'a>(usage: &'a str, path: &CommandPath) -> Result<&'a str, ParseError> {
    path.words()
        .iter()
        .try_fold(usage, |rest, word| {
            rest.trim_start()
                .strip_prefix(word.as_str())
                .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
        .ok_or_else(|| ParseError::WrongCommand {
            expected: path.clone(),
            usage: usage.to_string(),
        })
}

fn is_flag_section(title: &str) -> bool {
    title.ends_with("flags") || title.ends_with("options")
}

fn flag_items<'a>(format: HelpFormat, page: &Page<'a>) -> Vec<Item<'a>> {
    let mut items = page.items(|title| {
        !title.contains("example") && (format == HelpFormat::Clap || is_flag_section(title))
    });
    items.retain(|item| item.head.starts_with('-'));
    items
}

fn command_items<'a>(format: HelpFormat, path: &CommandPath, page: &Page<'a>) -> Vec<Item<'a>> {
    let is_rex_group = format == HelpFormat::Cobra
        && path.words()[0].as_str() == "rex"
        && page
            .usage
            .split_whitespace()
            .any(|token| token == "[command]");
    let mut items = page.items(|title| {
        title.ends_with("commands")
            || (is_rex_group
                && matches!(
                    title,
                    "layout" | "resources" | "automation" | "server" | "other"
                ))
    });
    items.retain(|item| !item.head.starts_with('-'));
    items
}

fn parse_flag(format: HelpFormat, item: &Item<'_>) -> Result<Option<CliFlag>, ParseError> {
    let Some(head) = FLAG_HEAD.captures(item.head) else {
        return Ok(None);
    };
    let description = item.description();
    let rest = head[2].trim();
    let (value, arity) = match format {
        HelpFormat::Cobra => cobra_value(rest, &description),
        HelpFormat::Clap if split_top(rest, char::is_whitespace).len() > 1 => return Ok(None),
        HelpFormat::Clap => clap_value(rest),
    };
    let value = value
        .map(|label| {
            let choices = match format {
                HelpFormat::Cobra => cobra_choices(&description),
                HelpFormat::Clap => clap_choices(item),
            };
            let default = match format {
                HelpFormat::Cobra => last_capture(&COBRA_DEFAULT, &description),
                HelpFormat::Clap => last_capture(&CLAP_DEFAULT, &description),
            };
            value_spec(label, choices, default.map(unquote))
        })
        .transpose()?;
    Ok(Some(CliFlag {
        name: FlagName::parse(&head[1])?,
        value,
        required: false,
        arity,
        description,
    }))
}

fn cobra_value<'a>(rest: &'a str, description: &str) -> (Option<&'a str>, Arity) {
    if rest == "count" {
        return (None, Arity::Many);
    }
    if rest.is_empty() || rest.starts_with('-') {
        return (None, Arity::One);
    }
    if let Some((label, _)) = rest.split_once("[=") {
        return (Some(label), Arity::Optional);
    }
    let is_repeatable = matches!(
        rest,
        "strings" | "stringArray" | "stringSlice" | "stringToString" | "ints"
    ) || description.contains("(repeatable");
    let arity = if is_repeatable {
        Arity::Many
    } else {
        Arity::One
    };
    (Some(rest), arity)
}

fn clap_value(rest: &str) -> (Option<&str>, Arity) {
    if rest.is_empty() {
        return (None, Arity::One);
    }
    if rest == "..." {
        return (None, Arity::Many);
    }
    let arity = if rest.starts_with('[') {
        Arity::Optional
    } else if rest.ends_with("...") {
        Arity::Many
    } else {
        Arity::One
    };
    (Some(rest), arity)
}

fn value_spec(
    label: &str,
    choices: Option<NonEmpty<Choice>>,
    default: Option<String>,
) -> Result<ValueSpec, InvalidName> {
    let name = ValueName::from_label(label)?;
    let kind = choices.map_or_else(|| kind_from_label(name.as_str()), ValueKind::Choice);
    let spec = ValueSpec::new(name, kind);
    Ok(match default {
        Some(text) => spec.clone().with_default(text).unwrap_or(spec),
        None => spec,
    })
}

fn parse_choices<'a>(names: impl Iterator<Item = &'a str>) -> Option<NonEmpty<Choice>> {
    let choices = names
        .map(|name| Choice::parse(name.trim()))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    NonEmpty::try_from(choices).ok()
}

fn cobra_choices(description: &str) -> Option<NonEmpty<Choice>> {
    last_capture(&COBRA_CHOICES, description).and_then(|list| parse_choices(list.split('|')))
}

fn clap_choices(item: &Item<'_>) -> Option<NonEmpty<Choice>> {
    if let Some(list) = last_capture(&CLAP_CHOICES, &item.description()) {
        return parse_choices(list.split(','));
    }
    let bullets = item
        .details
        .iter()
        .map(|line| line.trim())
        .skip_while(|line| *line != "Possible values:")
        .filter_map(|line| line.strip_prefix("- "))
        .map(|bullet| bullet.split_once(':').map_or(bullet, |(name, _)| name));
    parse_choices(bullets)
}

fn last_capture<'a>(pattern: &Regex, text: &'a str) -> Option<&'a str> {
    let captures = pattern.captures_iter(text).last()?;
    captures
        .iter()
        .skip(1)
        .flatten()
        .next()
        .map(|group| group.as_str())
}

fn unquote(text: &str) -> String {
    serde_json::from_str::<String>(text).unwrap_or_else(|_| text.trim_matches('"').to_string())
}

fn parse_arguments(items: &[Item<'_>]) -> Result<Vec<Positional>, ParseError> {
    items
        .iter()
        .filter_map(|item| {
            parse_argument(item.head, clap_choices(item).map(ValueKind::Choice)).transpose()
        })
        .collect()
}

fn parse_aliases(page: &Page<'_>, path: &CommandPath) -> Result<Vec<CommandPath>, InvalidName> {
    let binary = path.words().first();
    let mut aliases = page
        .items(|title| title == "aliases")
        .iter()
        .flat_map(|item| item.head.split(','))
        .map(CommandPath::parse)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|alias| match alias.words() {
            [name] if Some(name) != binary => path.sibling(name.clone()),
            _ => alias,
        })
        .collect::<Vec<_>>();
    aliases.retain(|alias| alias != path);
    Ok(aliases)
}

fn output_mode(page: &Page<'_>, flags: &[CliFlag]) -> OutputMode {
    let find = |spelling: &str| flags.iter().find(|flag| flag.name.is_spelled(spelling));
    let selects_fields = |flag: &&CliFlag| {
        flag.value
            .as_ref()
            .is_some_and(|value| value.name().as_str().eq_ignore_ascii_case("fields"))
    };
    if let Some(flag) = find("--json").filter(selects_fields) {
        return OutputMode::Json {
            flag: Some(flag.name.clone()),
            fields: json_fields(page),
        };
    }
    let offers_json = |flag: &&CliFlag| {
        flag.value.as_ref().is_some_and(|value| match value.kind() {
            ValueKind::Choice(choices) => choices.as_slice().iter().any(|c| c.as_str() == "json"),
            _ => false,
        })
    };
    match find("--format").filter(offers_json) {
        Some(flag) => OutputMode::Json {
            flag: Some(flag.name.clone()),
            fields: Vec::new(),
        },
        None => OutputMode::Text,
    }
}

fn json_fields(page: &Page<'_>) -> Vec<JsonField> {
    page.sections
        .iter()
        .filter(|section| section.title == "json fields")
        .flat_map(|section| section.lines.iter())
        .flat_map(|line| line.split(','))
        .filter_map(|field| JsonField::parse(field.trim()).ok())
        .collect()
}
